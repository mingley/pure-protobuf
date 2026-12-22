//! Burst boundaries and terminal states on the production server stream path.

#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "transport integration assertions"
)]

mod common;

use common::{ServerGuard, req};
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, Payload, VecSink};
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Response, Rpc, Server, Service, Status, Streaming};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, oneshot};

#[derive(Clone)]
struct Burst {
    replies: usize,
    capacity: usize,
    fail: bool,
    finish_before_headers: bool,
}

fn reply(index: usize) -> HelloReply {
    let mut reply = HelloReply::new();
    reply.set_message(index.to_string());
    reply
}

impl Service for Burst {
    const NAME: &'static str = "sv09.Burst";

    async fn call(&self, rpc: Rpc) {
        let config = self.clone();
        let finish_before_headers = config.finish_before_headers;
        rpc.server_streaming(move |_: Request<HelloRequest>| async move {
            let (tx, stream) = Streaming::channel(config.capacity);
            let produce = async move {
                for index in 0..config.replies {
                    if tx.send(reply(index)).await.is_err() {
                        return;
                    }
                }
                if config.fail {
                    let mut status = Status::aborted("producer finished with an error");
                    status
                        .metadata_mut()
                        .insert("x-terminal", "retained")
                        .unwrap();
                    tx.fail(status).await;
                }
            };
            if finish_before_headers {
                produce.await;
            } else {
                drop(tokio::spawn(produce));
            }
            Ok::<_, Status>(Response::new(stream))
        })
        .await;
    }
}

async fn connect<S: Service>(service: S) -> (Channel, ServerGuard) {
    connect_server(Server::new(service)).await
}

async fn connect_server<S: Service>(server: Server<S>) -> (Channel, ServerGuard) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let guard = ServerGuard(tokio::spawn(async move {
        server.serve_listener(listener).await.unwrap();
    }));
    (Channel::connect(addr).await.unwrap(), guard)
}

async fn check_burst(config: Burst) {
    let expected = config.replies;
    let fail = config.fail;
    let (channel, _server) = connect(config).await;
    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>("/sv09.Burst/Read", Request::new(req("")))
        .await
        .unwrap()
        .into_inner();
    for index in 0..expected {
        let value = stream.message().await.unwrap().expect("ordered message");
        assert_eq!(value.message().to_str().unwrap(), index.to_string());
    }
    if fail {
        let status = stream.message().await.unwrap_err();
        assert_eq!(status.code(), Code::Aborted);
        assert_eq!(status.message(), "producer finished with an error");
        assert_eq!(status.metadata().get("x-terminal"), Some("retained"));
    } else {
        assert!(stream.message().await.unwrap().is_none());
        stream.trailers().await.unwrap();
    }
    assert!(stream.message().await.unwrap().is_none());
}

#[tokio::test]
async fn closed_bursts_keep_order_across_the_wire_batch_boundary() {
    for replies in [0, 1, 4, 63, 64, 65, 129, 512] {
        check_burst(Burst {
            replies,
            capacity: replies.max(1),
            fail: false,
            finish_before_headers: true,
        })
        .await;
    }
}

struct ProducerStatus;

impl Service for ProducerStatus {
    const NAME: &'static str = "sv09.ProducerStatus";

