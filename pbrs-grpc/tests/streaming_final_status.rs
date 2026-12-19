//! Final gRPC status is mandatory on responses, but not request half-closes.
//!
//! The peer is the independently locked registry h2 implementation. Message
//! bytes below are fixed protobuf/framing fixtures, not the native encoder.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "bounded transport integration fixtures"
)]

use bytes::Bytes;
use http::{HeaderMap, Method, Response as HttpResponse};
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::hello::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Response, Server, Status, Streaming};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::{JoinHandle, JoinSet};

#[path = "streaming_final_status/deadline.rs"]
mod deadline;
#[path = "streaming_final_status/live_upload.rs"]
mod live_upload;
#[path = "common/peer_write.rs"]
mod peer_write;
#[path = "streaming_final_status/sender_logging.rs"]
mod sender_logging;

const UNARY: &str = "/helloworld.Greeter/SayHello";
const CLIENT_STREAM: &str = "/helloworld.Greeter/ClientHello";
const SERVER_STREAM: &str = "/helloworld.Greeter/ServerHello";
const BIDI: &str = "/helloworld.Greeter/StreamHello";
const REPLY: &[u8] = b"\0\0\0\0\x07\n\x05reply";
const FIRST: &[u8] = b"\0\0\0\0\x07\n\x05first";
const SECOND: &[u8] = b"\0\0\0\0\x08\n\x06second";

async fn bounded<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .expect("fixture operation completed within five seconds")
}

fn request() -> HelloRequest {
    let mut request = HelloRequest::new();
    request.set_name("request");
    request
}

fn named_reply(value: String) -> HelloReply {
    let mut reply = HelloReply::new();
    reply.set_message(value);
    reply
}

fn assert_reply(reply: HelloReply, value: &str) {
    assert_eq!(reply.message().to_str().expect("UTF-8 reply"), value);
}

fn assert_missing(status: &Status) {
    assert_eq!(status.code(), Code::Unknown);
    assert_eq!(status.message(), "missing grpc-status");
}

#[derive(Clone, Copy)]
enum Terminal {
    Missing,
    Ok,
    RichError,
    DeadlineExceeded,
    Malformed,
    Oversized,
    HeadersOnlyOk,
    HeadersOnlyUnavailable,
    HeadersOnlyMissing,
    HeldOk,
    NegativePushback,
    RefusedStream,
    AwaitProducerReset,
    ReplyDuringUpload,
    UploadTrailers(Code, live_upload::TrailerOrder, live_upload::TrailerBlock),
    EmptyDuringUpload,
}

struct Reply {
    path: &'static str,
    chunks: Vec<Bytes>,
    terminal: Terminal,
    // When set, check the retry header on the request that consumes this reply.
    expected_attempt: Option<u32>,
    non_200_initial_ok: bool,
    // Deliver initial headers before the application permits the empty DATA
    // half-close. Otherwise h2 may already classify it as headers-only, which
    // is an existing, distinct rejection path.
    hold_data: bool,
}

impl Reply {
    fn missing(path: &'static str) -> Self {
        Self {
            path,
            chunks: vec![Bytes::from_static(REPLY)],
            terminal: Terminal::Missing,
            expected_attempt: None,
            non_200_initial_ok: false,
            hold_data: false,
        }
    }

    fn ok(path: &'static str) -> Self {
        Self {
            terminal: Terminal::Ok,
            ..Self::missing(path)
        }
    }
}

#[derive(Default)]
struct Observed {
    calls: AtomicUsize,
    half_closes: AtomicUsize,
    responses: AtomicUsize,
    response_queued: Notify,
    permit_data: Notify,
    waiting_headers: Notify,
    release_headers: Notify,
    cancelled_before_headers: Notify,
    reset_after_reply: Notify,
    queued: live_upload::QueuedTrailers,
}

impl Observed {
    fn record_response(&self) {
        self.responses.fetch_add(1, Ordering::SeqCst);
        self.response_queued.notify_one();
    }
}

struct Peer {
    task: Option<JoinHandle<()>>,
    observed: Arc<Observed>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            // Also covers assertion failures in the test. Dropping the
            // driver's JoinSet aborts all of its owned request handlers.
            task.abort();
        }
    }
}