    async fn call(&self, rpc: Rpc) {
        // HeaderMap holds 24,576 distinct names. Both sets share x-final.
        let extra = match rpc.method() {
            "Overflow" => 12_288,
            "ProtocolOverflow" => 12_287,
            "ErrorOverflow" | "HandlerOverflow" | "RejectOverflow" => 24_575,
            _ => 0,
        };
        let combined = matches!(
            rpc.method(),
            "Overflow" | "ProtocolOverflow" | "Combined" | "Aborted"
        );
        let sensitive = rpc.method() == "Sensitive";
        let mut status = match rpc.method() {
            "Bare" => Status::ok(),
            "Aborted" | "ErrorOverflow" | "HandlerOverflow" | "RejectOverflow" => {
                Status::aborted("done%")
            }
            _ => Status::ok().with_message("done%"),
        };
        if rpc.method() != "Bare" {
            status.metadata_mut().insert("x-final", "producer").unwrap();
            for i in 0..extra {
                status
                    .metadata_mut()
                    .insert(format!("x-producer-{i}"), "v")
                    .unwrap();
            }
            status.set_retry_pushback(pbrs_grpc::Pushback::Delay(Duration::from_millis(17)));
        }
        if rpc.method() == "RejectOverflow" {
            return rpc.reject(status);
        }
        let early = rpc.method() == "HandlerOverflow";
        rpc.server_streaming(move |_: Request<HelloRequest>| async move {
            if early {
                return Err(status);
            }
            let (tx, stream) = Streaming::channel(2);
            tx.send(HelloReply::new()).await?;
            tx.fail(status).await;
            let mut response = Response::new(stream);
            if sensitive {
                response.trailers_mut().mark_sensitive("x-final");
            }
            if combined {
                response.trailers_mut().insert("x-final", "response")?;
                for i in 0..extra {
                    response
                        .trailers_mut()
                        .insert(format!("x-response-{i}"), "v")?;
                }
            }
            Ok::<_, Status>(response)
        })
        .await;
    }
}

// Read the HTTP/2 fields directly. The gRPC client collapses successful
// completion to EOF and cannot tell us whether grpc-message survived.
async fn producer_status_trailers(method: &str) -> http::HeaderMap {
    tokio::time::timeout(Duration::from_secs(3), async {
        let (peer, io) = tokio::io::duplex(64 * 1024);
        let sink = Arc::new(VecSink::new());
        let log = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
        let serving = tokio::spawn(
            Server::new(ProducerStatus)
                .binary_logger(log)
                .serve_connection(io),
        );
        let (mut client, connection) = h2::client::handshake(peer).await.unwrap();
        let driver = tokio::spawn(connection);
        let request = http::Request::post(format!("http://localhost/sv09.ProducerStatus/{method}"))
            .header("content-type", "application/grpc")
            .header("te", "trailers")
            .body(())
            .unwrap();
        let (reply, mut upload) = client.send_request(request, false).unwrap();
        upload
            .send_data(bytes::Bytes::from_static(&[0; 5]), true)
            .unwrap();
        let (head, mut body) = reply.await.unwrap().into_parts();
        let trailers = if matches!(method, "HandlerOverflow" | "RejectOverflow") {
            assert!(body.is_end_stream());
            let mut fields = head.headers;
            assert_eq!(fields.remove("content-type").unwrap(), "application/grpc");
            fields
        } else {
            let mut data = Vec::new();
            while let Some(chunk) = body.data().await {
                data.extend_from_slice(&chunk.unwrap());
            }
            assert_eq!(data, [0; 5]);
            body.trailers().await.unwrap().unwrap()
        };
        drop((body, upload, client));
        driver.await.unwrap().unwrap();
        serving.await.unwrap().unwrap();
        let records = sink.records();
        let mut logged = records
            .iter()
            .filter_map(|r| match r.entry.payload.as_ref() {
                Some(Payload::Trailer(t)) => Some(t),
                _ => None,
            });
        let terminal = logged.next().expect("server trailer log");
        assert!(logged.next().is_none());
        assert_eq!(
            terminal.status_code.to_string(),
            trailers.get("grpc-status").unwrap().to_str().unwrap()
        );
        if method == "Sensitive" {
            assert_eq!(
                terminal.metadata,
                [("x-final".to_owned(), b"[REDACTED]".to_vec())]
            );
        }
        trailers
    })
    .await
    .expect("producer did not terminate")
}

fn expected_status(code: &'static str, values: &[&'static str]) -> http::HeaderMap {
    use http::HeaderValue;
    let mut fields = http::HeaderMap::new();
    fields.insert("grpc-status", HeaderValue::from_static(code));
    if !values.is_empty() {
        fields.insert("grpc-message", HeaderValue::from_static("done%25"));
        fields.insert("grpc-retry-pushback-ms", HeaderValue::from_static("17"));
        for &value in values {
            fields.append("x-final", HeaderValue::from_static(value));
        }
    }
    fields
}

#[tokio::test]
async fn producer_status_bare_success_and_failure_keep_their_fields() {
    assert_eq!(
        producer_status_trailers("Bare").await,
        expected_status("0", &[])
    );
    assert_eq!(
        producer_status_trailers("Aborted").await,
        expected_status("10", &["producer"])
    );
}