impl Peer {
    async fn start(replies: Vec<Reply>) -> (Channel, Self) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let observed = Arc::new(Observed::default());
        let state = observed.clone();
        let trailers = replies.iter().find_map(|r| match r.terminal {
            Terminal::UploadTrailers(_, order, block) => Some((order, block)),
            _ => None,
        });
        let task = tokio::spawn(async move {
            let watch =
                trailers.map(|(_, block)| live_upload::watch_trailers(state.clone(), block));
            let server = peer_write::PeerWriteWitness::new(server, watch);
            let mut connection = h2::server::handshake(server).await.expect("raw handshake");
            let mut replies = replies.into_iter();
            let mut handlers = JoinSet::new();
            loop {
                tokio::select! {
                    completed = handlers.join_next(), if !handlers.is_empty() => {
                        completed.expect("handler result").expect("raw handler did not panic");
                    }
                    incoming = connection.accept() => {
                        let Some(incoming) = incoming else {
                            break;
                        };
                        let (request, mut respond) = incoming.expect("raw incoming request");
                        let reply = replies.next().expect("only the expected actual requests");
                        assert_eq!(request.method(), Method::POST);
                        assert_eq!(request.uri().path(), reply.path);
                        assert_eq!(request.headers().get("content-type").expect("gRPC type"), "application/grpc");
                        if let Some(attempt) = reply.expected_attempt {
                            let mut previous = request.headers().get_all("grpc-previous-rpc-attempts").iter();
                            if attempt > 0 {
                                assert_eq!(previous.next().expect("retry header"), attempt.to_string().as_str());
                            }
                            assert!(previous.next().is_none(), "unexpected retry header");
                        }
                        state.calls.fetch_add(1, Ordering::SeqCst);
                        let ping = matches!(reply.terminal, Terminal::UploadTrailers(..))
                            .then(|| connection.ping_pong().expect("one PING handle per peer"));
                        let state = state.clone();
                        handlers.spawn(async move {
                            if matches!(reply.terminal, Terminal::ReplyDuringUpload | Terminal::UploadTrailers(..)) {
                                live_upload::reply(request, respond, reply, &state, ping).await;
                                return;
                            }
                            let mut recv = request.into_body();
                            if matches!(reply.terminal, Terminal::EmptyDuringUpload) {
                                deadline::empty_during_upload(recv, respond, &state).await;
                                return;
                            }
                            if matches!(reply.terminal, Terminal::AwaitProducerReset) {
                                let chunk = recv.data().await.expect("request body").expect("request DATA");
                                assert!(!chunk.is_empty());
                                recv.flow_control().release_capacity(chunk.len()).expect("request credit");
                                state.waiting_headers.notify_one();
                                let reason = std::future::poll_fn(|cx| respond.poll_reset(cx)).await.expect("producer reset");
                                assert_eq!(reason, h2::Reason::CANCEL);
                                state.cancelled_before_headers.notify_one();
                                return;
                            }
                            while let Some(chunk) = recv.data().await {
                                let chunk = chunk.expect("request DATA");
                                recv.flow_control().release_capacity(chunk.len()).expect("request credit");
                            }
                            assert!(recv.trailers().await.expect("request trailers").is_none());
                            state.half_closes.fetch_add(1, Ordering::SeqCst);
                            if matches!(reply.terminal, Terminal::RefusedStream) {
                                respond.send_reset(h2::Reason::REFUSED_STREAM);
                                state.record_response();
                                return;
                            }
                            if matches!(reply.terminal, Terminal::HeldOk) {
                                state.waiting_headers.notify_one();
                                tokio::select! {
                                    () = state.release_headers.notified() => {}
                                    reset = std::future::poll_fn(|cx| respond.poll_reset(cx)) => {
                                        assert_eq!(reset.expect("reset before response"), h2::Reason::CANCEL);
                                        state.cancelled_before_headers.notify_one();
                                        return;
                                    }
                                }
                            }
                            let headers_only = matches!(reply.terminal, Terminal::HeadersOnlyOk | Terminal::HeadersOnlyUnavailable | Terminal::HeadersOnlyMissing);
                            let mut response = HttpResponse::builder()
                                .header("content-type", "application/grpc")
                                .header("x-initial", "kept");
                            if reply.non_200_initial_ok {
                                response = response.status(http::StatusCode::SERVICE_UNAVAILABLE);
                            }
                            if reply.non_200_initial_ok || matches!(reply.terminal, Terminal::HeadersOnlyOk) {
                                response = response.header("grpc-status", "0");
                            } else if matches!(reply.terminal, Terminal::HeadersOnlyUnavailable) {
                                response = response.header("grpc-status", "14");
                            }
                            let mut send = respond.send_response(response.body(()).expect("headers"), headers_only).expect("send headers");
                            if !headers_only {
                                if reply.hold_data {
                                    state.permit_data.notified().await;
                                }
                                let missing = matches!(reply.terminal, Terminal::Missing);
                                let count = reply.chunks.len();
                                assert!(count != 0, "body reply contains at least an empty DATA chunk");
                                for (index, chunk) in reply.chunks.into_iter().enumerate() {
                                    send.send_data(chunk, missing && index + 1 == count).expect("send response DATA");
                                }
                                if !missing {
                                    let mut trailers = HeaderMap::new();
                                    trailers.insert("x-terminal", "kept".parse().expect("metadata"));
                                    trailers.insert("x-terminal-bin", "AAH/".parse().expect("binary metadata"));
                                    if matches!(reply.terminal, Terminal::RichError) {
                                        trailers.insert("grpc-status", "3".parse().expect("status"));
                                        trailers.insert("grpc-message", "bad%20input".parse().expect("message"));
                                        trailers.insert("grpc-status-details-bin", "CAE=".parse().expect("details"));
                                    } else if matches!(reply.terminal, Terminal::NegativePushback) {
                                        trailers.insert("grpc-status", "3".parse().expect("status"));
                                        trailers.insert("grpc-retry-pushback-ms", "-1".parse().expect("negative pushback"));
                                    } else if matches!(reply.terminal, Terminal::DeadlineExceeded) {
                                        trailers.insert("grpc-status", "4".parse().expect("status"));
                                        trailers.insert("grpc-message", "deadline%20mid-frame".parse().expect("message"));
                                    } else if matches!(reply.terminal, Terminal::Malformed) {
                                        trailers.insert("grpc-status", "invalid".parse().expect("status"));
                                    } else {
                                        trailers.insert("grpc-status", "0".parse().expect("status"));
                                    }
                                    if matches!(reply.terminal, Terminal::Oversized) {
                                        // The complete status field fits. The final metadata field does not.
                                        let large = "a".repeat(pbrs_grpc::DEFAULT_MAX_HEADER_LIST_SIZE as usize);
                                        trailers.insert("x-padding", large.parse().expect("padding"));
                                    }
                                    send.send_trailers(trailers).expect("send trailers");
                                }
                            }
                            state.record_response();
                        });
                    }
                }
            }
            while let Some(result) = handlers.join_next().await {
                result.expect("raw handler did not panic");
            }
        });
        let peer = Self {
            task: Some(task),
            observed,
        };
        let channel = bounded(async {
            let mut config = pbrs_grpc::ChannelConfig::default();
            if matches!(trailers, Some((_, live_upload::TrailerBlock::Split))) {
                config = config.max_frame_size(16 * 1024);
            }
            use live_upload::TrailerOrder;
            if matches!(
                trailers,
                Some((TrailerOrder::InFlight | TrailerOrder::BeforeContinuation, _))
            ) {
                let io = live_upload::gated_client(client, peer.observed.clone());
                Channel::from_io_with(io, "localhost", config).await
            } else {
                Channel::from_io_with(client, "localhost", config).await
            }
        })
        .await
        .expect("native handshake with independent raw peer");
        (channel, peer)
    }

    async fn finish(self, expected: usize) {
        self.finish_counts(expected, expected).await;
    }

    async fn finish_counts(mut self, expected: usize, half_closes: usize) {
        assert_eq!(self.observed.calls.load(Ordering::SeqCst), expected);
        assert_eq!(
            self.observed.half_closes.load(Ordering::SeqCst),
            half_closes
        );
        // The h2 driver can flush the last response on another worker
        // before its handler records the send. Wait for the handler before
        // aborting the driver. A single notification can cover several sends.
        bounded(async {
            while self.observed.responses.load(Ordering::SeqCst) < expected {
                self.observed.response_queued.notified().await;
            }
        })
        .await;
        assert_eq!(self.observed.responses.load(Ordering::SeqCst), expected);
        let task = self.task.take().expect("owned raw driver");
        task.abort();
        match bounded(task).await {
            Ok(()) => {}
            Err(error) => assert!(error.is_cancelled(), "raw driver failed: {error}"),
        }
    }
}

async fn server_stream(channel: &Channel) -> Streaming<HelloReply> {
    bounded(
        channel
            .server_streaming::<HelloRequest, HelloReply>(SERVER_STREAM, Request::new(request())),
    )
    .await
    .expect("response headers")
    .into_inner()
}

#[tokio::test]
async fn server_streaming_missing_status_is_unknown() {
    let (channel, peer) = Peer::start(vec![Reply::missing(SERVER_STREAM)]).await;
    let mut stream = server_stream(&channel).await;
    assert_reply(
        bounded(stream.message())
            .await
            .expect("message")
            .expect("reply"),
        "reply",
    );
    assert_missing(
        &bounded(stream.message())
            .await
            .expect_err("response EOF needs status"),
    );
    assert!(
        bounded(stream.message())
            .await
            .expect("fused stream")
            .is_none()
    );
    peer.finish(1).await;
}

#[tokio::test]
async fn bidi_missing_status_is_unknown() {
    let (channel, peer) = Peer::start(vec![Reply::missing(BIDI)]).await;
    let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    bounded(sender.send(request())).await.expect("send request");
    sender.close();
    let mut stream = bounded(call).await.expect("response headers").into_inner();
    assert_reply(
        bounded(stream.message())
            .await
            .expect("message")
            .expect("reply"),
        "reply",
    );
    assert_missing(
        &bounded(stream.message())
            .await
            .expect_err("response EOF needs status"),
    );
    assert!(
        bounded(stream.message())
            .await
            .expect("fused stream")
            .is_none()
    );
    peer.finish(1).await;
}

#[tokio::test]
async fn unary_and_client_streaming_already_reject_missing_status() {
    let (channel, peer) =
        Peer::start(vec![Reply::missing(UNARY), Reply::missing(CLIENT_STREAM)]).await;
    let result =
        bounded(channel.unary::<HelloRequest, HelloReply>(UNARY, Request::new(request()))).await;
    assert_missing(&result.expect_err("unary requires status"));
    let (sender, call) =
        channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_STREAM, Request::new(()));
    bounded(sender.send(request())).await.expect("send request");
    sender.close();
    assert_missing(
        &bounded(call)
            .await
            .expect_err("client-streaming requires status"),
    );
    peer.finish(2).await;
}

#[tokio::test]
async fn oversized_trailers_cannot_turn_a_partial_block_into_success() {
    let mut large = Reply::ok(UNARY);
    large.terminal = Terminal::Oversized;
    let (channel, peer) = Peer::start(vec![large, Reply::ok(UNARY)]).await;
    let call = || channel.unary::<HelloRequest, HelloReply>(UNARY, Request::new(request()));
    let status = bounded(call()).await.expect_err("oversized trailer block");
    assert_eq!(status.code(), Code::Internal);
    let reply = bounded(call())
        .await
        .expect("next stream on the connection");
    assert_reply(reply.into_inner(), "reply");
    peer.finish(2).await;
}

#[tokio::test]
async fn empty_data_response_eof_requires_status() {
    let mut reply = Reply::missing(SERVER_STREAM);
    reply.chunks = vec![Bytes::new()];
    reply.hold_data = true;
    let (channel, peer) = Peer::start(vec![reply]).await;
    let mut stream = server_stream(&channel).await;
    peer.observed.permit_data.notify_one();
    assert_missing(
        &bounded(stream.message())
            .await
            .expect_err("empty DATA EOF needs status"),
    );
    assert!(
        bounded(stream.message())
            .await
            .expect("fused stream")
            .is_none()
    );
    peer.finish(1).await;
}

#[tokio::test]
async fn trailers_drain_requires_response_status() {
    let (channel, peer) = Peer::start(vec![Reply::missing(SERVER_STREAM)]).await;
    let mut stream = server_stream(&channel).await;
    assert_missing(
        &bounded(stream.trailers())
            .await
            .expect_err("drained response needs status"),
    );
    assert!(
        bounded(stream.message())
            .await
            .expect("fused stream")
            .is_none()
    );
    peer.finish(1).await;
}

#[tokio::test]
async fn explicit_ok_preserves_fragmented_messages_and_metadata() {
    let mut reply = Reply::ok(SERVER_STREAM);
    reply.chunks = vec![
        Bytes::from_static(b"\0\0"),
        Bytes::from_static(b"\0\0\x07\n"),
        Bytes::from_static(b"\x05first"),
        Bytes::from_static(SECOND),
    ];
    let (channel, peer) = Peer::start(vec![reply]).await;
    let response = bounded(
        channel
            .server_streaming::<HelloRequest, HelloReply>(SERVER_STREAM, Request::new(request())),
    )
    .await
    .expect("headers");
    assert_eq!(response.metadata().get("x-initial"), Some("kept"));
    let mut stream = response.into_inner();
    for expected in ["first", "second"] {
        assert_reply(
            bounded(stream.message())
                .await
                .expect("message")
                .expect("reply"),
            expected,
        );
    }
    assert!(
        bounded(stream.message())
            .await
            .expect("explicit OK")
            .is_none()
    );
    let metadata = bounded(stream.trailers()).await.expect("trailing metadata");
    assert_eq!(metadata.get("x-terminal"), Some("kept"));
    assert_eq!(
        metadata.get_bin("x-terminal-bin").as_deref(),
        Some([0, 1, 255].as_slice())
    );
    peer.finish(1).await;
}

#[tokio::test]
async fn explicit_error_preserves_prior_messages_details_and_metadata() {
    let mut reply = Reply::ok(SERVER_STREAM);
    reply.chunks = vec![Bytes::from_static(FIRST)];
    reply.terminal = Terminal::RichError;
    let (channel, peer) = Peer::start(vec![reply]).await;
    let mut stream = server_stream(&channel).await;
    assert_reply(
        bounded(stream.message())
            .await
            .expect("message")
            .expect("reply"),
        "first",
    );
    let status = bounded(stream.message())
        .await
        .expect_err("explicit peer error");
    assert_eq!(status.code(), Code::InvalidArgument);
    assert_eq!(status.message(), "bad input");
    assert_eq!(status.details(), [8, 1]);
    assert_eq!(status.metadata().get("x-terminal"), Some("kept"));
    assert_eq!(
        status.metadata().get_bin("x-terminal-bin").as_deref(),
        Some([0, 1, 255].as_slice())
    );
    assert!(
        bounded(stream.message())
            .await
            .expect("fused error")
            .is_none()
    );
    peer.finish(1).await;
}

#[tokio::test]
async fn valid_trailers_only_ok_remains_clean_for_both_streaming_shapes() {
    let replies = [SERVER_STREAM, BIDI]
        .into_iter()
        .map(|path| Reply {
            terminal: Terminal::HeadersOnlyOk,
            ..Reply::missing(path)
        })
        .collect();
    let (channel, peer) = Peer::start(replies).await;
    let sink = Arc::new(VecSink::new());
    let channel = channel.binary_logger(BinaryLogger::new(
        BinaryLogFilter::parse("*").expect("filter"),
        sink.clone(),
    ));
    let mut stream = server_stream(&channel).await;
    assert_eq!(
        sink.records()
            .iter()
            .filter(|r| r.entry.event == EventType::ServerTrailer)
            .count(),
        1
    );
    assert!(
        bounded(stream.message())
            .await
            .expect("trailers-only OK")
            .is_none()
    );
    assert!(
        bounded(stream.trailers())
            .await
            .expect("trailers-only metadata")
            .is_empty()
    );
    let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    sender.close();
    let mut stream = bounded(call)
        .await
        .expect("trailers-only headers")
        .into_inner();
    assert!(
        bounded(stream.message())
            .await
            .expect("trailers-only OK")
            .is_none()
    );
    peer.finish(2).await;
    let records = sink.records();
    assert!(
        records
            .iter()
            .all(|r| r.entry.event != EventType::ServerHeader)
    );
    assert_eq!(
        records
            .iter()
            .filter(|r| r.entry.event == EventType::ServerTrailer)
            .count(),
        2
    );
    // User-supplied duplex IO has no TCP peer address.
    assert!(records.iter().all(|r| r.entry.peer.is_none()));
}