#[tokio::test]
async fn producer_status_ok_preserves_message_metadata_and_pushback() {
    assert_eq!(
        producer_status_trailers("Decorated").await,
        expected_status("0", &["producer"])
    );
}

#[tokio::test]
async fn producer_status_honors_marker_only_response_when_logging() {
    assert_eq!(
        producer_status_trailers("Sensitive").await,
        expected_status("0", &["producer"])
    );
}

#[tokio::test]
async fn producer_status_ok_appends_to_response_trailers() {
    assert_eq!(
        producer_status_trailers("Combined").await,
        expected_status("0", &["response", "producer"])
    );
}

#[tokio::test]
async fn producer_status_reports_overflow_with_and_without_protocol_fields() {
    let mut expected = expected_status("8", &[]);
    expected.insert(
        "grpc-message",
        http::HeaderValue::from_static("too many metadata fields"),
    );
    for method in [
        "Overflow",
        "ProtocolOverflow",
        "ErrorOverflow",
        "HandlerOverflow",
        "RejectOverflow",
    ] {
        assert_eq!(producer_status_trailers(method).await, expected, "{method}");
    }
}

#[tokio::test]
async fn a_ready_response_queue_respects_an_exhausted_task_budget() {
    use pbrs_grpc::telemetry::{CallLabels, LifecycleObserver};
    use std::sync::OnceLock;
    use tokio::task::coop::has_budget_remaining;

    struct Filled;
    impl Service for Filled {
        const NAME: &'static str = "sv09.Filled";
        async fn call(&self, rpc: Rpc) {
            rpc.server_streaming(move |_: Request<HelloRequest>| async move {
                let (tx, stream) = Streaming::channel(129);
                for i in 0..129 {
                    tx.send(reply(i)).await?;
                }
                tx.close();
                // The handler used up this turn. A nonblocking fallback must
                // not continue sending the entire queue in the same poll.
                for _ in 0..256 {
                    if !has_budget_remaining() {
                        break;
                    }
                    tokio::task::consume_budget().await;
                }
                assert!(!has_budget_remaining());
                Ok::<_, Status>(Response::new(stream))
            })
            .await;
        }
    }

    struct FirstSend(Arc<OnceLock<bool>>);
    impl LifecycleObserver for FirstSend {
        fn on_bytes_sent(&self, _: &CallLabels<'_>, _: usize) {
            self.0.get_or_init(has_budget_remaining);
        }
    }

    let first = Arc::new(OnceLock::new());
    let server = Server::new(Filled).observer(FirstSend(first.clone()));
    let (channel, _guard) = connect_server(server).await;
    let mut stream = channel
        .server_streaming::<_, HelloReply>("/sv09.Filled/Read", Request::new(req("")))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(stream.collect().await.unwrap().len(), 129);
    assert_eq!(first.get(), Some(&true));
}

#[tokio::test]
async fn closed_bursts_flush_successes_before_the_terminal_error() {
    for replies in [0, 1, 4, 63, 64, 65, 129] {
        check_burst(Burst {
            replies,
            capacity: replies + 1,
            fail: true,
            finish_before_headers: true,
        })
        .await;
    }
}

#[tokio::test]
async fn live_producers_keep_refilling_small_bounded_channels() {
    for capacity in [1, 4, 8, 64] {
        check_burst(Burst {
            replies: 512,
            capacity,
            fail: false,
            finish_before_headers: false,
        })
        .await;
    }
}

#[expect(
    clippy::disallowed_types,
    reason = "a single synchronous take of the producer completion sender; the lock guard ends before the RPC await"
)]
type CancellationSender = std::sync::Mutex<Option<oneshot::Sender<()>>>;

struct TinyReplies {
    sent: Arc<Notify>,
    resume: Arc<Notify>,
}

impl Service for TinyReplies {
    const NAME: &'static str = "sv09.TinyReplies";