#[tokio::test]
async fn server_stream_throttle_distinguishes_final_from_provisional_initial_ok() {
    let policy = r#"{"methodConfig":[{"name":[{"service":"helloworld.Greeter","method":"SayHello"}],
        "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
        "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":4,"tokenRatio":4}}"#;
    let refusal = || Reply {
        terminal: Terminal::HeadersOnlyUnavailable,
        ..Reply::missing(UNARY)
    };
    for (non_200_initial_ok, terminal, data, error) in [
        (false, Terminal::HeadersOnlyOk, &[][..], None),
        (true, Terminal::HeadersOnlyOk, &[][..], None),
        (
            true,
            Terminal::RichError,
            &[][..],
            Some(Code::InvalidArgument),
        ),
        (true, Terminal::Ok, &[0, 0][..], Some(Code::Internal)),
    ] {
        let reply = Reply {
            non_200_initial_ok,
            terminal,
            chunks: vec![Bytes::from_static(data)],
            hold_data: error.is_some(),
            ..Reply::missing(SERVER_STREAM)
        };
        let mut replies = vec![refusal(), refusal(), reply, refusal()];
        if error.is_some() {
            replies.push(refusal());
        }
        replies.push(Reply::ok(UNARY));
        let (channel, peer) = Peer::start(replies).await;
        let channel = channel.service_config(policy).expect("valid retry policy");
        let probe =
            || bounded(channel.unary::<HelloRequest, HelloReply>(UNARY, Request::new(request())));
        // Two qualifying failures leave the bucket exactly at its threshold.
        assert_eq!(probe().await.expect_err("drain").code(), Code::Unavailable);
        assert_eq!(channel.retry_stats().policy_retries, 1);
        let mut stream = server_stream(&channel).await;
        if let Some(code) = error {
            let pending = probe().await.expect_err("open initial OK cannot refund");
            assert_eq!(pending.code(), Code::Unavailable);
            assert_eq!(channel.retry_stats().policy_retries, 1);
            peer.observed.permit_data.notify_one();
            let final_status = bounded(stream.message()).await.expect_err("terminal error");
            assert_eq!(final_status.code(), code);
            for _ in 0..2 {
                drop(bounded(stream.trailers()).await);
            }
        }
        // Probe while the stream is still live. A headers-only OK needs no read or drop.
        let outcome = probe().await.map(|_| ()).map_err(|s| s.code());
        let expected = if error.is_none() {
            Ok(())
        } else {
            Err(Code::Unavailable)
        };
        assert_eq!(outcome, expected);
        peer.finish(5).await;
    }
}

fn unary_call(channel: &Channel, path: &'static str) -> pbrs_grpc::Call<Response<HelloReply>> {
    channel.unary(path, Request::new(request()))
}

#[tokio::test]
async fn hedge_throttle_preserves_the_running_original() {
    let original = Reply {
        terminal: Terminal::HeldOk,
        ..Reply::ok(UNARY)
    };
    let nonfatal = Reply {
        terminal: Terminal::HeadersOnlyUnavailable,
        ..Reply::missing(UNARY)
    };
    let (channel, peer) = Peer::start(vec![original, nonfatal]).await;
    let channel = channel
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":3,"hedgingDelay":"30s","nonFatalStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":2,"tokenRatio":1}}"#,
        )
        .expect("hedging policy");
    let call = tokio::spawn(unary_call(&channel, UNARY));
    bounded(peer.observed.waiting_headers.notified()).await;
    // Make precisely the second attempt eligible while the first has sent no response.
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(30)).await;
    tokio::time::resume();
    bounded(async {
        while channel.retry_stats().throttled == 0 {
            assert!(
                !call.is_finished(),
                "the original attempt is still in flight"
            );
            assert!(
                channel.retry_stats().hedged_sends <= 1,
                "third attempt dispatched"
            );
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(peer.observed.calls.load(Ordering::SeqCst), 2);
    peer.observed.release_headers.notify_one();
    let response = bounded(call)
        .await
        .expect("join")
        .expect("original survives throttling");
    assert_reply(response.into_inner(), "reply");
    assert_eq!(channel.retry_stats().hedged_sends, 1);
    peer.finish(2).await;
}

#[tokio::test]
async fn hedge_throttle_exempts_cancellation_local_decode_and_fatal_status() {
    const PROBE: &str = "/test.Budget/Probe";
    let policy = r#"{"methodConfig":[
      {"name":[{"service":"helloworld.Greeter","method":"SayHello"}],"hedgingPolicy":{
        "maxAttempts":2,"hedgingDelay":"30s","nonFatalStatusCodes":["CANCELLED","INTERNAL"]}},
      {"name":[{"service":"test.Budget","method":"Probe"}],"retryPolicy":{
        "maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s","backoffMultiplier":1,
        "retryableStatusCodes":["UNAVAILABLE"]}}],"retryThrottling":{"maxTokens":4,"tokenRatio":1}}"#;
    for (terminal, bytes, code) in [
        (Terminal::HeldOk, REPLY, Code::Cancelled),
        (
            Terminal::Ok,
            &b"\x00\x00\x00\x00\x01\x80"[..],
            Code::Internal,
        ),
        (Terminal::RichError, REPLY, Code::InvalidArgument),
    ] {
        let first = Reply {
            terminal,
            chunks: vec![Bytes::from_static(bytes)],
            ..Reply::ok(UNARY)
        };
        let retryable = Reply {
            terminal: Terminal::HeadersOnlyUnavailable,
            ..Reply::missing(PROBE)
        };
        let (channel, peer) = Peer::start(vec![first, retryable, Reply::ok(PROBE)]).await;
        let channel = channel
            .service_config(policy)
            .expect("hedge and probe policies");
        let call = unary_call(&channel, UNARY);
        let handle = call.handle();
        let task = tokio::spawn(call);
        if code == Code::Cancelled {
            bounded(peer.observed.waiting_headers.notified()).await;
            handle.cancel();
            bounded(peer.observed.cancelled_before_headers.notified()).await;
        }
        let status = bounded(task).await.expect("join").expect_err("first call");
        assert_eq!(status.code(), code);
        // The probe debits once. From a full bucket 4 -> 3 permits its retry.
        // An incorrect debit on the first call would take 3 -> 2 and suppress it.
        let reply = bounded(unary_call(&channel, PROBE))
            .await
            .expect("probe may retry");
        assert_reply(reply.into_inner(), "reply");
        assert_eq!(channel.retry_stats().policy_retries, 1);
        assert_eq!(peer.observed.calls.load(Ordering::SeqCst), 3);
    }
}

#[tokio::test]
async fn header_only_missing_status_is_rejected_at_call_completion() {
    let reply = Reply {
        terminal: Terminal::HeadersOnlyMissing,
        ..Reply::missing(SERVER_STREAM)
    };
    let (channel, peer) = Peer::start(vec![reply]).await;
    let result = bounded(
        channel
            .server_streaming::<HelloRequest, HelloReply>(SERVER_STREAM, Request::new(request())),
    )
    .await;
    assert_missing(&result.expect_err("headers-only needs status"));
    peer.finish(1).await;
}

#[tokio::test]
async fn malformed_frame_and_message_cap_precede_missing_status() {
    for bytes in [b"\0\0".as_slice(), b"\0\0\0\0\x07\n\x05rep".as_slice()] {
        let mut reply = Reply::missing(SERVER_STREAM);
        reply.chunks = vec![Bytes::copy_from_slice(bytes)];
        let (channel, peer) = Peer::start(vec![reply]).await;
        let mut stream = server_stream(&channel).await;
        assert_eq!(
            bounded(stream.message())
                .await
                .expect_err("incomplete frame")
                .code(),
            Code::Internal
        );
        peer.finish(1).await;
    }
    let (channel, peer) = Peer::start(vec![Reply::missing(SERVER_STREAM)]).await;
    let channel = channel.max_decoding_message_size(1);
    let mut stream = server_stream(&channel).await;
    assert_eq!(
        bounded(stream.message())
            .await
            .expect_err("native message cap")
            .code(),
        Code::ResourceExhausted
    );
    peer.finish(1).await;
}