    async fn call(&self, rpc: Rpc) {
        let sent = self.sent.clone();
        let resume = self.resume.clone();
        rpc.server_streaming(move |_: Request<HelloRequest>| async move {
            let (tx, stream) = Streaming::channel(1);
            drop(tokio::spawn(async move {
                for index in 0..128 {
                    tx.send(reply(index)).await.unwrap();
                }
                sent.notify_one();
                for index in 128..132 {
                    resume.notified().await;
                    tx.send(reply(index)).await.unwrap();
                }
            }));
            Ok::<_, Status>(Response::new(stream))
        })
        .await;
    }
}

#[tokio::test]
async fn tiny_replies_fit_the_framing_budget_and_flush_when_the_producer_stops() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let sent = Arc::new(Notify::new());
        let resume = Arc::new(Notify::new());
        let (channel, _server) = connect(TinyReplies {
            sent: sent.clone(),
            resume: resume.clone(),
        })
        .await;
        let mut stream = channel
            .server_streaming::<HelloRequest, HelloReply>(
                "/sv09.TinyReplies/Read",
                Request::new(req("")),
            )
            .await
            .unwrap()
            .into_inner();

        // Release no inbound DATA credit during the burst. With one small
        // DATA frame per reply, this can exhaust the default framing budget.
        sent.notified().await;
        for index in 0..132 {
            if index >= 128 {
                // The next input depends on the previous reply being visible.
                resume.notify_one();
            }
            let value = stream.message().await.unwrap().expect("ordered reply");
            assert_eq!(value.message().to_str().unwrap(), index.to_string());
        }
        assert!(stream.message().await.unwrap().is_none());
        stream.trailers().await.unwrap();
    })
    .await
    .expect("a waiting producer must not stall the reader");
}

struct Waiting {
    sent: Arc<Notify>,
    cancelled: CancellationSender,
}

impl Service for Waiting {
    const NAME: &'static str = "sv09.Waiting";

    async fn call(&self, rpc: Rpc) {
        let sent = self.sent.clone();
        let cancelled = self.cancelled.lock().unwrap().take().unwrap();
        rpc.server_streaming(move |_: Request<HelloRequest>| async move {
            let (tx, stream) = Streaming::channel(8);
            drop(tokio::spawn(async move {
                tx.send(reply(0)).await.unwrap();
                sent.notify_one();
                tx.closed().await;
                cancelled.send(()).unwrap();
            }));
            Ok::<_, Status>(Response::new(stream))
        })
        .await;
    }
}

#[tokio::test]
async fn cancellation_wakes_a_producer_waiting_after_its_first_reply() {
    let sent = Arc::new(Notify::new());
    let (cancelled, observed) = oneshot::channel();
    let (channel, _server) = connect(Waiting {
        sent: sent.clone(),
        cancelled: CancellationSender::from(Some(cancelled)),
    })
    .await;
    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>("/sv09.Waiting/Read", Request::new(req("")))
        .await
        .unwrap()
        .into_inner();
    sent.notified().await;
    assert_eq!(
        stream
            .message()
            .await
            .unwrap()
            .unwrap()
            .message()
            .to_str()
            .unwrap(),
        "0"
    );
    drop(stream);
    tokio::time::timeout(Duration::from_secs(2), observed)
        .await
        .expect("producer woke on cancellation")
        .unwrap();
}

struct WireEcho;

impl Service for WireEcho {
    const NAME: &'static str = "sv09.WireEcho";

    async fn call(&self, rpc: Rpc) {
        rpc.bidi_streaming(|request: Request<Streaming<HelloRequest>>| async move {
            // Returning the inbound stream directly keeps the server response
            // backed by the wire, rather than an application channel.
            Ok::<_, Status>(Response::new(request.into_inner()))
        })
        .await;
    }
}