struct HalfCloseEcho {
    completed: Arc<AtomicUsize>,
}

impl HalfCloseEcho {
    async fn drain(&self, mut stream: Streaming<HelloRequest>) -> HelloReply {
        let mut count = 0;
        while let Some(request) = stream
            .message()
            .await
            .expect("request message or clean half-close")
        {
            assert_eq!(request.name().to_str().expect("request UTF-8"), "request");
            count += 1;
        }
        self.completed.fetch_add(1, Ordering::SeqCst);
        named_reply(count.to_string())
    }
}

impl Greeter for HalfCloseEcho {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("unused fixture shape"))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Ok(Response::new(self.drain(request.into_inner()).await))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("unused fixture shape"))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let reply = self.drain(request.into_inner()).await;
        let (sender, stream) = Streaming::channel(1);
        sender.send(reply).await?;
        sender.close();
        Ok(Response::new(stream))
    }
}

struct StreamRelay {
    upstream: Channel,
    path: &'static str,
}

impl Greeter for StreamRelay {
    async fn server_hello(
        &self,
        req: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        if self.path == BIDI {
            let (sender, call) = self.upstream.bidi(BIDI, Request::new(()));
            sender.send(req.into_inner()).await?;
            sender.close();
            call.await
        } else {
            self.upstream.server_streaming(SERVER_STREAM, req).await
        }
    }
}

async fn check_relayed_budget(terminal: Terminal) {
    let success = matches!(terminal, Terminal::Ok);
    for path in [BIDI, SERVER_STREAM] {
        let (upstream, peer) = upload_budget_peer(
            Reply {
                terminal,
                ..Reply::ok(path)
            },
            success,
        )
        .await;
        let relay = Server::new(GreeterServer::new(StreamRelay {
            upstream: upstream.clone(),
            path,
        }));
        let (client_io, relay_io) = tokio::io::duplex(64 * 1024);
        let exercise = async {
            let downstream = bounded(Channel::from_io(client_io, "localhost"))
                .await
                .expect("relay handshake");
            let response = bounded(downstream.server_streaming::<HelloRequest, HelloReply>(
                SERVER_STREAM,
                Request::new(request()),
            ))
            .await
            .expect("relay headers");
            assert_eq!(response.metadata().get("x-initial"), Some("kept"));
            let mut stream = response.into_inner();
            assert_reply(
                bounded(stream.message())
                    .await
                    .expect("relay DATA")
                    .expect("one message"),
                "reply",
            );
            let end = bounded(stream.message()).await;
            if success {
                assert!(end.expect("relayed OK").is_none());
            } else {
                let error = end.expect_err("relayed peer failure");
                assert_eq!(error.code(), Code::InvalidArgument);
                assert_eq!(error.metadata().get("x-terminal"), Some("kept"));
                assert_eq!(
                    error.retry_pushback(),
                    Some(pbrs_grpc::Pushback::DoNotRetry)
                );
            }
            assert_upload_probe(&upstream, &peer, success, success).await;
        };
        tokio::select! {
            result = relay.serve_connection(relay_io) => panic!("relay exited during the call: {result:?}"),
            () = exercise => {}
        }
    }
}

#[tokio::test]
async fn wire_backed_relay_credits_upstream_once_it_finishes() {
    check_relayed_budget(Terminal::Ok).await;
}

#[tokio::test]
async fn wire_backed_relay_debits_qualifying_upstream_failure() {
    check_relayed_budget(Terminal::NegativePushback).await;
}

#[tokio::test]
async fn native_request_half_closes_remain_accepted() {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let completed = Arc::new(AtomicUsize::new(0));
    let observed = completed.clone();
    let task = tokio::spawn(async move {
        Server::new(GreeterServer::new(HalfCloseEcho { completed }))
            .serve_connection(server)
            .await
            .expect("native fixture server");
    });
    let peer = Peer {
        task: Some(task),
        observed: Arc::new(Observed::default()),
    };
    let channel = bounded(Channel::from_io(client, "localhost"))
        .await
        .expect("native handshake");
    for count in [0, 2] {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_STREAM, Request::new(()));
        for _ in 0..count {
            bounded(sender.send(request())).await.expect("request");
        }
        sender.close();
        assert_reply(
            bounded(call)
                .await
                .expect("client-streaming half-close")
                .into_inner(),
            &count.to_string(),
        );
        let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
        for _ in 0..count {
            bounded(sender.send(request())).await.expect("request");
        }
        sender.close();
        let mut stream = bounded(call).await.expect("bidi half-close").into_inner();
        assert_reply(
            bounded(stream.message())
                .await
                .expect("message")
                .expect("reply"),
            &count.to_string(),
        );
        assert!(
            bounded(stream.message())
                .await
                .expect("server final status")
                .is_none()
        );
    }
    assert_eq!(observed.load(Ordering::SeqCst), 4);
    peer.finish(0).await;
}

#[tokio::test]
async fn terminal_error_drop_returns_rpc_and_byte_permits_for_recovery() {
    let (channel, peer) = Peer::start(vec![Reply::missing(SERVER_STREAM), Reply::ok(UNARY)]).await;
    let channel = channel.max_concurrent_rpcs(1).byte_budget(256);
    let tracker = channel.byte_budget_tracker().clone();
    let mut stream = server_stream(&channel).await;
    assert_reply(
        bounded(stream.message())
            .await
            .expect("message")
            .expect("reply"),
        "reply",
    );
    assert_missing(
        &bounded(stream.message())
            .await
            .expect_err("missing status is terminal error"),
    );
    // Reapplying the same cap to a configured clone must preserve the
    // original stream's charge, even after its final status was observed.
    let clone = channel
        .clone()
        .service_config("{}")
        .expect("service config")
        .max_concurrent_rpcs(1);
    let rejected =
        bounded(clone.unary::<HelloRequest, HelloReply>(UNARY, Request::new(request()))).await;
    assert_eq!(
        rejected
            .expect_err("live stream still owns its RPC slot")
            .code(),
        Code::ResourceExhausted
    );
    drop(stream);
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    assert!(
        tracker.peak_allocated() > 0,
        "actual request bytes were accounted"
    );
    let response =
        bounded(channel.unary::<HelloRequest, HelloReply>(UNARY, Request::new(request())))
            .await
            .expect("same-connection recovery after Drop");
    assert_reply(response.into_inner(), "reply");
    assert_eq!(tracker.allocated(), 0);
    assert_eq!(tracker.active_byte_permit_tokens(), 0);
    peer.finish(2).await;
}

async fn terminal_for_shape(channel: &Channel, path: &'static str) -> Status {
    if path == UNARY {
        return bounded(channel.unary::<HelloRequest, HelloReply>(path, Request::new(request())))
            .await
            .expect_err("partial unary response must fail");
    }
    if path == CLIENT_STREAM {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(path, Request::new(()));
        bounded(sender.send(request())).await.expect("send request");
        sender.close();
        return bounded(call)
            .await
            .expect_err("partial upload response must fail");
    }
    let mut stream = if path == SERVER_STREAM {
        server_stream(channel).await
    } else {
        let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(path, Request::new(()));
        bounded(sender.send(request())).await.expect("send request");
        sender.close();
        bounded(call).await.expect("bidi headers").into_inner()
    };
    let status = bounded(stream.message())
        .await
        .expect_err("partial response must fail");
    assert!(
        bounded(stream.message())
            .await
            .expect("fused error")
            .is_none()
    );
    status
}

#[tokio::test]
async fn partial_response_preserves_explicit_peer_errors_for_all_shapes() {
    for partial in [b"\0\0".as_slice(), b"\0\0\0\0\x40\n".as_slice()] {
        for (terminal, code, message) in [
            (Terminal::RichError, Code::InvalidArgument, "bad input"),
            (
                Terminal::DeadlineExceeded,
                Code::DeadlineExceeded,
                "deadline mid-frame",
            ),
        ] {
            for path in [UNARY, CLIENT_STREAM, SERVER_STREAM, BIDI] {
                let reply = Reply {
                    path,
                    chunks: vec![Bytes::copy_from_slice(partial)],
                    terminal,
                    expected_attempt: None,
                    non_200_initial_ok: false,
                    hold_data: false,
                };
                let (channel, peer) = Peer::start(vec![reply]).await;
                let sink = Arc::new(VecSink::new());
                let channel = channel.binary_logger(BinaryLogger::new(
                    BinaryLogFilter::parse("*").expect("log filter"),
                    sink.clone(),
                ));
                let status = terminal_for_shape(&channel, path).await;
                assert_eq!(status.code(), code, "path {path}");
                assert_eq!(status.message(), message);
                assert_eq!(status.metadata().get("x-terminal"), Some("kept"));
                if matches!(terminal, Terminal::RichError) {
                    assert_eq!(status.details(), [8, 1]);
                }
                let records = sink.records();
                let trailers: Vec<_> = records
                    .iter()
                    .filter(|record| record.entry.event == EventType::ServerTrailer)
                    .collect();
                assert_eq!(trailers.len(), 1, "one terminal log for {path}");
                let trailer = trailers.first().expect("terminal log");
                let Some(Payload::Trailer(trailer)) = &trailer.entry.payload else {
                    panic!("terminal trailer payload");
                };
                assert_eq!(
                    trailer.status_code,
                    u32::try_from(status.code().to_i32()).expect("nonnegative status code")
                );
                assert_eq!(trailer.status_message, message);
                assert_eq!(trailer.status_details.as_slice(), status.details());
                assert!(
                    trailer
                        .metadata
                        .iter()
                        .any(|(key, value)| key == "x-terminal" && value.as_slice() == b"kept"),
                    "terminal metadata logged for {path}"
                );
                peer.finish(1).await;
            }
        }
    }
}

#[tokio::test]
async fn partial_response_with_ok_missing_or_malformed_status_is_still_invalid() {
    for partial in [b"\0\0".as_slice(), b"\0\0\0\0\x40\n".as_slice()] {
        for terminal in [Terminal::Ok, Terminal::Missing, Terminal::Malformed] {
            for path in [UNARY, CLIENT_STREAM, SERVER_STREAM, BIDI] {
                let reply = Reply {
                    path,
                    chunks: vec![Bytes::copy_from_slice(partial)],
                    terminal,
                    expected_attempt: None,
                    non_200_initial_ok: false,
                    hold_data: false,
                };
                let (channel, peer) = Peer::start(vec![reply]).await;
                let status = terminal_for_shape(&channel, path).await;
                assert_eq!(status.code(), Code::Internal, "path {path}");
                assert_eq!(status.message(), "truncated gRPC frame");
                peer.finish(1).await;
            }
        }
    }
}

type UploadResult = Result<Option<Streaming<HelloReply>>, Status>;

fn begin_upload(
    channel: &Channel,
    path: &'static str,
) -> (
    pbrs_grpc::StreamSender<HelloRequest>,
    JoinHandle<UploadResult>,
) {
    if path == BIDI {
        let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(path, Request::new(()));
        (
            sender,
            tokio::spawn(async move { call.await.map(|response| Some(response.into_inner())) }),
        )
    } else {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(path, Request::new(()));
        (
            sender,
            tokio::spawn(async move {
                call.await.map(|response| {
                    assert_reply(response.into_inner(), "reply");
                    None
                })
            }),
        )
    }
}

async fn upload_budget_peer(target: Reply, at_threshold: bool) -> (Channel, Peer) {
    budget_peer(target, at_threshold, RetryScope::All).await
}

#[derive(Clone, Copy, Debug)]
enum RetryScope {
    All,
    ProbeOnly,
}

async fn budget_peer(target: Reply, at_threshold: bool, scope: RetryScope) -> (Channel, Peer) {
    budget_peer_with_credit(target, at_threshold, scope, 4).await
}

async fn budget_peer_with_credit(
    target: Reply,
    at_threshold: bool,
    scope: RetryScope,
    credit: u32,
) -> (Channel, Peer) {
    budget_peer_with_limit(target, at_threshold, scope, credit, 4).await
}

async fn budget_peer_with_limit(
    target: Reply,
    at_threshold: bool,
    scope: RetryScope,
    credit: u32,
    limit: u32,
) -> (Channel, Peer) {
    let unavailable = |attempt| Reply {
        terminal: Terminal::HeadersOnlyUnavailable,
        expected_attempt: Some(attempt),
        ..Reply::missing(UNARY)
    };
    let mut replies = Vec::new();
    if at_threshold {
        assert_eq!(limit, 4, "two seed failures must drain the bucket to half");
        replies.extend([unavailable(0), unavailable(1)]);
    }
    let retry = Reply {
        expected_attempt: Some(1),
        ..Reply::ok(UNARY)
    };
    replies.extend([target, unavailable(0), retry]);
    let (channel, peer) = Peer::start(replies).await;
    let name = match scope {
        RetryScope::All => serde_json::json!({}),
        RetryScope::ProbeOnly => {
            serde_json::json!({"service":"helloworld.Greeter","method":"SayHello"})
        }
    };
    // Include CANCELLED and INTERNAL so a local reset or codec failure
    // misclassified as a peer status would affect the next probe.
    let config = serde_json::json!({
        "methodConfig": [{"name": [name], "retryPolicy": {
            "maxAttempts": 2, "initialBackoff": "0s", "maxBackoff": "0s", "backoffMultiplier": 1,
            "retryableStatusCodes": ["UNAVAILABLE","DEADLINE_EXCEEDED","INTERNAL","CANCELLED"]
        }}],
        "retryThrottling": {"maxTokens": limit, "tokenRatio": credit}
    });
    let channel = channel
        .service_config(&config.to_string())
        .expect("upload/probe policy");
    if at_threshold {
        let status = bounded(unary_call(&channel, UNARY))
            .await
            .expect_err("drain to two tokens");
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(channel.retry_stats().policy_retries, 1);
    }
    (channel, peer)
}

async fn assert_upload_probe(channel: &Channel, peer: &Peer, at_threshold: bool, retries: bool) {
    let outcome = bounded(unary_call(channel, UNARY))
        .await
        .map(|r| assert_reply(r.into_inner(), "reply"))
        .map_err(|s| s.code());
    assert_eq!(
        outcome,
        if retries {
            Ok(())
        } else {
            Err(Code::Unavailable)
        }
    );
    assert_eq!(
        channel.retry_stats().policy_retries,
        u64::from(at_threshold) + u64::from(retries)
    );
    assert_eq!(
        peer.observed.calls.load(Ordering::SeqCst),
        2 * usize::from(at_threshold) + 2 + usize::from(retries)
    );
}