#[tokio::test]
async fn wire_backed_bidi_echo_keeps_progressing_and_cancels_its_sender() {
    let (channel, _server) = connect(WireEcho).await;
    let (tx, call) =
        channel.bidi::<HelloRequest, HelloRequest>("/sv09.WireEcho/Echo", Request::new(()));
    let mut inbound = call.await.unwrap().into_inner();
    for index in 0..129 {
        tx.send(req(&index.to_string())).await.unwrap();
        let message = tokio::time::timeout(Duration::from_secs(2), inbound.message())
            .await
            .expect("wire echo made progress")
            .unwrap()
            .unwrap();
        assert_eq!(message.name().to_str().unwrap(), index.to_string());
    }
    drop(tx);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), inbound.message())
            .await
            .expect("half-closed wire echo completed")
            .unwrap()
            .is_none()
    );

    let (tx, call) =
        channel.bidi::<HelloRequest, HelloRequest>("/sv09.WireEcho/Echo", Request::new(()));
    let mut inbound = call.await.unwrap().into_inner();
    tx.send(req("cancel")).await.unwrap();
    assert_eq!(
        inbound
            .message()
            .await
            .unwrap()
            .unwrap()
            .name()
            .to_str()
            .unwrap(),
        "cancel"
    );
    drop(inbound);
    tokio::time::timeout(Duration::from_secs(2), tx.closed())
        .await
        .expect("wire response cancellation closed the request sender");
}

struct FullReplies(CancellationSender);

impl Service for FullReplies {
    const NAME: &'static str = "sv09.FullReplies";

    async fn call(&self, rpc: Rpc) {
        let guard = self.0.lock().unwrap().take().unwrap();
        rpc.server_streaming(move |_: Request<HelloRequest>| async move {
            let source = (0..32).map(move |_| {
                let _live = &guard;
                Ok(common::reply("x".repeat(4088)))
            });
            Ok::<_, Status>(Response::new(Streaming::from_stream(tokio_stream::iter(
                source,
            ))))
        })
        .await;
    }
}

#[tokio::test]
async fn first_full_batch_resumes_on_window_update_or_reset() {
    for reset in [false, true] {
        tokio::time::timeout(Duration::from_secs(3), async {
            let (guard, mut dropped) = oneshot::channel();
            let service = FullReplies(CancellationSender::from(Some(guard)));
            let (peer, io) = tokio::io::duplex(64 * 1024);
            let server = Server::new(service).max_send_buffer_size(256 * 1024);
            let serving = tokio::spawn(server.serve_connection(io));
            let (mut client, connection) = h2::client::Builder::new()
                .initial_window_size(1024)
                .handshake(peer)
                .await
                .unwrap();
            let driver = tokio::spawn(connection);
            let request = http::Request::post("http://localhost/sv09.FullReplies/Read")
                .header("content-type", "application/grpc")
                .header("te", "trailers")
                .body(())
                .unwrap();
            let (reply, mut upload) = client.send_request(request, false).unwrap();
            upload
                .send_data(bytes::Bytes::from_static(&[0; 5]), true)
                .unwrap();
            let mut body = reply.await.unwrap().into_body();
            let first = body.data().await.unwrap().unwrap();

            // The entire response fits in the local send buffer. A peer with
            // no remaining credit must still backpressure the producer.
            assert!(matches!(
                dropped.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            ));
            if reset {
                upload.send_reset(h2::Reason::CANCEL);
            } else {
                let mut total = first.len();
                body.flow_control().release_capacity(first.len()).unwrap();
                while let Some(data) = body.data().await {
                    let len = data.unwrap().len();
                    total += len;
                    body.flow_control().release_capacity(len).unwrap();
                }
                assert_eq!(total, 32 * 4096);
                assert_eq!(body.trailers().await.unwrap().unwrap()["grpc-status"], "0");
            }
            assert!(dropped.await.is_err());
            drop((body, upload, client));
            driver.await.unwrap().unwrap();
            serving.await.unwrap().unwrap();
        })
        .await
        .expect("stalled producer did not resume or cancel");
    }
}

struct Direct;

impl Service for Direct {
    const NAME: &'static str = "sv09.Direct";

    async fn call(&self, rpc: Rpc) {
        rpc.server_streaming(|request: Request<HelloRequest>| async move {
            let oversized = request.get_ref().name().to_str().unwrap() == "oversized";
            let replies = (0..).map(move |i| match i {
                0..=32 => Ok(reply(i)),
                33 if oversized => Ok(common::reply("x".repeat(256))),
                33 => Err(Status::aborted("source error")),
                _ if oversized => Ok(reply(i)),
                _ => panic!("polled after terminal status"),
            });
            Ok::<_, Status>(Response::new(Streaming::from_stream(tokio_stream::iter(
                replies,
            ))))
        })
        .await;
    }
}