#[tokio::test]
async fn upload_shapes_account_for_terminal_wire_status_without_replay() {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Read {
        Finish,
        Headers,
        Open,
        DropOpen,
    }
    for path in [CLIENT_STREAM, BIDI] {
        let bidi = path == BIDI;
        let headers_error = (!bidi).then_some(Code::Internal);
        for (terminal, bytes, read, error, change) in [
            (Terminal::Ok, REPLY, Read::Finish, None, 1),
            (
                Terminal::HeadersOnlyOk,
                REPLY,
                Read::Headers,
                headers_error,
                i32::from(bidi),
            ),
            (
                Terminal::DeadlineExceeded,
                REPLY,
                Read::Finish,
                Some(Code::DeadlineExceeded),
                -1,
            ),
            (
                Terminal::NegativePushback,
                REPLY,
                Read::Finish,
                Some(Code::InvalidArgument),
                -1,
            ),
            (
                Terminal::Ok,
                &[0, 0][..],
                Read::Finish,
                Some(Code::Internal),
                0,
            ),
            (Terminal::Ok, REPLY, Read::Open, None, 0),
            (Terminal::Ok, REPLY, Read::DropOpen, None, 0),
        ] {
            let hold_data = matches!(read, Read::Open | Read::DropOpen);
            if hold_data && !bidi {
                continue;
            }
            // From full, an extra debit suppresses the probe. At half, a credit enables it.
            for at_threshold in [false, true] {
                if (change > 0 && !at_threshold) || (change < 0 && at_threshold) {
                    continue;
                }
                let target = Reply {
                    terminal,
                    chunks: vec![Bytes::from_static(bytes)],
                    hold_data,
                    ..Reply::ok(path)
                };
                let (channel, peer) = upload_budget_peer(target, at_threshold).await;
                let (sender, task) = begin_upload(&channel, path);
                bounded(sender.send(request())).await.expect("request DATA");
                sender.close();
                let result = bounded(task).await.expect("upload call");
                let (mut stream, mut code) = match result {
                    Ok(stream) => (stream, None),
                    Err(status) => (None, Some(status.code())),
                };
                if let Some(response) = &mut stream {
                    if read == Read::Finish {
                        code = bounded(response.trailers()).await.err().map(|s| s.code());
                    }
                }
                assert_eq!(code, error, "{path}");
                if read == Read::DropOpen {
                    drop(stream.take());
                }
                // For headers-only bidi, the peer already ended the response. No read or drop.
                let retries = if at_threshold {
                    change > 0
                } else {
                    change >= 0
                };
                assert_upload_probe(&channel, &peer, at_threshold, retries).await;
                drop(stream);
            }
        }
    }
}

#[tokio::test]
async fn forwarded_peer_failure_does_not_debit_the_upload_target() {
    for (terminal, code, pushback) in [
        (
            Terminal::NegativePushback,
            Code::InvalidArgument,
            Some(pbrs_grpc::Pushback::DoNotRetry),
        ),
        (Terminal::RefusedStream, Code::Unavailable, None),
    ] {
        let (source, source_peer) = Peer::start(vec![Reply {
            terminal,
            ..Reply::ok(CLIENT_STREAM)
        }])
        .await;
        let (source_sender, source_task) = begin_upload(&source, CLIENT_STREAM);
        source_sender.close();
        let forwarded = bounded(source_task)
            .await
            .expect("source call")
            .expect_err("source RPC refused");
        assert_eq!(forwarded.code(), code);
        assert_eq!(forwarded.retry_pushback(), pushback);
        if matches!(terminal, Terminal::RefusedStream) {
            assert!(
                std::error::Error::source(&forwarded).is_some(),
                "HTTP/2 reset cause"
            );
        }
        source_peer.finish(1).await;
        for path in [CLIENT_STREAM, BIDI] {
            for at_threshold in [false, true] {
                let target = Reply {
                    terminal: Terminal::AwaitProducerReset,
                    ..Reply::ok(path)
                };
                let (channel, peer) = upload_budget_peer(target, at_threshold).await;
                let (sender, task) = begin_upload(&channel, path);
                bounded(sender.send(request()))
                    .await
                    .expect("start target RPC");
                bounded(peer.observed.waiting_headers.notified()).await;
                bounded(sender.fail(forwarded.clone())).await;
                let status = bounded(task)
                    .await
                    .expect("target call")
                    .expect_err("producer failed");
                assert_eq!(status.code(), code);
                assert_eq!(status.retry_pushback(), pushback);
                bounded(peer.observed.cancelled_before_headers.notified()).await;
                assert_upload_probe(&channel, &peer, at_threshold, !at_threshold).await;
            }
        }
    }
}

tokio::task_local! {
    static DECODE_REPLY: Box<dyn Fn() -> Result<CodecReply, Status> + Send + Sync>;
}

#[derive(Debug)]
struct CodecReply;

impl pbrs_grpc::CodecMessage for CodecReply {
    fn encoded_len(&self) -> usize {
        0
    }
    fn encode_payload<W: pbrs::WireOut>(&self, _: &mut W) -> Result<(), Status> {
        Ok(())
    }
    fn empty() -> Self {
        Self
    }
    fn prefers_slice_decode(len: usize) -> bool {
        len == 7
    }
    fn decode_payload_slice(payload: &[u8]) -> Result<Self, Status> {
        assert_eq!(payload, b"\n\x05reply");
        DECODE_REPLY.with(|decode| decode())
    }
    fn decode_payload(payload: Bytes) -> Result<Self, Status> {
        assert_eq!(payload.as_ref(), b"\n\x06second");
        DECODE_REPLY.with(|decode| decode())
    }
}

#[tokio::test]
async fn upload_response_codec_cannot_charge_the_target_for_a_forwarded_error() {
    let status = foreign_refusal().await;
    DECODE_REPLY
        .scope(Box::new(move || Err(status.clone())), async {
            for bytes in [REPLY, SECOND] {
                let target = Reply {
                    chunks: vec![Bytes::from_static(bytes)],
                    ..Reply::ok(CLIENT_STREAM)
                };
                let (channel, peer) = upload_budget_peer(target, false).await;
                let (sender, call) = channel
                    .client_streaming::<HelloRequest, CodecReply>(CLIENT_STREAM, Request::new(()));
                sender.close();
                let error = bounded(call)
                    .await
                    .expect_err("custom reply decoder rejected the RPC");
                assert_eq!(error.code(), Code::InvalidArgument);
                assert_eq!(
                    error.retry_pushback(),
                    Some(pbrs_grpc::Pushback::DoNotRetry)
                );
                assert_upload_probe(&channel, &peer, false, true).await;
                peer.finish(3).await;
            }
        })
        .await;
}

#[tokio::test(start_paused = true)]
async fn streaming_decode_preserves_deadline_for_a_forwarded_peer_status() {
    let (source, original) = Peer::start(vec![Reply {
        terminal: Terminal::HeadersOnlyUnavailable,
        ..Reply::ok(UNARY)
    }])
    .await;
    let foreign = bounded(unary_call(&source, UNARY))
        .await
        .expect_err("other RPC");
    assert_eq!(foreign.code(), Code::Unavailable);
    original.finish(1).await;

    let reject = move || {
        // The decoder crosses the deadline and returns a real status from
        // another call. This stream has not read its own trailers yet.
        deadline::advance_without_yield(Duration::from_secs(6));
        Err(foreign.clone())
    };
    DECODE_REPLY
        .scope(Box::new(reject), async {
            for bytes in [REPLY, SECOND] {
                let (channel, peer) = Peer::start(vec![Reply {
                    chunks: vec![Bytes::from_static(bytes)],
                    ..Reply::ok(SERVER_STREAM)
                }])
                .await;
                let mut req = Request::new(request());
                req.set_timeout(Duration::from_secs(5));
                let mut replies = channel
                    .server_streaming::<HelloRequest, CodecReply>(SERVER_STREAM, req)
                    .await
                    .expect("response headers")
                    .into_inner();
                let start = tokio::time::Instant::now();
                let error = replies.message().await.expect_err("decode crossed expiry");
                assert_eq!(start.elapsed(), Duration::from_secs(6));
                assert_eq!(error.code(), Code::DeadlineExceeded);
                peer.finish(1).await;
            }
        })
        .await;
}

#[derive(Clone, Copy, Debug)]
enum DecoderAction {
    ForwardError,
    CancelThenForwardError,
    CancelThenSucceed,
}

impl DecoderAction {
    fn decode(
        self,
        handle: &pbrs_grpc::CallHandle,
        foreign: &Status,
    ) -> Result<CodecReply, Status> {
        if !matches!(self, Self::ForwardError) {
            handle.cancel();
            assert!(handle.is_cancelled());
        }
        match self {
            Self::CancelThenSucceed => Ok(CodecReply),
            _ => Err(foreign.clone()),
        }
    }
}

async fn decode_response<T: std::fmt::Debug>(
    read: impl Future<Output = Result<T, Status>>,
    handle: pbrs_grpc::CallHandle,
    foreign: Status,
    action: DecoderAction,
) -> Status {
    let decode = move || action.decode(&handle, &foreign);
    DECODE_REPLY
        .scope(Box::new(decode), bounded(read))
        .await
        .expect_err("decoder either failed or cancelled the call")
}

async fn decoder_outcome(
    channel: &Channel,
    path: &'static str,
    foreign: Status,
    action: DecoderAction,
) -> Status {
    if path == UNARY || path == CLIENT_STREAM {
        let call = if path == UNARY {
            channel.unary::<HelloRequest, CodecReply>(path, Request::new(request()))
        } else {
            let (sender, call) =
                channel.client_streaming::<HelloRequest, CodecReply>(path, Request::new(()));
            sender.close();
            call
        };
        let handle = call.handle();
        return decode_response(call, handle, foreign, action).await;
    }
    let call = if path == SERVER_STREAM {
        channel.server_streaming::<HelloRequest, CodecReply>(path, Request::new(request()))
    } else {
        let (sender, call) = channel.bidi::<HelloRequest, CodecReply>(path, Request::new(()));
        sender.close();
        call
    };
    let handle = call.handle();
    let mut replies = bounded(call).await.expect("headers").into_inner();
    let status = decode_response(replies.message(), handle, foreign, action).await;
    assert!(
        bounded(replies.message())
            .await
            .expect("terminal read")
            .is_none()
    );
    status
}

async fn foreign_refusal() -> Status {
    let (source, original) = Peer::start(vec![Reply {
        terminal: Terminal::NegativePushback,
        ..Reply::ok(UNARY)
    }])
    .await;
    let foreign = bounded(unary_call(&source, UNARY))
        .await
        .expect_err("other RPC refused retries");
    assert_eq!(foreign.code(), Code::InvalidArgument);
    assert_eq!(
        foreign.retry_pushback(),
        Some(pbrs_grpc::Pushback::DoNotRetry)
    );
    original.finish(1).await;
    foreign
}

#[tokio::test]
async fn direct_decoder_cancel_without_a_retry_policy() {
    let foreign = foreign_refusal().await;
    for path in [UNARY, CLIENT_STREAM] {
        // Closed uploads take a separate response path without a deadline.
        for timed in [false, true] {
            for action in [
                DecoderAction::CancelThenForwardError,
                DecoderAction::CancelThenSucceed,
            ] {
                let (mut channel, peer) = Peer::start(vec![Reply::ok(path)]).await;
                if timed {
                    channel = channel.timeout(Duration::from_secs(10));
                }
                let status = decoder_outcome(&channel, path, foreign.clone(), action).await;
                assert_eq!(
                    status.code(),
                    Code::Cancelled,
                    "{path} {action:?} timed={timed}"
                );
                assert_eq!(status.retry_pushback(), None);
                peer.finish(1).await;
            }
        }
    }
}

async fn check_decoder_cancel(path: &'static str) {
    let foreign = foreign_refusal().await;
    for action in [
        DecoderAction::ForwardError,
        DecoderAction::CancelThenForwardError,
        DecoderAction::CancelThenSucceed,
    ] {
        for at_threshold in [false, true] {
            // REPLY takes the borrowed path. SECOND requires an owned payload.
            for (bytes, logged) in [(REPLY, false), (SECOND, false), (SECOND, true)] {
                let target = Reply {
                    chunks: vec![Bytes::from_static(bytes)],
                    ..Reply::ok(path)
                };
                let (mut channel, peer) = upload_budget_peer(target, at_threshold).await;
                let sink = Arc::new(VecSink::new());
                if logged {
                    channel = channel.binary_logger(BinaryLogger::new(
                        BinaryLogFilter::parse("*").expect("log filter"),
                        sink.clone(),
                    ));
                }
                let status = decoder_outcome(&channel, path, foreign.clone(), action).await;
                if matches!(action, DecoderAction::ForwardError) {
                    assert_eq!(status.code(), foreign.code());
                    assert_eq!(status.retry_pushback(), foreign.retry_pushback());
                } else {
                    assert_eq!(
                        status.code(),
                        Code::Cancelled,
                        "{path} {action:?} {bytes:?}"
                    );
                    assert_eq!(status.retry_pushback(), None);
                    if logged {
                        let records = sink.records();
                        let count =
                            |event| records.iter().filter(|r| r.entry.event == event).count();
                        assert_eq!(count(EventType::ServerMessage), 1);
                        assert_eq!(count(EventType::Cancel), 1);
                        assert_eq!(count(EventType::ServerTrailer), 0);
                    }
                }
                // From full, an incorrect debit suppresses the probe's retry.
                // From half, an incorrect success credit enables it.
                assert_upload_probe(&channel, &peer, at_threshold, !at_threshold).await;
                peer.finish(if at_threshold { 4 } else { 3 }).await;
            }
        }
    }
}

#[tokio::test]
async fn unary_decoder_cancel() {
    check_decoder_cancel(UNARY).await;
}

#[tokio::test]
async fn client_streaming_decoder_cancel() {
    check_decoder_cancel(CLIENT_STREAM).await;
}

#[tokio::test]
async fn server_streaming_decoder_cancel() {
    check_decoder_cancel(SERVER_STREAM).await;
}

#[tokio::test]
async fn bidi_decoder_cancel() {
    check_decoder_cancel(BIDI).await;
}