#[tokio::test]
async fn direct_stream_flushes_ready_replies_before_error_or_size_limit() {
    let (channel, _server) =
        connect_server(Server::new(Direct).max_encoding_message_size(32)).await;
    for (name, code) in [
        ("fail", Code::Aborted),
        ("oversized", Code::ResourceExhausted),
    ] {
        let mut stream = channel
            .server_streaming::<_, HelloReply>("/sv09.Direct/Read", Request::new(req(name)))
            .await
            .unwrap()
            .into_inner();
        for i in 0..33 {
            assert_eq!(
                common::name_of(&stream.message().await.unwrap().unwrap()),
                i.to_string()
            );
        }
        assert_eq!(stream.message().await.unwrap_err().code(), code);
        assert!(stream.message().await.unwrap().is_none());
    }
}

#[tokio::test]
async fn direct_stream_releases_the_byte_budget_between_pulls() {
    // Each numbered reply uses at most nine bytes including its gRPC prefix.
    // One full pull fits, but two simultaneous pulls would exhaust the budget.
    let server = Server::new(Direct).byte_budget(9 * pbrs_grpc::DEFAULT_STREAM_BUFFER);
    let (channel, _server) = connect_server(server).await;
    let mut stream = channel
        .server_streaming::<_, HelloReply>("/sv09.Direct/Read", Request::new(req("fail")))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(stream.collect().await.unwrap_err().code(), Code::Aborted);
}

struct Pending(CancellationSender, usize);

impl Service for Pending {
    const NAME: &'static str = "sv09.Pending";

    async fn call(&self, rpc: Rpc) {
        let guard = self.0.lock().unwrap().take().unwrap();
        let ready = self.1;
        rpc.server_streaming(move |_: Request<HelloRequest>| async move {
            use futures_util::stream::{self, StreamExt};
            let wait = stream::once(async move {
                std::future::pending::<()>().await;
                drop(guard);
                Ok(reply(1))
            });
            let replies = stream::iter((0..ready).map(|i| Ok(reply(i)))).chain(wait);
            Ok::<_, Status>(Response::new(Streaming::from_stream(replies)))
        })
        .await;
    }
}

#[tokio::test]
async fn direct_stream_flushes_on_pending_and_drops_the_source_on_reset() {
    let bound = pbrs_grpc::DEFAULT_STREAM_BUFFER;
    for ready in [1, bound, bound + 1, 2 * bound] {
        let (guard, dropped) = oneshot::channel();
        let (channel, _server) =
            connect(Pending(CancellationSender::from(Some(guard)), ready)).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut stream = channel
                .server_streaming::<_, HelloReply>("/sv09.Pending/Read", Request::new(req("")))
                .await
                .unwrap()
                .into_inner();
            for i in 0..ready {
                assert_eq!(
                    common::name_of(&stream.message().await.unwrap().unwrap()),
                    i.to_string()
                );
            }
            drop(stream);
            assert!(dropped.await.is_err());
        })
        .await
        .expect("pending producer cancelled");
    }
}

#[tokio::test]
async fn direct_request_streams_half_close_and_apply_limits() {
    use common::{Echo, serve};
    let (addr, _guard) = serve(Echo, pbrs_grpc::ServerConfig::default())
        .await
        .unwrap();
    let channel = Channel::connect(addr).await.unwrap();
    let input = || Request::new(tokio_stream::iter([Ok(req("ada")), Ok(req("grace"))]));
    let upload = "/helloworld.Greeter/ClientHello";
    let summary = channel
        .client_streaming_from_stream::<_, HelloReply, _>(upload, input())
        .await
        .unwrap();
    assert_eq!(common::name_of(summary.get_ref()), "ada,grace");

    let mut replies = channel
        .bidi_from_stream::<_, HelloReply, _>("/helloworld.Greeter/StreamHello", input())
        .await
        .unwrap()
        .into_inner();
    for expected in ["ada", "grace"] {
        assert_eq!(
            common::name_of(&replies.message().await.unwrap().unwrap()),
            expected
        );
    }
    assert!(replies.message().await.unwrap().is_none());

    let limited = channel.max_encoding_message_size(1);
    let error = limited
        .client_streaming_from_stream::<_, HelloReply, _>(upload, input())
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::ResourceExhausted);
}
