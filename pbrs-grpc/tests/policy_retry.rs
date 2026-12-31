//! A6 service-config retry, hedging, throttling, and pushback over native RPCs.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests"
)]

#[path = "policy_retry/binlog.rs"]
mod binlog;
mod common;
#[path = "policy_retry/credit.rs"]
mod credit;

use common::{name_of, name_of_request, req, serve};
use pbrs_grpc::codec::CodecMessage;
use pbrs_grpc::hello::{Greeter, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Pushback, Request, Response, ServerConfig, Status, Streaming};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const SAY_HELLO: &str = "/helloworld.Greeter/SayHello";
const SERVER_HELLO: &str = "/helloworld.Greeter/ServerHello";
const CLIENT_HELLO: &str = "/helloworld.Greeter/ClientHello";
const STREAM_HELLO: &str = "/helloworld.Greeter/StreamHello";
const UPLOAD_POLICY: &str = r#"{"methodConfig":[{
    "name":[{"service":"helloworld.Greeter","method":"ClientHello"}],
    "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#;
const CALL_BUDGET: Duration = Duration::from_secs(15);

struct AttemptObserver {
    ended: Arc<tokio::sync::Notify>,
    ready: AtomicUsize,
    cancel_on_retry_ready: Option<Arc<OnceLock<pbrs_grpc::CallHandle>>>,
}

impl pbrs_grpc::LifecycleObserver for AttemptObserver {
    fn on_attempt_end(&self, _: &pbrs_grpc::AttemptLabels<'_>, status: &Status, _: Duration) {
        if status.code() != Code::Ok {
            self.ended.notify_one();
        }
    }

    fn on_queue_wait(&self, _: &pbrs_grpc::CallLabels<'_>, _: Duration) {
        if let Some(handle) = &self.cancel_on_retry_ready {
            if self.ready.fetch_add(1, Ordering::SeqCst) == 1 {
                handle.get().expect("call handle registered").cancel();
            }
        }
    }
}

type SingleRequestResult = Result<Option<Streaming<HelloReply>>, Status>;

fn begin_single_request(
    channel: &Channel,
    request: Request<HelloRequest>,
    server_stream: bool,
) -> (
    pbrs_grpc::CallHandle,
    tokio::task::JoinHandle<SingleRequestResult>,
) {
    if server_stream {
        let call = channel.server_streaming::<_, HelloReply>(SERVER_HELLO, request);
        (
            call.handle(),
            tokio::spawn(async move { call.await.map(|response| Some(response.into_inner())) }),
        )
    } else {
        let call = channel.unary::<_, HelloReply>(SAY_HELLO, request);
        (
            call.handle(),
            tokio::spawn(async move { call.await.map(|_| None) }),
        )
    }
}

fn single_request_calls(service: &Scripted, server_stream: bool) -> usize {
    if server_stream {
        service.stream_calls()
    } else {
        service.calls()
    }
}

async fn follow_up_single_request(channel: &Channel, server_stream: bool) {
    if server_stream {
        assert_eq!(
            collect_stream(channel).await.expect("stream follow-up"),
            ["follow-up"]
        );
    } else {
        assert_eq!(
            name_of(say_hello(channel).await.expect("unary follow-up").get_ref()),
            "follow-up"
        );
    }
}

struct ObservableRequest {
    encoded: Arc<AtomicUsize>,
    message: HelloRequest,
}

struct OwnedRequestBytes {
    bytes: Vec<u8>,
    released: Arc<tokio::sync::Notify>,
    drops: Arc<AtomicUsize>,
}

impl AsRef<[u8]> for OwnedRequestBytes {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for OwnedRequestBytes {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
        self.released.notify_one();
    }
}

struct SharedRequest {
    bytes: bytes::Bytes,
    encodings: Arc<AtomicUsize>,
}

impl CodecMessage for SharedRequest {
    fn encoded_len(&self) -> usize {
        self.bytes.len()
    }

    fn encode_payload<W: pbrs::WireOut>(&self, out: &mut W) -> Result<(), Status> {
        self.encodings.fetch_add(1, Ordering::SeqCst);
        out.put_shared(&self.bytes);
        Ok(())
    }

    fn decode_payload(_: bytes::Bytes) -> Result<Self, Status> {
        Err(Status::unimplemented("outbound-only shared codec"))
    }

    fn empty() -> Self {
        Self {
            bytes: bytes::Bytes::new(),
            encodings: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[derive(Clone, Copy)]
enum ReplayPeerFailure {
    Unavailable,
    Refused,
    None,
}

fn assert_previous_attempts(headers: &http::HeaderMap, expected: Option<usize>) {
    let mut values = headers.get_all("grpc-previous-rpc-attempts").iter();
    assert_eq!(
        values.next(),
        expected.map(http::HeaderValue::from).as_ref()
    );
    assert!(
        values.next().is_none(),
        "duplicate previous attempts header"
    );
}

type UploadAttempt = (
    http::Request<h2::RecvStream>,
    h2::server::SendResponse<bytes::Bytes>,
);

// Drive HTTP/2 separately so tests can wait for the upload half-close before replying.
async fn upload_peer() -> (
    Channel,
    tokio::sync::mpsc::UnboundedReceiver<UploadAttempt>,
    common::ServerGuard,
) {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (send, requests) = tokio::sync::mpsc::unbounded_channel();
    let guard = common::ServerGuard(tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.expect("handshake");
        while let Some(attempt) = conn.accept().await {
            if send.send(attempt.expect("request headers")).is_err() {
                break;
            }
        }
    }));
    let channel = Channel::from_io(client_io, "localhost").await.unwrap();
    (channel, requests, guard)
}

async fn upload_body(request: http::Request<h2::RecvStream>) -> Vec<u8> {
    let mut body = request.into_body();
    let mut data = Vec::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.expect("request DATA");
        data.extend_from_slice(&chunk);
        body.flow_control().release_capacity(chunk.len()).unwrap();
    }
    data
}

fn respond_upload_ok(mut respond: h2::server::SendResponse<bytes::Bytes>) {
    let head = http::Response::builder()
        .header("content-type", "application/grpc")
        .body(())
        .unwrap();
    let mut send = respond.send_response(head, false).unwrap();
    let payload = common::reply("ok").encode_to_vec().unwrap();
    send.send_data(pbrs_grpc::codec::encode(&payload, false).unwrap(), false)
        .unwrap();
    let mut trailers = http::HeaderMap::new();
    trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
    send.send_trailers(trailers).unwrap();
}

#[tokio::test]
async fn preclosed_upload_replays_only_uncommitted_retryable_responses() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Failure {
        Recover,
        Committed,
        Refused,
        Delayed,
        Throttled,
        Exhaust,
    }
    for (failure, expected_attempts, success) in [
        (Failure::Recover, 2, true),
        (Failure::Committed, 1, false),
        (Failure::Refused, 1, false),
        (Failure::Delayed, 2, true),
        (Failure::Throttled, 1, false),
        (Failure::Exhaust, 2, false),
    ] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let throttled = UPLOAD_POLICY.replacen(
            '{',
            r#"{"retryThrottling":{"maxTokens":2,"tokenRatio":1},"#,
            1,
        );
        let config = if failure == Failure::Throttled {
            &throttled
        } else {
            UPLOAD_POLICY
        };
        let channel = channel.byte_budget(1024).service_config(config).unwrap();
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
        sender.send(req("a")).await.unwrap();
        sender.send(req("b")).await.unwrap();
        sender.close();
        let mut call = tokio::spawn(call);
        let mut attempts = 0;
        let mut pushed_at: Option<Instant> = None;
        let result = tokio::time::timeout(CALL_BUDGET, async {
            loop {
                let (request, mut respond) = tokio::select! {
                    result = &mut call => break result.expect("upload task"),
                    attempt = requests.recv() => attempt.expect("upload request"),
                };
                assert!(attempts < expected_attempts, "extra attempt: {failure:?}");
                assert_eq!(request.uri().path(), CLIENT_HELLO);
                assert_previous_attempts(request.headers(), (attempts > 0).then_some(attempts));
                if let Some(sent) = pushed_at {
                    assert!(sent.elapsed() >= Duration::from_millis(20), "early retry");
                }
                attempts += 1;
                // Two distinct gRPC envelopes, in order, terminated by END_STREAM.
                assert_eq!(
                    upload_body(request).await,
                    b"\0\0\0\0\x03\x0a\x01a\0\0\0\0\x03\x0a\x01b"
                );
                if attempts == 2 && success {
                    respond_upload_ok(respond);
                    continue;
                }
                let head = http::Response::builder().header("content-type", "application/grpc");
                if failure == Failure::Committed {
                    let mut send = respond
                        .send_response(head.body(()).unwrap(), false)
                        .unwrap();
                    let mut trailers = http::HeaderMap::new();
                    trailers.insert("grpc-status", http::HeaderValue::from_static("14"));
                    send.send_trailers(trailers).unwrap();
                } else {
                    let head = match failure {
                        Failure::Refused => head.header("grpc-retry-pushback-ms", "-1"),
                        Failure::Delayed => {
                            pushed_at = Some(Instant::now());
                            head.header("grpc-retry-pushback-ms", "25")
                        }
                        _ => head,
                    };
                    let head = head.header("grpc-status", "14").body(()).unwrap();
                    respond.send_response(head, true).unwrap();
                }
            }
        })
        .await
        .expect("upload hung");
        assert_eq!(attempts, expected_attempts, "{failure:?}");
        if success {
            assert_eq!(name_of(result.unwrap().get_ref()), "ok");
        } else {
            assert_eq!(result.unwrap_err().code(), Code::Unavailable);
        }
        let stats = channel.retry_stats();
        assert_eq!(stats.policy_retries, (attempts - 1) as u64);
        assert_eq!(stats.transparent_retries, 0);
        assert_eq!(
            stats.pushback_delays,
            u64::from(failure == Failure::Delayed)
        );
        assert_eq!(
            stats.pushback_refusals,
            u64::from(failure == Failure::Refused)
        );
        assert_eq!(stats.exhausted, u64::from(failure == Failure::Exhaust));
        assert_eq!(stats.throttled, u64::from(failure == Failure::Throttled));
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

fn reject_upload(mut respond: h2::server::SendResponse<bytes::Bytes>, pushback: &'static str) {
    let head = http::Response::builder()
        .header("content-type", "application/grpc")
        .header("grpc-status", "14")
        .header("grpc-retry-pushback-ms", pushback)
        .body(())
        .unwrap();
    respond.send_response(head, true).unwrap();
}

// Release the live producer only after its first entire gRPC envelope reached the peer.
async fn read_first_upload(request: &mut http::Request<h2::RecvStream>) -> Vec<u8> {
    read_open_upload(request, b"\0\0\0\0\x03\x0a\x01a").await
}

async fn read_open_upload(request: &mut http::Request<h2::RecvStream>, expected: &[u8]) -> Vec<u8> {
    let mut first = Vec::new();
    while first.len() < expected.len() {
        let body = request.body_mut();
        let chunk = body.data().await.unwrap().unwrap();
        first.extend_from_slice(&chunk);
        body.flow_control().release_capacity(chunk.len()).unwrap();
    }
    assert_eq!(first, expected);
    assert!(!request.body().is_end_stream());
    first
}

fn bidi_headers(
    mut respond: h2::server::SendResponse<bytes::Bytes>,
) -> h2::SendStream<bytes::Bytes> {
    let head = http::Response::builder()
        .header("content-type", "application/grpc")
        .header("x-stage", "open")
        .body(())
        .unwrap();
    respond.send_response(head, false).unwrap()
}

fn bidi_reply(send: &mut h2::SendStream<bytes::Bytes>, text: &str) {
    let payload = common::reply(text).encode_to_vec().unwrap();
    send.send_data(pbrs_grpc::codec::encode(&payload, false).unwrap(), false)
        .unwrap();
}

fn bidi_policy() -> String {
    UPLOAD_POLICY.replace("ClientHello", "StreamHello")
}

fn finish_bidi(send: &mut h2::SendStream<bytes::Bytes>, status: &'static str) {
    let mut trailers = http::HeaderMap::new();
    trailers.insert("grpc-status", http::HeaderValue::from_static(status));
    trailers.insert("x-end", http::HeaderValue::from_static("done"));
    send.send_trailers(trailers).unwrap();
}

#[tokio::test]
async fn bidi_replays_preclosed_and_gated_input_before_returning_the_winning_stream() {
    for live in [false, true] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let channel = channel
            .stream_buffer(if live { 1 } else { 3 })
            .max_concurrent_rpcs(1)
            .max_encoding_message_size(9)
            .byte_budget(if live { 16 } else { 24 })
            .service_config(&bidi_policy())
            .unwrap();
        let encodings = Arc::new(AtomicUsize::new(0));
        let msg = |letter| SharedRequest {
            bytes: bytes::Bytes::copy_from_slice(&[0x0a, 1, letter]),
            encodings: encodings.clone(),
        };
        tokio::time::timeout(CALL_BUDGET, async {
            let (sender, call) =
                channel.bidi::<SharedRequest, HelloReply>(STREAM_HELLO, Request::new(()));
            sender.send(msg(b'a')).await.unwrap();
            let held = if live {
                Some(sender)
            } else {
                sender.send(msg(b'b')).await.unwrap();
                sender.send(msg(b'c')).await.unwrap();
                sender.close();
                None
            };
            let mut call = tokio::spawn(call);
            let (mut request, respond) = requests.recv().await.unwrap();
            assert_previous_attempts(request.headers(), None);
            let mut first = Vec::new();
            if let Some(sender) = held {
                first = read_first_upload(&mut request).await;
                sender.send(msg(b'b')).await.unwrap();
                sender.send(msg(b'c')).await.unwrap();
                sender.close();
            }
            first.extend(upload_body(request).await);
            assert_eq!(
                first,
                b"\0\0\0\0\x03\x0a\x01a\0\0\0\0\x03\x0a\x01b\0\0\0\0\x03\x0a\x01c"
            );
            reject_upload(respond, "0");
            let (request, respond) = tokio::select! {
                result = &mut call => panic!("no bidi retry, live={live}: {result:?}"),
                request = requests.recv() => request.unwrap(),
            };
            assert_previous_attempts(request.headers(), Some(1));
            assert_eq!(upload_body(request).await, first);
            let mut send = bidi_headers(respond);
            let response = call.await.unwrap().unwrap();
            assert_eq!(response.metadata().get("x-stage"), Some("open"));
            let mut stream = response.into_inner();
            for text in ["first", "second"] {
                bidi_reply(&mut send, text);
                assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), text);
            }
            finish_bidi(&mut send, "0");
            assert!(stream.message().await.unwrap().is_none());
            assert_eq!(stream.trailers().await.unwrap().get("x-end"), Some("done"));
        })
        .await
        .expect("bidi replay stalled");
        assert_eq!(encodings.load(Ordering::SeqCst), 3);
        assert_eq!(channel.retry_stats().policy_retries, 1);
        assert_eq!(channel.retry_stats().transparent_retries, 0);
        assert!(requests.try_recv().is_err());
        assert!(channel.is_byte_budget_quiescent());
    }
}

#[tokio::test]
async fn bidi_response_data_wakes_the_replacement_reader_before_trailers() {
    use futures_util::FutureExt;
    use std::task::{Context, Wake, Waker};

    #[derive(Default)]
    struct Reader(tokio::sync::Notify);

    impl Wake for Reader {
        fn wake(self: Arc<Self>) {
            self.0.notify_one();
        }
    }

    for retry in [false, true] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let channel = if retry {
            channel.service_config(&bidi_policy()).unwrap()
        } else {
            channel
        };
        tokio::time::timeout(CALL_BUDGET, async {
            let (sender, call) =
                channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
            sender.send(req("a")).await.unwrap();
            let call = tokio::spawn(call);
            let (mut request, respond) = requests.recv().await.unwrap();
            read_first_upload(&mut request).await;
            let mut send = bidi_headers(respond);
            let mut stream = call.await.unwrap().unwrap().into_inner();

            // A select branch loses while waiting for the first reply. Keep
            // the stream and resume reading it from a different task.
            let old = Arc::new(Reader::default());
            {
                let waker = Waker::from(old.clone());
                let mut read = std::pin::pin!(stream.message());
                assert!(
                    read.as_mut()
                        .poll(&mut Context::from_waker(&waker))
                        .is_pending()
                );
            }
            let current = Arc::new(Reader::default());
            {
                let waker = Waker::from(current.clone());
                let mut read = std::pin::pin!(stream.message());
                assert!(
                    read.as_mut()
                        .poll(&mut Context::from_waker(&waker))
                        .is_pending()
                );
                assert!(current.0.notified().now_or_never().is_none());

                // Keep both halves open. DATA alone must wake the new reader
                // without the surrounding test future polling it again.
                bidi_reply(&mut send, "first");
                current.0.notified().await;
                assert!(old.0.notified().now_or_never().is_none());
                assert_eq!(name_of(&read.await.unwrap().unwrap()), "first");
            }

            sender.close();
            assert!(upload_body(request).await.is_empty());
            finish_bidi(&mut send, "0");
            assert!(stream.message().await.unwrap().is_none());
            assert_eq!(stream.trailers().await.unwrap().get("x-end"), Some("done"));
        })
        .await
        .expect("pending bidi reader stalled");
        assert!(requests.try_recv().is_err());
    }
}

#[tokio::test]
async fn bidi_publishes_headers_and_replies_before_a_terminal_error() {
    for early_reply in [false, true] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let channel = channel.service_config(&bidi_policy()).unwrap();
        tokio::time::timeout(CALL_BUDGET, async {
            let (sender, call) =
                channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
            sender.send(req("a")).await.unwrap();
            sender.close();
            let call = tokio::spawn(call);
            let (request, respond) = requests.recv().await.unwrap();
            assert_eq!(upload_body(request).await.len(), 8);
            let mut send = bidi_headers(respond);
            // Wait for application visibility before sending the terminal failure.
            let response = call.await.unwrap().unwrap();
            assert_eq!(response.metadata().get("x-stage"), Some("open"));
            let mut stream = response.into_inner();
            if early_reply {
                bidi_reply(&mut send, "early");
                assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), "early");
            }
            finish_bidi(&mut send, "14");
            let status = stream.message().await.unwrap_err();
            assert_eq!(status.code(), Code::Unavailable);
            assert_eq!(status.metadata().get("x-end"), Some("done"));
        })
        .await
        .expect("bidi withheld a committed response");
        assert!(requests.try_recv().is_err());
        assert_eq!(channel.retry_stats().policy_retries, 0);
    }
}

#[tokio::test(start_paused = true)]
async fn bidi_retries_without_waiting_for_another_write_or_eof() {
    retry_open_bidi(false).await;
}

#[tokio::test(start_paused = true)]
async fn bidi_appends_a_write_accepted_during_backoff_after_the_replayed_prefix() {
    retry_open_bidi(true).await;
}

async fn retry_open_bidi(late_write: bool) {
    let (channel, mut requests, _guard) = upload_peer().await;
    let (channel, ended) = observe_attempts(
        channel
            .stream_buffer(1)
            .byte_budget(16)
            .max_encoding_message_size(9)
            .service_config(&bidi_policy())
            .unwrap(),
    );
    tokio::time::timeout(CALL_BUDGET, async {
        let (sender, call) =
            channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
        let mut call = tokio::spawn(call);
        sender.send(req("a")).await.unwrap();
        let (mut first, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(first.headers(), None);
        let mut prefix = read_first_upload(&mut first).await;
        sender.send(req("b")).await.unwrap();
        prefix.extend(read_open_upload(&mut first, b"\0\0\0\0\x03\x0a\x01b").await);

        let rejected = tokio::time::Instant::now();
        reject_upload(respond, "1000");
        first_attempt_end(&ended).await;
        assert!(channel.is_byte_budget_quiescent());
        let held = if late_write {
            sender.send(req("c")).await.expect("write during pushback");
            sender.close();
            None
        } else {
            Some(sender)
        };
        // Paused time separates the producer handoff from replacement HEADERS.
        assert!(rejected.elapsed() < Duration::from_secs(1));
        let (mut retry, respond) = tokio::select! {
            result = &mut call => panic!("no open bidi retry: {result:?}"),
            next = requests.recv() => next.unwrap(),
        };
        assert!(rejected.elapsed() >= Duration::from_secs(1));
        assert_previous_attempts(retry.headers(), Some(1));
        if let Some(sender) = &held {
            assert!(!sender.is_closed());
            read_open_upload(&mut retry, &prefix).await;
        } else {
            prefix.extend_from_slice(b"\0\0\0\0\x03\x0a\x01c");
            assert_eq!(upload_body(retry).await, prefix);
        }
        respond_upload_ok(respond);
        let mut stream = call.await.unwrap().unwrap().into_inner();
        assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), "ok");
        assert!(stream.message().await.unwrap().is_none());
        drop(held);
    })
    .await
    .expect("retry waited for the producer");
    let stats = channel.retry_stats();
    assert_eq!(stats.policy_retries, 1);
    assert_eq!(stats.pushback_delays, 1);
    assert_eq!(stats.transparent_retries, 0);
    assert!(requests.try_recv().is_err());
    assert!(channel.is_byte_budget_quiescent());
}

#[tokio::test(start_paused = true)]
async fn bidi_preserves_a_blocked_writer_across_retry_and_releases_it_on_abort() {
    for abort in [Some(Code::Cancelled), Some(Code::DeadlineExceeded), None] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let (channel, ended) = observe_attempts(
            channel
                .stream_buffer(1)
                .max_send_buffer_size(1024)
                .byte_budget(256 * 1024)
                .service_config(&bidi_policy())
                .unwrap(),
        );
        tokio::time::timeout(CALL_BUDGET, async {
            let mut request = Request::new(());
            if abort == Some(Code::DeadlineExceeded) {
                request.set_timeout(Duration::from_secs(2));
            }
            let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, request);
            let handle = call.handle();
            let big = req(&"a".repeat(128 * 1024));
            let expected = pbrs_grpc::codec::encode(&big.encode_to_vec().unwrap(), false).unwrap();
            sender.send(big).await.unwrap();
            let call = tokio::spawn(call);
            let (mut first, respond) = requests.recv().await.unwrap();
            assert_previous_attempts(first.headers(), None);
            // Withhold credit mid-envelope. The one slot holds b and c must wait.
            let part = first.body_mut().data().await.unwrap().unwrap();
            assert!(!part.is_empty() && part.len() < expected.len() && expected.starts_with(&part));
            sender.send(req("b")).await.unwrap();
            let third = async move {
                let result = sender.send(req("c")).await;
                sender.close();
                result
            };
            tokio::pin!(third);
            let poll =
                std::future::poll_fn(|cx| std::task::Poll::Ready(third.as_mut().poll(cx))).await;
            assert!(poll.is_pending(), "the producer must feel backpressure");
            assert!(channel.byte_budget_allocated() > 0);
            if let Some(code) = abort {
                if code == Code::Cancelled {
                    handle.cancel();
                }
                assert_eq!(call.await.unwrap().unwrap_err().code(), code);
                assert_eq!(third.await.unwrap_err().code(), Code::Cancelled);
                return;
            }
            reject_upload(respond, "1000");
            first_attempt_end(&ended).await;
            assert!(channel.is_byte_budget_quiescent());
            drop(first);
            let (retry, respond) = requests.recv().await.unwrap();
            assert_previous_attempts(retry.headers(), Some(1));
            let (body, sent) = tokio::join!(upload_body(retry), third);
            sent.expect("blocked write lost its receiver");
            assert!(body.starts_with(&expected));
            assert_eq!(
                &body[expected.len()..],
                b"\0\0\0\0\x03\x0a\x01b\0\0\0\0\x03\x0a\x01c"
            );
            respond_upload_ok(respond);
            let mut stream = call.await.unwrap().unwrap().into_inner();
            assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), "ok");
            assert!(stream.message().await.unwrap().is_none());
        })
        .await
        .unwrap_or_else(|_| panic!("blocked bidi writer stalled: {abort:?}"));
        assert_eq!(
            channel.retry_stats().policy_retries,
            u64::from(abort.is_none())
        );
        assert!(requests.try_recv().is_err());
        assert!(channel.is_byte_budget_quiescent());
    }
}

#[tokio::test(start_paused = true)]
async fn bidi_retries_a_partial_burst_then_replays_the_extended_prefix() {
    let (channel, mut requests, _guard) = upload_peer().await;
    let policy = bidi_policy().replace(r#""maxAttempts":2"#, r#""maxAttempts":3"#);
    let (channel, ended) = observe_attempts(
        channel
            .stream_buffer(2)
            .max_send_buffer_size(1024)
            .byte_budget(256 * 1024)
            .service_config(&policy)
            .unwrap(),
    );
    tokio::time::timeout(CALL_BUDGET, async {
        let (sender, call) =
            channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
        let big = req(&"a".repeat(128 * 1024));
        let mut expected = pbrs_grpc::codec::encode(&big.encode_to_vec().unwrap(), false)
            .unwrap()
            .to_vec();
        // Both messages leave the queue together. The second is still in
        // the writer's burst when the first blocks on HTTP/2 credit.
        sender.send(big).await.unwrap();
        sender.send(req("b")).await.unwrap();
        let call = tokio::spawn(call);
        let (mut first, respond) = requests.recv().await.unwrap();
        let part = first.body_mut().data().await.unwrap().unwrap();
        assert!(!part.is_empty() && part.len() < expected.len() && expected.starts_with(&part));
        reject_upload(respond, "1000");
        first_attempt_end(&ended).await;
        drop(first);
        sender.send(req("c")).await.unwrap();
        let (mut second, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(second.headers(), Some(1));
        expected.extend_from_slice(b"\0\0\0\0\x03\x0a\x01b\0\0\0\0\x03\x0a\x01c");
        read_open_upload(&mut second, &expected).await;
        reject_upload(respond, "1000");
        first_attempt_end(&ended).await;
        assert!(channel.is_byte_budget_quiescent());
        sender.send(req("d")).await.unwrap();
        sender.close();
        let (third, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(third.headers(), Some(2));
        expected.extend_from_slice(b"\0\0\0\0\x03\x0a\x01d");
        let body = upload_body(third).await;
        assert_eq!(body.len(), expected.len());
        assert_eq!(body, expected);
        respond_upload_ok(respond);
        let mut stream = call.await.unwrap().unwrap().into_inner();
        assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), "ok");
        assert!(stream.message().await.unwrap().is_none());
    })
    .await
    .expect("lost a queued message between attempts");
    assert_eq!(channel.retry_stats().policy_retries, 2);
    assert!(channel.is_byte_budget_quiescent());
}

#[tokio::test(start_paused = true)]
async fn bidi_sender_failure_during_backoff_prevents_another_attempt() {
    let (channel, mut requests, _guard) = upload_peer().await;
    let (channel, ended) = observe_attempts(channel.service_config(&bidi_policy()).unwrap());
    tokio::time::timeout(CALL_BUDGET, async {
        let (sender, call) =
            channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
        let call = tokio::spawn(call);
        sender.send(req("a")).await.unwrap();
        let (mut first, respond) = requests.recv().await.unwrap();
        read_first_upload(&mut first).await;
        reject_upload(respond, "1000");
        first_attempt_end(&ended).await;
        sender.fail(Status::unavailable("producer stopped")).await;
        let status = tokio::select! {
            result = call => result.unwrap().unwrap_err(),
            _ = requests.recv() => panic!("replayed a failed producer"),
        };
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(status.message(), "producer stopped");
    })
    .await
    .expect("queued failure did not reach caller");
    assert_eq!(channel.retry_stats().policy_retries, 0);
    assert!(channel.is_byte_budget_quiescent());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bidi_retries_when_the_peer_replies_during_half_close_logging() {
    use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, LogRecord, Sink};

    #[derive(Debug, Default)]
    struct HoldFirstClose {
        closes: AtomicUsize,
        trailers: AtomicUsize,
        entered: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }
    impl Sink for HoldFirstClose {
        fn emit(&self, record: &LogRecord) {
            match record.entry.event {
                EventType::ClientHalfClose if self.closes.fetch_add(1, Ordering::SeqCst) == 0 => {
                    // Force the first rejection to arrive before the writer
                    // returns from its half-close callback.
                    self.entered.notify_one();
                    tokio::task::block_in_place(|| {
                        tokio::runtime::Handle::current()
                            .block_on(tokio::time::timeout(
                                Duration::from_secs(5),
                                self.release.notified(),
                            ))
                            .expect("rejection while the half-close callback is live");
                    });
                }
                EventType::ServerTrailer => {
                    self.trailers.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        }
    }

    let sink = Arc::new(HoldFirstClose::default());
    // A discarded trailer has no sink callback. Use the connection instead
    // to prove the first rejection arrived while the writer was still parked.
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (ack, acknowledged) = tokio::sync::oneshot::channel();
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel::<UploadAttempt>();
    let held = sink.clone();
    let _guard = common::ServerGuard(tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.unwrap();
        let mut ping = conn.ping_pong().unwrap();
        let (request, respond) = conn.accept().await.unwrap().unwrap();
        let first = tokio::select! {
            body = upload_body(request) => body,
            other = conn.accept() => panic!("early retry: {other:?}"),
        };
        held.entered.notified().await;
        reject_upload(respond, "0");
        // Flush the small response into the empty duplex buffer before PING.
        std::future::poll_fn(|cx| {
            assert!(conn.poll_accept(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        tokio::select! {
            result = ping.ping(h2::Ping::opaque()) => result.unwrap(),
            other = conn.accept() => panic!("retry before rejection acknowledgement: {other:?}"),
        };
        ack.send(first).unwrap();
        while let Some(Ok(attempt)) = conn.accept().await {
            tx.send(attempt).unwrap();
        }
    }));
    let channel = Channel::from_io(client_io, "localhost").await.unwrap();
    let channel = channel
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ))
        .service_config(&bidi_policy())
        .unwrap()
        .send_compressed();
    tokio::time::timeout(CALL_BUDGET, async {
        let (sender, call) =
            channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
        sender.send(req("hello")).await.unwrap();
        sender.close();
        let mut call = call;
        let first = tokio::select! {
            payload = acknowledged => payload.unwrap(),
            result = &mut call => panic!("finished while writer blocked: {result:?}"),
        };
        assert_eq!(first[0], 1, "expected a compressed envelope");
        // Drive the call through the ready head and into the writer join.
        std::future::poll_fn(|cx| {
            assert!(std::pin::Pin::new(&mut call).poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        assert_eq!(sink.trailers.load(Ordering::SeqCst), 0);
        sink.release.notify_one();
        let pending = tokio::spawn(call);
        let (request, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(request.headers(), Some(1));
        assert_eq!(upload_body(request).await, first);
        respond_upload_ok(respond);
        let mut stream = pending.await.unwrap().unwrap().into_inner();
        assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), "ok");
        assert!(stream.message().await.unwrap().is_none());
    })
    .await
    .expect("lost a completed upload during logging");
    assert_eq!(sink.closes.load(Ordering::SeqCst), 1);
    assert_eq!(sink.trailers.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn bidi_cancel_after_headers_resets_a_flow_control_blocked_upload() {
    let (channel, mut requests, _guard) = upload_peer().await;
    let channel = channel
        .max_send_buffer_size(1024)
        .byte_budget(256 * 1024)
        .service_config(&bidi_policy())
        .unwrap();
    tokio::time::timeout(CALL_BUDGET, async {
        let (sender, call) =
            channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, Request::new(()));
        sender.send(req(&"a".repeat(128 * 1024))).await.unwrap();
        sender.close();
        let handle = call.handle();
        let call = tokio::spawn(call);
        // Withhold receive credit so the upload cannot finish within the initial window.
        let (unread, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(unread.headers(), None);
        let mut send = bidi_headers(respond);
        let response = call.await.unwrap().unwrap();
        assert_eq!(response.metadata().get("x-stage"), Some("open"));
        assert!(channel.byte_budget_allocated() > 0);

        handle.cancel();
        tokio::time::timeout(Duration::from_secs(2), async {
            let reset = std::future::poll_fn(|cx| send.poll_reset(cx))
                .await
                .unwrap();
            assert_eq!(reset, h2::Reason::CANCEL);
            while !channel.is_byte_budget_quiescent() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cancel must reset the upload and release its budget without polling the response");
        assert!(requests.try_recv().is_err());
        assert_eq!(channel.retry_stats().policy_retries, 0);
        drop((response, unread));
    })
    .await
    .expect("bidi headers stalled behind the blocked request");
}

#[tokio::test]
async fn bidi_rejects_incomplete_overflowed_or_disallowed_replays() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Failed,
        Overflow,
        NoPolicy,
        Reset,
        Refused,
        Throttled,
        Cancel,
        Deadline,
    }
    for case in [
        Case::Failed,
        Case::Overflow,
        Case::NoPolicy,
        Case::Reset,
        Case::Refused,
        Case::Throttled,
        Case::Cancel,
        Case::Deadline,
    ] {
        let policy = match case {
            Case::NoPolicy => "{}".to_owned(),
            Case::Reset => bidi_policy().replace("UNAVAILABLE", "INTERNAL"),
            Case::Throttled => bidi_policy().replacen(
                '{',
                r#"{"retryThrottling":{"maxTokens":2,"tokenRatio":1},"#,
                1,
            ),
            _ => bidi_policy(),
        };
        let (channel, mut requests, _guard) = upload_peer().await;
        let (channel, ended) = observe_attempts(
            channel
                .max_encoding_message_size(if case == Case::Overflow { 5 } else { 6 })
                .byte_budget(16)
                .service_config(&policy)
                .unwrap(),
        );
        let status = tokio::time::timeout(CALL_BUDGET, async {
            let mut request = Request::new(());
            if case == Case::Deadline {
                request.set_timeout(Duration::from_secs(2));
            }
            let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(STREAM_HELLO, request);
            let handle = call.handle();
            let call = tokio::spawn(call);
            sender.send(req("a")).await.unwrap();
            let (mut request, mut respond) = requests.recv().await.unwrap();
            assert_previous_attempts(request.headers(), None);
            read_first_upload(&mut request).await;
            match case {
                Case::Failed => sender.fail(Status::unavailable("input failed")).await,
                _ => {
                    sender.send(req("b")).await.unwrap();
                    sender.close();
                    assert_eq!(upload_body(request).await.len(), 8);
                    match case {
                        Case::Cancel | Case::Deadline => {
                            reject_upload(respond, "60000");
                            first_attempt_end(&ended).await;
                            assert!(channel.is_byte_budget_quiescent());
                            if case == Case::Cancel {
                                handle.cancel();
                            }
                        }
                        Case::Reset => respond.send_reset(h2::Reason::INTERNAL_ERROR),
                        Case::Refused => reject_upload(respond, "-1"),
                        _ => reject_upload(respond, "0"),
                    }
                }
            }
            tokio::select! {
                result = call => result.unwrap().unwrap_err(),
                _ = requests.recv() => panic!("unexpected bidi replay: {case:?}"),
            }
        })
        .await
        .unwrap_or_else(|_| panic!("bidi did not terminate: {case:?}"));
        let expected = match case {
            Case::Cancel => Code::Cancelled,
            Case::Reset => Code::Internal,
            Case::Deadline => Code::DeadlineExceeded,
            _ => Code::Unavailable,
        };
        assert_eq!(status.code(), expected, "{case:?}");
        if case == Case::Failed {
            assert_eq!(status.message(), "input failed");
        }
        let stats = channel.retry_stats();
        assert_eq!(stats.policy_retries, 0);
        assert_eq!(stats.pushback_delays, 0);
        assert_eq!(stats.pushback_refusals, u64::from(case == Case::Refused));
        assert_eq!(stats.throttled, u64::from(case == Case::Throttled));
        assert!(channel.is_byte_budget_quiescent());
    }
}

#[tokio::test(start_paused = true)]
async fn live_upload_resumes_in_order_after_a_rejection_before_eof() {
    for fail in [false, true] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let (channel, ended) = observe_attempts(
            channel
                .stream_buffer(1)
                .byte_budget(16)
                .max_encoding_message_size(9)
                .service_config(UPLOAD_POLICY)
                .unwrap(),
        );
        tokio::time::timeout(CALL_BUDGET, async {
            let (sender, call) = channel
                .client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
            let mut call = tokio::spawn(call);
            sender.send(req("a")).await.unwrap();
            let (mut first, respond) = requests.recv().await.unwrap();
            assert_previous_attempts(first.headers(), None);
            let mut expected = read_first_upload(&mut first).await;
            sender.send(req("b")).await.unwrap();
            expected.extend(read_open_upload(&mut first, b"\0\0\0\0\x03\x0a\x01b").await);
            let rejected = tokio::time::Instant::now();
            reject_upload(respond, "1000");
            first_attempt_end(&ended).await;
            assert!(channel.is_byte_budget_quiescent());

            if fail {
                sender.fail(Status::unavailable("producer stopped")).await;
                let status = tokio::select! {
                    result = call => result.unwrap().unwrap_err(),
                    _ = requests.recv() => panic!("retried a failed producer"),
                };
                assert_eq!(status.code(), Code::Unavailable);
                assert_eq!(status.message(), "producer stopped");
                return;
            }
            sender.send(req("c")).await.expect("write during pushback");
            sender.close();
            assert!(rejected.elapsed() < Duration::from_secs(1));
            let (retry, respond) = tokio::select! {
                result = &mut call => panic!("no open upload retry: {result:?}"),
                next = requests.recv() => next.unwrap(),
            };
            assert!(rejected.elapsed() >= Duration::from_secs(1));
            assert_previous_attempts(retry.headers(), Some(1));
            expected.extend_from_slice(b"\0\0\0\0\x03\x0a\x01c");
            assert_eq!(upload_body(retry).await, expected);
            respond_upload_ok(respond);
            assert_eq!(name_of(call.await.unwrap().unwrap().get_ref()), "ok");
        })
        .await
        .expect("upload stalled during producer handoff");
        assert_eq!(channel.retry_stats().policy_retries, u64::from(!fail));
        assert!(requests.try_recv().is_err());
        assert!(channel.is_byte_budget_quiescent());
    }
}

#[tokio::test(start_paused = true)]
async fn live_upload_early_reply_finishes_a_flow_control_blocked_retry() {
    let (channel, mut requests, _guard) = upload_peer().await;
    let channel = channel
        .stream_buffer(1)
        .max_concurrent_rpcs(1)
        .max_send_buffer_size(1024)
        .byte_budget(256 * 1024)
        .service_config(UPLOAD_POLICY)
        .unwrap();
    tokio::time::timeout(CALL_BUDGET, async {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
        let mut call = tokio::spawn(call);
        sender.send(req("a")).await.unwrap();
        let (mut first, respond) = requests.recv().await.unwrap();
        read_first_upload(&mut first).await;
        reject_upload(respond, "0");

        // Leave the sender idle. Starting the retry must not require another write.
        let (mut retry, respond) = tokio::select! {
            result = &mut call => panic!("no idle upload retry: {result:?}"),
            next = requests.recv() => next.unwrap(),
        };
        assert_previous_attempts(retry.headers(), Some(1));
        read_first_upload(&mut retry).await;
        sender.send(req(&"b".repeat(128 * 1024))).await.unwrap();
        let part = retry.body_mut().data().await.unwrap().unwrap();
        assert!(!part.is_empty() && part.len() < 128 * 1024);
        sender.send(req("c")).await.unwrap();
        let fourth = sender.send(req("d"));
        tokio::pin!(fourth);
        let poll =
            std::future::poll_fn(|cx| std::task::Poll::Ready(fourth.as_mut().poll(cx))).await;
        assert!(poll.is_pending());
        assert!(channel.byte_budget_allocated() > 0);

        let mut send = bidi_headers(respond);
        bidi_reply(&mut send, "early");
        finish_bidi(&mut send, "0");
        let response = call.await.unwrap().unwrap();
        assert_eq!(name_of(response.get_ref()), "early");
        assert_eq!(response.metadata().get("x-stage"), Some("open"));
        assert_eq!(response.trailers().get("x-end"), Some("done"));
        assert_eq!(fourth.await.unwrap_err().code(), Code::Cancelled);
        assert!(channel.is_byte_budget_quiescent());
        drop(retry);

        let (sender, next) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
        sender.close();
        let next = tokio::spawn(next);
        let (request, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(request.headers(), None);
        assert!(upload_body(request).await.is_empty());
        respond_upload_ok(respond);
        next.await.unwrap().unwrap();
    })
    .await
    .expect("reply or next RPC waited for the stalled sender");
    assert_eq!(channel.retry_stats().policy_retries, 1);
    assert!(channel.is_byte_budget_quiescent());
}

#[tokio::test]
async fn live_upload_respects_commitment_and_replay_limits() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Recover,
        Refused,
        Overflow,
        OpenOverflow,
        Committed,
    }
    for case in [
        Case::Recover,
        Case::Refused,
        Case::Overflow,
        Case::OpenOverflow,
        Case::Committed,
    ] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let channel = channel
            .stream_buffer(1)
            .max_concurrent_rpcs(1)
            // The whole upload is 24 bytes. A retry must release its send
            // permits as it goes, just like the original live producer.
            .byte_budget(16)
            // Overflow on the last message, before or after producer EOF.
            .max_encoding_message_size(match case {
                Case::OpenOverflow => 5,
                Case::Overflow => 8,
                _ => 9,
            })
            .service_config(UPLOAD_POLICY)
            .unwrap();
        let encodings = Arc::new(AtomicUsize::new(0));
        let msg = |letter| SharedRequest {
            bytes: bytes::Bytes::copy_from_slice(&[0x0a, 1, letter]),
            encodings: encodings.clone(),
        };
        tokio::time::timeout(CALL_BUDGET, async {
            let (sender, call) = channel
                .client_streaming::<SharedRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
            sender.send(msg(b'a')).await.unwrap();
            let mut call = tokio::spawn(call);
            let (mut request, mut respond) = requests.recv().await.unwrap();
            assert_previous_attempts(request.headers(), None);
            let mut first = read_first_upload(&mut request).await;
            let open = if matches!(case, Case::Refused | Case::OpenOverflow) {
                if case == Case::OpenOverflow {
                    sender.send(msg(b'b')).await.unwrap();
                    read_open_upload(&mut request, b"\0\0\0\0\x03\x0a\x01b").await;
                }
                Some((sender, request))
            } else {
                sender.send(msg(b'b')).await.unwrap();
                sender.send(msg(b'c')).await.unwrap();
                sender.close();
                let tail = upload_body(request).await;
                assert_eq!(tail, b"\0\0\0\0\x03\x0a\x01b\0\0\0\0\x03\x0a\x01c");
                first.extend_from_slice(&tail);
                None
            };
            if case == Case::Committed {
                let head = http::Response::builder()
                    .header("content-type", "application/grpc")
                    .body(())
                    .unwrap();
                let mut send = respond.send_response(head, false).unwrap();
                let mut trailers = http::HeaderMap::new();
                trailers.insert("grpc-status", http::HeaderValue::from_static("14"));
                send.send_trailers(trailers).unwrap();
            } else {
                reject_upload(respond, if case == Case::Refused { "-1" } else { "0" });
            }
            if case == Case::Recover {
                let (request, respond) = tokio::select! {
                    result = &mut call => panic!("no live upload retry: {result:?}"),
                    attempt = requests.recv() => attempt.unwrap(),
                };
                assert_previous_attempts(request.headers(), Some(1));
                assert_eq!(upload_body(request).await, first);
                respond_upload_ok(respond);
            }
            let result = tokio::select! {
                result = call => result.unwrap(),
                _ = requests.recv() => panic!("unexpected upload attempt: {case:?}"),
            };
            drop(open);
            if case == Case::Recover {
                assert_eq!(name_of(result.unwrap().get_ref()), "ok");
            } else {
                assert_eq!(result.unwrap_err().code(), Code::Unavailable, "{case:?}");
            }
        })
        .await
        .unwrap_or_else(|_| panic!("live upload stalled: {case:?}"));
        let sent = match case {
            Case::Refused => 1,
            Case::OpenOverflow => 2,
            _ => 3,
        };
        assert_eq!(
            channel.retry_stats().pushback_refusals,
            u64::from(case == Case::Refused)
        );
        assert_eq!(encodings.load(Ordering::SeqCst), sent);
        assert_eq!(
            channel.retry_stats().policy_retries,
            u64::from(case == Case::Recover)
        );
        assert!(channel.is_byte_budget_quiescent());
    }
}

#[tokio::test]
async fn preclosed_upload_replay_uses_payload_sum_and_releases_send_permits() {
    for cap in [5, 6] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let channel = channel
            .max_encoding_message_size(cap)
            .byte_budget(16)
            .max_concurrent_rpcs(1)
            .service_config(UPLOAD_POLICY)
            .unwrap();
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
        sender.send(req("a")).await.unwrap();
        sender.send(req("b")).await.unwrap();
        sender.close();
        let call = tokio::spawn(call);
        tokio::time::timeout(CALL_BUDGET, async {
            let (request, respond) = requests.recv().await.unwrap();
            let body = upload_body(request).await;
            assert_eq!(body.len(), 16);
            reject_upload(respond, "0");
            if cap == 6 {
                let (request, respond) = requests.recv().await.unwrap();
                assert_eq!(upload_body(request).await, body);
                respond_upload_ok(respond);
                call.await.unwrap().unwrap();
            } else {
                assert_eq!(call.await.unwrap().unwrap_err().code(), Code::Unavailable);
            }
        })
        .await
        .expect("payload budget changed the first send or blocked replay");
        assert!(requests.try_recv().is_err());
        assert_eq!(channel.retry_stats().policy_retries, u64::from(cap == 6));
        assert_eq!(channel.byte_budget_tracker().peak_allocated(), 16);
        assert!(channel.is_byte_budget_quiescent());
    }
}

#[tokio::test]
async fn preclosed_upload_replays_exact_compressed_and_empty_frames_without_reencoding() {
    upload_replays_exact_compressed_and_empty_frames_without_reencoding(false).await;
}

#[tokio::test]
async fn live_upload_replays_exact_compressed_and_empty_frames_without_reencoding() {
    upload_replays_exact_compressed_and_empty_frames_without_reencoding(true).await;
}

async fn upload_replays_exact_compressed_and_empty_frames_without_reencoding(live: bool) {
    use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
    let sink = Arc::new(VecSink::new());
    let (channel, mut requests, _guard) = upload_peer().await;
    let channel = channel
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ))
        .send_compressed()
        .service_config(UPLOAD_POLICY)
        .unwrap();
    let encodings = Arc::new(AtomicUsize::new(0));
    let msg = |bytes| SharedRequest {
        bytes,
        encodings: encodings.clone(),
    };
    let (sender, call) =
        channel.client_streaming::<SharedRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
    sender
        .send_framed(pbrs_grpc::Framed::new(msg(bytes::Bytes::new())))
        .await
        .unwrap();
    sender
        .send(msg(bytes::Bytes::from_static(b"payload")))
        .await
        .unwrap();
    let held = if live {
        Some(sender)
    } else {
        sender.close();
        None
    };
    let call = tokio::spawn(call);
    let wire = tokio::time::timeout(CALL_BUDGET, async {
        let (request, respond) = requests.recv().await.unwrap();
        if let Some(held) = held {
            held.close();
        }
        assert_eq!(request.headers()["grpc-encoding"], "gzip");
        let first = upload_body(request).await;
        assert_eq!(&first[..6], &[0, 0, 0, 0, 0, 1]);
        assert_eq!(&first[10..12], &[0x1f, 0x8b]);
        reject_upload(respond, "0");
        let (request, respond) = requests.recv().await.unwrap();
        assert_eq!(request.headers()["grpc-encoding"], "gzip");
        assert_eq!(upload_body(request).await, first);
        respond_upload_ok(respond);
        call.await.unwrap().unwrap();
        first
    })
    .await
    .expect("compressed retry did not complete");
    assert_eq!(encodings.load(Ordering::SeqCst), 2);
    let records = sink.records();
    binlog::assert_request(&sink, 2);
    let payloads: Vec<_> = records
        .iter()
        .filter_map(
            |record| match (&record.entry.event, &record.entry.payload) {
                (EventType::ClientMessage, Some(Payload::Message(message))) => {
                    Some(message.data.as_slice())
                }
                _ => None,
            },
        )
        .collect();
    assert_eq!(payloads, [&[][..], &wire[10..]]);
    assert_eq!(
        records
            .iter()
            .filter(|r| r.entry.event == EventType::ServerTrailer)
            .count(),
        1
    );
    assert!(channel.is_byte_budget_quiescent());
}

#[tokio::test]
async fn preclosed_upload_observes_cancellation_and_deadline_during_pushback() {
    upload_observes_cancellation_and_deadline_during_pushback(false).await;
}

#[tokio::test]
async fn live_upload_observes_cancellation_and_deadline_during_pushback() {
    upload_observes_cancellation_and_deadline_during_pushback(true).await;
}

async fn upload_observes_cancellation_and_deadline_during_pushback(live: bool) {
    for cancel in [true, false] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let (channel, sink) = binlog::with_log(channel);
        let (channel, ended) = observe_attempts(
            channel
                .max_concurrent_rpcs(1)
                .service_config(UPLOAD_POLICY)
                .unwrap(),
        );
        let mut request = Request::new(());
        request.set_timeout(Duration::from_secs(2));
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, request);
        sender.send(req("a")).await.unwrap();
        let held = if live {
            Some(sender)
        } else {
            sender.close();
            None
        };
        let handle = call.handle();
        let call = tokio::spawn(call);
        let status = tokio::time::timeout(CALL_BUDGET, async {
            let (mut request, respond) = requests.recv().await.unwrap();
            if held.is_some() {
                read_first_upload(&mut request).await;
            } else {
                assert_eq!(upload_body(request).await.len(), 8);
            }
            reject_upload(respond, "60000");
            first_attempt_end(&ended).await;
            assert!(channel.is_byte_budget_quiescent());
            if let Some(sender) = &held {
                assert!(!sender.is_closed());
            }
            if cancel {
                handle.cancel();
            }
            let status = call.await.unwrap().unwrap_err();
            if let Some(sender) = &held {
                assert!(sender.is_closed());
            }
            status
        })
        .await
        .expect("pushback outlived cancellation or deadline");
        assert!(
            !sink
                .records()
                .iter()
                .any(|r| r.entry.event == pbrs_grpc::binlog::EventType::ServerTrailer)
        );
        assert_eq!(
            status.code(),
            if cancel {
                Code::Cancelled
            } else {
                Code::DeadlineExceeded
            }
        );
        assert_eq!(channel.retry_stats().policy_retries, 0);
        assert!(requests.try_recv().is_err());
        // The logical slot must be reusable after either exit.
        let (sender, recovery) =
            channel.client_streaming::<HelloRequest, HelloReply>(CLIENT_HELLO, Request::new(()));
        sender.close();
        tokio::time::timeout(CALL_BUDGET, async {
            let recovery = tokio::spawn(recovery);
            let (request, respond) = requests.recv().await.unwrap();
            assert!(upload_body(request).await.is_empty());
            respond_upload_ok(respond);
            recovery.await.unwrap().unwrap();
        })
        .await
        .expect("upload retained the only RPC slot");
    }
}

#[tokio::test]
async fn preclosed_upload_requires_a_complete_buffer_before_peer_grants_credit() {
    for partial in [false, true] {
        let (channel, mut requests, _guard) = upload_peer().await;
        let channel = channel
            .max_send_buffer_size(1024)
            .service_config(UPLOAD_POLICY)
            .unwrap();
        let encodings = Arc::new(AtomicUsize::new(0));
        let data = bytes::Bytes::from(vec![0x61; 128 * 1024]);
        let mut request = Request::new(());
        // With a deadline the pump flushes a full batch before encoding the next.
        request.set_timeout(CALL_BUDGET);
        let (sender, call) =
            channel.client_streaming::<SharedRequest, HelloReply>(CLIENT_HELLO, request);
        sender
            .send(SharedRequest {
                bytes: data.clone(),
                encodings: encodings.clone(),
            })
            .await
            .unwrap();
        if partial {
            sender
                .send(SharedRequest {
                    bytes: bytes::Bytes::from_static(b"still queued"),
                    encodings: encodings.clone(),
                })
                .await
                .unwrap();
        }
        sender.close();
        let call = tokio::spawn(call);
        tokio::time::timeout(CALL_BUDGET, async {
            let (unread, respond) = requests.recv().await.unwrap();
            // Larger than the HTTP/2 stream window. Reject before the client
            // can half-close, while retaining the original receive stream.
            reject_upload(respond, "0");
            if partial {
                assert_eq!(call.await.unwrap().unwrap_err().code(), Code::Unavailable);
                assert!(requests.try_recv().is_err());
                return;
            }
            let (request, respond) = requests.recv().await.unwrap();
            assert_previous_attempts(request.headers(), Some(1));
            drop(unread);
            let body = upload_body(request).await;
            assert_eq!(&body[5..], data.as_ref());
            respond_upload_ok(respond);
            call.await.unwrap().unwrap();
        })
        .await
        .expect("early response stalled on request flow control");
        assert_eq!(encodings.load(Ordering::SeqCst), 1);
        assert!(channel.is_byte_budget_quiescent());
    }
}

// The raw peer accepts opaque CodecMessage payloads, drains every DATA byte,
// then withholds the first response. Its receive buffers are separate socket
// copies: dropping the Bytes owner proves client storage release, not merely
// release of a transport byte permit.
#[allow(
    clippy::too_many_arguments,
    reason = "explicit shape, compression, ownership and replay matrix"
)]
async fn replay_budget_case(
    server_stream: bool,
    payload: Vec<u8>,
    encoding_cap: Option<usize>,
    compressed: bool,
    policy: bool,
    binlog: bool,
    failure: ReplayPeerFailure,
    expected_attempts: usize,
    retain_identity: bool,
) {
    let payload_len = payload.len();
    let uploaded = Arc::new(tokio::sync::Notify::new());
    let respond_now = Arc::new(tokio::sync::Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let progress = Arc::new(AtomicUsize::new(0));
    let received = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let server_uploaded = uploaded.clone();
    let server_respond = respond_now.clone();
    let server_calls = calls.clone();
    let server_progress = progress.clone();
    let server_received = received.clone();
    let server = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                socket = listener.accept() => {
                    let (socket, _) = socket.expect("accept");
                    let uploaded = server_uploaded.clone();
                    let respond_now = server_respond.clone();
                    let calls = server_calls.clone();
                    let progress = server_progress.clone();
                    let received = server_received.clone();
                    connections.spawn(async move {
                        let mut conn = h2::server::handshake(socket)
                            .await.expect("handshake");
                        let mut requests = tokio::task::JoinSet::new();
                        loop {
                            tokio::select! {
                                request = conn.accept() => {
                                    let Some(request) = request else { break };
                                    let (request, mut respond) = request.expect("request headers");
                                    let uploaded = uploaded.clone();
                                    let respond_now = respond_now.clone();
                                    let calls = calls.clone();
                                    let progress = progress.clone();
                                    let received = received.clone();
                                    requests.spawn(async move {
                                        let index = calls.fetch_add(1, Ordering::SeqCst) + 1;
                                        let previous = (index > 1 && index <= expected_attempts &&
                                            matches!(failure, ReplayPeerFailure::Unavailable)).then_some(index - 1);
                                        assert_previous_attempts(request.headers(), previous);
                                        if index <= expected_attempts {
                                            assert_eq!(request.headers().get("grpc-encoding")
                                                .and_then(|value| value.to_str().ok()), compressed.then_some("gzip"));
                                        }
                                        let mut body = request.into_body();
                                        let mut data = Vec::new();
                                        while let Some(chunk) = body.data().await {
                                            let chunk = chunk.expect("DATA");
                                            data.extend_from_slice(&chunk);
                                            progress.fetch_add(chunk.len(), Ordering::SeqCst);
                                            body.flow_control().release_capacity(chunk.len())
                                                .expect("flow credit");
                                        }
                                        received.lock().await.push(data);
                                        if index == 1 {
                                            uploaded.notify_one();
                                            respond_now.notified().await;
                                        }
                                        let failures = if expected_attempts > 1 {
                                            expected_attempts - 1
                                        } else { 1 };
                                        if index <= failures && !matches!(failure, ReplayPeerFailure::None) {
                                            if matches!(failure, ReplayPeerFailure::Refused) {
                                                respond.send_reset(h2::Reason::REFUSED_STREAM);
                                            } else {
                                                respond.send_response(http::Response::builder()
                                                    .header("content-type", "application/grpc")
                                                    .header("grpc-status", "14").body(()).unwrap(), true)
                                                    .expect("rejection");
                                            }
                                        } else {
                                            let mut send = respond.send_response(http::Response::builder()
                                                .header("content-type", "application/grpc").body(()).unwrap(), false)
                                                .expect("response headers");
                                            let reply = common::reply("recovered").encode_to_vec().expect("encode");
                                            let mut framed = vec![0];
                                            framed.extend_from_slice(&(reply.len() as u32).to_be_bytes());
                                            framed.extend_from_slice(&reply);
                                            send.send_data(bytes::Bytes::from(framed), false).expect("reply");
                                            let mut trailers = http::HeaderMap::new();
                                            trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
                                            send.send_trailers(trailers).expect("trailers");
                                        }
                                    });
                                }
                                joined = requests.join_next(), if !requests.is_empty() => {
                                    joined.expect("request task").expect("request completed");
                                }
                            }
                        }
                    });
                }
                joined = connections.join_next(), if !connections.is_empty() => {
                    joined.expect("connection task").expect("connection completed");
                }
            }
        }
    });
    let _guard = common::ServerGuard(server);
    let mut config = pbrs_grpc::ChannelConfig::new()
        .connections(1)
        .max_concurrent_rpcs(1);
    if let Some(cap) = encoding_cap {
        config = config.max_encoding_message_size(cap);
    }
    let mut channel = Channel::connect_with(addr, config).await.expect("connect");
    if policy {
        channel = channel
            .service_config(
                r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
            "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
            "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
            )
            .expect("policy");
    }
    let sink = Arc::new(pbrs_grpc::binlog::VecSink::new());
    if binlog {
        channel = channel.binary_logger(pbrs_grpc::binlog::BinaryLogger::new(
            pbrs_grpc::binlog::BinaryLogFilter::parse("*{h:0;m:0}").expect("filter"),
            sink.clone(),
        ));
    }
    let released = Arc::new(tokio::sync::Notify::new());
    let drops = Arc::new(AtomicUsize::new(0));
    let encodings = Arc::new(AtomicUsize::new(0));
    let mut request = Request::new(SharedRequest {
        bytes: bytes::Bytes::from_owner(OwnedRequestBytes {
            bytes: payload,
            released: released.clone(),
            drops: drops.clone(),
        }),
        encodings: encodings.clone(),
    });
    request.set_compress(compressed);
    request.set_timeout(CALL_BUDGET);
    let task = if server_stream {
        let call = channel.server_streaming::<_, HelloReply>(SERVER_HELLO, request);
        tokio::spawn(async move {
            let mut stream = call.await?.into_inner();
            assert_eq!(
                name_of(&stream.message().await?.expect("reply")),
                "recovered"
            );
            assert!(stream.message().await?.is_none());
            Ok::<_, Status>(())
        })
    } else {
        let call = channel.unary::<_, HelloReply>(SAY_HELLO, request);
        tokio::spawn(async move {
            assert_eq!(name_of(call.await?.get_ref()), "recovered");
            Ok::<_, Status>(())
        })
    };
    let upload = tokio::time::timeout(CALL_BUDGET, uploaded.notified()).await;
    if upload.is_err() && task.is_finished() {
        panic!(
            "upload: calls={} bytes={} result={:?}",
            calls.load(Ordering::SeqCst),
            progress.load(Ordering::SeqCst),
            task.await
        );
    }
    assert!(upload.is_ok(), "upload completed");
    assert_eq!(encodings.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!task.is_finished(), "peer still withholds its response");
    if policy {
        let received = received.lock().await;
        let wire_payload = received[0].len() - 5;
        assert_eq!(
            wire_payload <= encoding_cap.unwrap_or(4 * 1024 * 1024),
            retain_identity,
            "actual encoded replay-budget boundary"
        );
    }
    if retain_identity && !compressed {
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "eligible replay storage retained"
        );
    } else {
        tokio::time::timeout(Duration::from_secs(1), released.notified())
            .await
            .expect("request storage released before response");
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
    respond_now.notify_one();
    let result = tokio::time::timeout(CALL_BUDGET, task)
        .await
        .expect("call completes")
        .expect("call task");
    if expected_attempts == 1 && !matches!(failure, ReplayPeerFailure::None) {
        assert!(
            result.is_err(),
            "over-budget call must surface its first failure"
        );
    } else {
        result.expect("valid first send or bounded retry succeeds");
    }
    assert_eq!(calls.load(Ordering::SeqCst), expected_attempts);
    assert_eq!(encodings.load(Ordering::SeqCst), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(
        channel.retry_stats().policy_retries,
        if policy {
            (expected_attempts - 1) as u64
        } else {
            0
        }
    );
    assert_eq!(
        channel.retry_stats().transparent_retries,
        if matches!(failure, ReplayPeerFailure::Refused) {
            (expected_attempts - 1) as u64
        } else {
            0
        }
    );
    assert_eq!(channel.retry_stats().exhausted, 0);
    assert_eq!(channel.byte_budget_allocated(), 0);
    let received = received.lock().await;
    assert_eq!(received.len(), expected_attempts);
    assert!(
        received.iter().all(|frame| frame == &received[0]),
        "exact frame replay"
    );
    assert_eq!(received[0][0], u8::from(compressed));
    let wire_len = u32::from_be_bytes(received[0][1..5].try_into().unwrap()) as usize;
    assert_eq!(wire_len + 5, received[0].len());
    if !compressed {
        assert_eq!(wire_len, payload_len);
    }
    drop(received);
    let follow_up: Response<HelloReply> = channel
        .unary(SAY_HELLO, Request::new(req("follow-up")))
        .await
        .expect("RPC admission recovered");
    assert_eq!(name_of(follow_up.get_ref()), "recovered");
    assert_eq!(channel.byte_budget_allocated(), 0);
    if binlog {
        assert!(!sink.is_empty());
    }
}

#[tokio::test]
async fn policy_replay_budget_releases_large_shared_owner_before_response() {
    for server_stream in [false, true] {
        for binlog in [false, true] {
            replay_budget_case(
                server_stream,
                vec![b'x'; 4 * 1024 * 1024 + 1],
                None,
                false,
                true,
                binlog,
                ReplayPeerFailure::Unavailable,
                1,
                false,
            )
            .await;
        }
    }
}

#[tokio::test]
async fn policy_replay_budget_preserves_boundaries_and_compression() {
    for server_stream in [false, true] {
        replay_budget_case(
            server_stream,
            vec![b'x'; 4 * 1024 * 1024],
            None,
            false,
            true,
            false,
            ReplayPeerFailure::Unavailable,
            3,
            true,
        )
        .await;
        replay_budget_case(
            server_stream,
            vec![b'x'; 4 * 1024 * 1024 + 1],
            Some(4 * 1024 * 1024 + 1),
            false,
            true,
            false,
            ReplayPeerFailure::Unavailable,
            3,
            true,
        )
        .await;
        replay_budget_case(
            server_stream,
            vec![b'x'; 4 * 1024 * 1024 + 1],
            None,
            true,
            true,
            false,
            ReplayPeerFailure::Unavailable,
            3,
            true,
        )
        .await;
        let mut seed = 0x1234_5678u32;
        let noise: Vec<u8> = (0..4 * 1024 * 1024)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        replay_budget_case(
            server_stream,
            noise,
            Some(4 * 1024 * 1024),
            true,
            true,
            false,
            ReplayPeerFailure::Unavailable,
            1,
            false,
        )
        .await;
    }
}

#[tokio::test]
async fn policy_replay_budget_commits_large_policy_refusal() {
    for server_stream in [false, true] {
        replay_budget_case(
            server_stream,
            vec![b'x'; 4 * 1024 * 1024 + 1],
            None,
            false,
            true,
            false,
            ReplayPeerFailure::Refused,
            1,
            false,
        )
        .await;
    }
}

#[tokio::test]
async fn policy_replay_budget_preserves_unconfigured_large_refusal() {
    for server_stream in [false, true] {
        replay_budget_case(
            server_stream,
            vec![b'x'; 4 * 1024 * 1024 + 1],
            None,
            false,
            false,
            false,
            ReplayPeerFailure::Refused,
            2,
            true,
        )
        .await;
    }
}

#[tokio::test]
async fn policy_replay_budget_preserves_large_first_success() {
    for server_stream in [false, true] {
        replay_budget_case(
            server_stream,
            vec![b'x'; 4 * 1024 * 1024 + 1],
            None,
            false,
            true,
            false,
            ReplayPeerFailure::None,
            1,
            false,
        )
        .await;
    }
}

impl CodecMessage for ObservableRequest {
    fn encoded_len(&self) -> usize {
        CodecMessage::encoded_len(&self.message)
    }

    fn encode_payload<W: pbrs::WireOut>(&self, out: &mut W) -> Result<(), Status> {
        self.encoded.fetch_add(1, Ordering::SeqCst);
        self.message.encode_payload(out)
    }

    fn decode_payload(_payload: bytes::Bytes) -> Result<Self, Status> {
        Err(Status::unimplemented("outbound-only test codec"))
    }

    fn empty() -> Self {
        Self {
            encoded: Arc::new(AtomicUsize::new(0)),
            message: HelloRequest::new(),
        }
    }
}

struct RecordingRetryPeer {
    requests: Arc<Mutex<Vec<(String, bool)>>>,
}

impl RecordingRetryPeer {
    async fn record(&self, request: &Request<HelloRequest>) -> usize {
        let mut requests = self.requests.lock().await;
        let compressed = request.compressed();
        assert_eq!(request.encoding(), compressed.then_some("gzip"));
        requests.push((name_of_request(request.get_ref()), compressed));
        requests.len()
    }
}

impl Greeter for RecordingRetryPeer {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        if self.record(&request).await < 3 {
            return Err(Status::unavailable("retry eligible rejection"));
        }
        Ok(Response::new(common::reply("recovered")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        if self.record(&request).await < 3 {
            return Err(Status::unavailable("retry eligible rejection"));
        }
        let (tx, stream) = Streaming::channel(1);
        tx.send(common::reply("recovered")).await.expect("message");
        drop(tx);
        Ok(Response::new(stream))
    }
}

#[tokio::test]
async fn policy_attempts_encode_single_request_once() {
    let mut encodings = Vec::new();
    for shape in ["unary", "server_stream"] {
        for compressed in [false, true] {
            let requests = Arc::new(Mutex::new(Vec::new()));
            let (addr, _guard) = serve(
                RecordingRetryPeer {
                    requests: requests.clone(),
                },
                ServerConfig::new().accept_compressed(true),
            )
            .await
            .expect("serve");
            let channel =
                Channel::connect_with(addr, pbrs_grpc::ChannelConfig::new().max_concurrent_rpcs(1))
                    .await
                    .expect("connect")
                    .byte_budget(1024)
                    .service_config(
                        r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
                "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
                    )
                    .expect("policy");
            let encoded = Arc::new(AtomicUsize::new(0));
            let mut request = Request::new(ObservableRequest {
                encoded: encoded.clone(),
                message: req("same encoded request"),
            });
            request.set_compress(compressed);
            request.set_timeout(Duration::from_secs(3));
            if shape == "unary" {
                let response: Response<HelloReply> =
                    channel.unary(SAY_HELLO, request).await.expect("unary");
                assert_eq!(name_of(response.get_ref()), "recovered");
            } else {
                let mut stream = channel
                    .server_streaming::<_, HelloReply>(SERVER_HELLO, request)
                    .await
                    .expect("stream")
                    .into_inner();
                assert_eq!(
                    name_of(&stream.message().await.expect("receive").expect("message")),
                    "recovered"
                );
                assert!(stream.message().await.expect("EOF").is_none());
                drop(stream);
            }
            encodings.push((shape, compressed, encoded.load(Ordering::SeqCst)));
            assert_eq!(
                *requests.lock().await,
                vec![("same encoded request".to_owned(), compressed); 3]
            );
            assert_eq!(channel.retry_stats().policy_retries, 2);
            assert_eq!(channel.byte_budget_allocated(), 0);
            let follow_up = tokio::time::timeout(Duration::from_secs(3), say_hello(&channel))
                .await
                .expect("admission reclaimed")
                .expect("follow-up");
            assert_eq!(name_of(follow_up.get_ref()), "recovered");
            assert_eq!(channel.byte_budget_allocated(), 0);
        }
    }
    assert!(
        encodings.iter().all(|(_, _, count)| *count == 1),
        "{encodings:?}"
    );
}

#[tokio::test]
async fn transparent_refusal_replays_single_request_without_encoding_again() {
    let mut encodings = Vec::new();
    for shape in ["unary", "server_stream"] {
        for compressed in [false, true] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let addr = listener.local_addr().expect("address");
            let service = Scripted::new(vec![Step::Ok("recovered")])
                .with_streams(vec![StreamStep::Messages(&["recovered"])]);
            let seen = service.clone();
            let server = tokio::spawn(async move {
                let (socket, _) = listener.accept().await.expect("connection");
                let mut conn = h2::server::Builder::new()
                    .initial_window_size(1024)
                    .handshake::<_, bytes::Bytes>(socket)
                    .await
                    .expect("handshake");
                let (_request, mut respond) =
                    conn.accept().await.expect("request").expect("headers");
                respond.send_reset(h2::Reason::REFUSED_STREAM);
                let _driver = common::ServerGuard(tokio::spawn(async move {
                    while let Some(Ok(_)) = conn.accept().await {}
                }));
                let _native = common::serve_on(listener, service, ServerConfig::new());
                std::future::pending::<()>().await;
            });
            let _guard = common::ServerGuard(server);
            let channel = Channel::connect_with(
                addr,
                pbrs_grpc::ChannelConfig::new()
                    .connections(1)
                    .max_concurrent_rpcs(1)
                    .max_send_buffer_size(1024),
            )
            .await
            .expect("connect")
            .byte_budget(64 * 1024);
            let (channel, sink) = binlog::with_log(channel);
            let encoded = Arc::new(AtomicUsize::new(0));
            let mut request = Request::new(ObservableRequest {
                encoded: encoded.clone(),
                message: req(&"x".repeat(32 * 1024)),
            });
            request.set_compress(compressed);
            request.set_timeout(Duration::from_secs(3));
            if shape == "unary" {
                let response: Response<HelloReply> =
                    channel.unary(SAY_HELLO, request).await.expect("unary");
                assert_eq!(name_of(response.get_ref()), "recovered");
                assert_eq!(seen.calls(), 1);
            } else {
                let mut stream = channel
                    .server_streaming::<_, HelloReply>(SERVER_HELLO, request)
                    .await
                    .expect("stream")
                    .into_inner();
                assert_eq!(
                    name_of(&stream.message().await.expect("receive").expect("message")),
                    "recovered"
                );
                assert!(stream.message().await.expect("EOF").is_none());
                drop(stream);
                assert_eq!(seen.stream_calls(), 1);
            }
            encodings.push((shape, compressed, encoded.load(Ordering::SeqCst)));
            binlog::assert_request(&sink, 1);
            assert_eq!(channel.retry_stats().transparent_retries, 1);
            assert_eq!(channel.retry_stats().policy_retries, 0);
            assert_eq!(channel.byte_budget_allocated(), 0);
        }
    }
    assert!(
        encodings.iter().all(|(_, _, count)| *count == 1),
        "{encodings:?}"
    );
}

#[tokio::test]
async fn decimal_retry_credits_reach_the_half_bucket_boundary_exactly() {
    for (ratio, successes, probe_attempts) in [
        ("0.1", 9, 1),
        ("0.1", 10, 1),
        ("0.1", 11, 2),
        ("0.5004", 2, 2), // The supported finer ratio leaves a real surplus.
    ] {
        let config = format!(
            r#"{{
            "retryThrottling":{{"maxTokens":4,"tokenRatio":{ratio}}},
            "methodConfig":[{{"name":[{{}}],"retryPolicy":{{
                "maxAttempts":2,"initialBackoff":"0.001s","maxBackoff":"0.001s",
                "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}}}]
        }}"#
        );
        let mut steps = vec![Step::FailPushback(Code::Unavailable, Pushback::DoNotRetry); 2];
        steps.extend(std::iter::repeat_n(Step::Ok("credit"), successes));
        steps.push(Step::Fail(Code::Unavailable));
        let (service, channel, _guard) = channel_with(Scripted::new(steps), &config).await;
        for _ in 0..2 {
            assert_eq!(
                say_hello(&channel).await.unwrap_err().code(),
                Code::Unavailable
            );
        }
        for _ in 0..successes {
            assert_eq!(
                name_of(say_hello(&channel).await.unwrap().get_ref()),
                "credit"
            );
        }
        assert_eq!(
            say_hello(&channel).await.unwrap_err().code(),
            Code::Unavailable
        );
        assert_eq!(
            service.calls(),
            2 + successes + probe_attempts,
            "ratio {ratio}, successes {successes}"
        );
    }
}

#[tokio::test]
async fn published_retry_throttler_remains_available_at_both_paths() {
    let config = pbrs_grpc::RetryThrottling {
        max_tokens: 4.0,
        token_ratio: 1.0,
    };
    let bucket: pbrs_grpc::service_config::RetryThrottler = pbrs_grpc::RetryThrottler::new(&config);
    assert_eq!(bucket.tokens().await, 4.0);
    assert_eq!(bucket.on_failure().await, 3.0);
    assert!(bucket.retry_allowed().await);
    assert_eq!(bucket.on_failure().await, 2.0);
    assert!(!bucket.retry_allowed().await);
    assert_eq!(bucket.on_success().await, 3.0);
    assert!(bucket.retry_allowed().await);
    for expected in [2.0, 1.0, 0.0, 0.0] {
        assert_eq!(bucket.on_failure().await, expected);
    }
    assert_eq!(bucket.on_success().await, 1.0);
}

/// One scripted unary outcome. `Copy` so the script stays shareable.
#[derive(Clone, Copy)]
enum Step {
    Ok(&'static str),
    Fail(Code),
    FailPushback(Code, Pushback),
    SleepOk(Duration, &'static str),
    SleepFail(Duration, Code),
}

/// One scripted server-streaming outcome.
#[derive(Clone, Copy)]
enum StreamStep {
    Messages(&'static [&'static str]),
    FailAfter(&'static [&'static str], Code),
    FailAfterPushback(&'static [&'static str], Pushback),
    Fail(Code),
    FailPushback(Code, Pushback),
    SleepFail(Duration, Code),
}

/// Counts unary calls and plays `steps[n]` for call `n` (1-based), repeating
/// the last step once the script runs out. Streaming calls play
/// `stream_steps` under a separate counter.
#[derive(Clone)]
struct Scripted {
    calls: Arc<AtomicUsize>,
    steps: Vec<Step>,
    stream_calls: Arc<AtomicUsize>,
    stream_steps: Vec<StreamStep>,
}

impl Scripted {
    fn new(steps: Vec<Step>) -> Self {
        assert!(!steps.is_empty());
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            steps,
            stream_calls: Arc::new(AtomicUsize::new(0)),
            stream_steps: vec![StreamStep::Messages(&[])],
        }
    }

    fn with_streams(mut self, steps: Vec<StreamStep>) -> Self {
        assert!(!steps.is_empty());
        self.stream_steps = steps;
        self
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn stream_calls(&self) -> usize {
        self.stream_calls.load(Ordering::SeqCst)
    }

    async fn play(&self, n: usize) -> Result<Response<HelloReply>, Status> {
        let step = self.steps.get(n - 1).or(self.steps.last()).unwrap();
        match *step {
            Step::Ok(message) => {
                let mut reply = HelloReply::new();
                reply.set_message(message);
                Ok(Response::new(reply))
            }
            Step::Fail(code) => Err(Status::new(code, "scripted")),
            Step::FailPushback(code, pushback) => {
                Err(Status::new(code, "scripted").with_retry_pushback(pushback))
            }
            Step::SleepOk(delay, message) => {
                tokio::time::sleep(delay).await;
                let mut reply = HelloReply::new();
                reply.set_message(message);
                Ok(Response::new(reply))
            }
            Step::SleepFail(delay, code) => {
                tokio::time::sleep(delay).await;
                Err(Status::new(code, "scripted"))
            }
        }
    }
}

impl Greeter for Scripted {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.play(n).await
    }

    async fn client_hello(
        &self,
        _request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("scripted"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let n = self.stream_calls.fetch_add(1, Ordering::SeqCst) + 1;
        let step = self
            .stream_steps
            .get(n - 1)
            .or(self.stream_steps.last())
            .unwrap();
        match *step {
            StreamStep::Fail(code) => Err(Status::new(code, "scripted")),
            StreamStep::FailPushback(code, pushback) => {
                Err(Status::new(code, "scripted").with_retry_pushback(pushback))
            }
            StreamStep::Messages(messages) => {
                let (tx, rx) = Streaming::channel(8);
                drop(tokio::spawn(async move {
                    for message in messages {
                        let mut reply = HelloReply::new();
                        reply.set_message(*message);
                        if tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                }));
                Ok(Response::new(rx))
            }
            StreamStep::FailAfter(messages, code) => {
                let (tx, rx) = Streaming::channel(8);
                drop(tokio::spawn(async move {
                    for message in messages {
                        let mut reply = HelloReply::new();
                        reply.set_message(*message);
                        if tx.send(reply).await.is_err() {
                            return;
                        }
                    }
                    tx.fail(Status::new(code, "scripted")).await;
                }));
                Ok(Response::new(rx))
            }
            StreamStep::FailAfterPushback(messages, pushback) => {
                let (tx, rx) = Streaming::channel(8);
                drop(tokio::spawn(async move {
                    for message in messages {
                        let mut reply = HelloReply::new();
                        reply.set_message(*message);
                        if tx.send(reply).await.is_err() {
                            return;
                        }
                    }
                    tx.fail(Status::unavailable("scripted").with_retry_pushback(pushback))
                        .await;
                }));
                Ok(Response::new(rx))
            }
            StreamStep::SleepFail(delay, code) => {
                tokio::time::sleep(delay).await;
                Err(Status::new(code, "scripted"))
            }
        }
    }

    async fn stream_hello(
        &self,
        _request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("scripted"))
    }
}

async fn channel_with(service: Scripted, json: &str) -> (Scripted, Channel, common::ServerGuard) {
    let (addr, guard) = serve(service.clone(), ServerConfig::default())
        .await
        .unwrap();
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .service_config(json)
        .unwrap();
    (service, channel, guard)
}

async fn say_hello(channel: &Channel) -> Result<Response<HelloReply>, Status> {
    tokio::time::timeout(
        CALL_BUDGET,
        channel.unary(SAY_HELLO, Request::new(req("ada"))),
    )
    .await
    .expect("unary call hung")
}

async fn collect_stream(channel: &Channel) -> Result<Vec<String>, Status> {
    let mut stream = tokio::time::timeout(
        CALL_BUDGET,
        channel.server_streaming(SERVER_HELLO, Request::new(req("ada"))),
    )
    .await
    .expect("stream headers hung")?
    .into_inner();
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout(CALL_BUDGET, stream.message())
            .await
            .expect("stream message hung")?
        {
            Some(reply) => out.push(name_of(&reply)),
            None => return Ok(out),
        }
    }
}

#[tokio::test]
async fn retry_recovers_after_transient_unavailable() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::Fail(Code::Unavailable),
            Step::Fail(Code::Unavailable),
            Step::Ok("recovered"),
        ]),
        json,
    )
    .await;
    let reply = say_hello(&channel).await.unwrap();
    assert_eq!(name_of(reply.get_ref()), "recovered");
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn cancellation_and_original_deadline_interrupt_policy_backoff() {
    for server_stream in [false, true] {
        for cancelled in [false, true] {
            let service = Scripted::new(vec![Step::Fail(Code::Unavailable), Step::Ok("follow-up")])
                .with_streams(vec![
                    StreamStep::Fail(Code::Unavailable),
                    StreamStep::Messages(&["follow-up"]),
                ]);
            let (addr, _guard) = serve(service.clone(), ServerConfig::new())
                .await
                .expect("serve");
            let ended = Arc::new(tokio::sync::Notify::new());
            let channel = Channel::connect_with(addr, pbrs_grpc::ChannelConfig::new()
                .connections(1).max_concurrent_rpcs(1)).await.expect("connect")
                .byte_budget(1024)
                .service_config(r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                    "maxAttempts":3,"initialBackoff":"5s","maxBackoff":"5s",
                    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE","CANCELLED","DEADLINE_EXCEEDED"]}}]}"#)
                .expect("policy")
                .observer(AttemptObserver { ended: ended.clone(), ready: AtomicUsize::new(0), cancel_on_retry_ready: None });
            let mut request = Request::new(req("first attempt"));
            request.set_timeout(if cancelled {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(150)
            });
            let started = Instant::now();
            let (handle, task) = begin_single_request(&channel, request, server_stream);
            tokio::time::timeout(Duration::from_secs(1), ended.notified())
                .await
                .expect("first attempt ended");
            assert_eq!(single_request_calls(&service, server_stream), 1);
            assert_eq!(
                channel.retry_stats().policy_retries,
                0,
                "backoff is not a dispatched retry"
            );
            assert_eq!(
                channel.byte_budget_allocated(),
                0,
                "backoff holds no byte permit"
            );
            if cancelled {
                handle.cancel();
            }
            let status = tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .expect("backoff interrupted")
                .expect("call task")
                .expect_err("terminal signal");
            assert_eq!(
                status.code(),
                if cancelled {
                    Code::Cancelled
                } else {
                    Code::DeadlineExceeded
                }
            );
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "do not wait for five-second backoff"
            );
            assert_eq!(
                single_request_calls(&service, server_stream),
                1,
                "no execution after terminal signal"
            );
            assert_eq!(channel.retry_stats().policy_retries, 0);
            assert_eq!(channel.byte_budget_allocated(), 0);
            tokio::time::timeout(
                Duration::from_secs(2),
                follow_up_single_request(&channel, server_stream),
            )
            .await
            .expect("RPC admission reclaimed");
            assert_eq!(single_request_calls(&service, server_stream), 2);
            assert_eq!(channel.byte_budget_allocated(), 0);
        }
    }
}

#[tokio::test]
async fn retry_byte_admission_failure_records_no_dispatched_retry() {
    for server_stream in [false, true] {
        let service = Scripted::new(vec![Step::Fail(Code::Unavailable), Step::Ok("follow-up")])
            .with_streams(vec![
                StreamStep::Fail(Code::Unavailable),
                StreamStep::Messages(&["follow-up"]),
            ]);
        let (addr, _guard) = serve(service.clone(), ServerConfig::new())
            .await
            .expect("serve");
        let ended = Arc::new(tokio::sync::Notify::new());
        let channel = Channel::connect_with(
            addr,
            pbrs_grpc::ChannelConfig::new()
                .connections(1)
                .max_concurrent_rpcs(1),
        )
        .await
        .expect("connect")
        .byte_budget(1024)
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                "maxAttempts":3,"initialBackoff":"0.1s","maxBackoff":"0.1s",
                "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
        )
        .expect("policy")
        .observer(AttemptObserver {
            ended: ended.clone(),
            ready: AtomicUsize::new(0),
            cancel_on_retry_ready: None,
        });
        let mut request = Request::new(req("first attempt"));
        request.set_timeout(Duration::from_secs(2));
        let (_, task) = begin_single_request(&channel, request, server_stream);
        tokio::time::timeout(Duration::from_secs(1), ended.notified())
            .await
            .expect("first attempt ended");
        let held = channel
            .byte_budget_tracker()
            .acquire(1024)
            .expect("occupy admission during backoff");
        let status = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("admission refusal returned")
            .expect("call task")
            .expect_err("no send capacity");
        assert_eq!(status.code(), Code::ResourceExhausted);
        assert_eq!(single_request_calls(&service, server_stream), 1);
        assert_eq!(
            channel.retry_stats().policy_retries,
            0,
            "byte rejection is not a dispatch"
        );
        drop(held);
        assert_eq!(channel.byte_budget_allocated(), 0);
        tokio::time::timeout(
            Duration::from_secs(2),
            follow_up_single_request(&channel, server_stream),
        )
        .await
        .expect("RPC admission reclaimed");
        assert_eq!(single_request_calls(&service, server_stream), 2);
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

#[tokio::test]
async fn retry_cancelled_after_connection_ready_records_no_dispatch() {
    for server_stream in [false, true] {
        let service = Scripted::new(vec![Step::Fail(Code::Unavailable), Step::Ok("follow-up")])
            .with_streams(vec![
                StreamStep::Fail(Code::Unavailable),
                StreamStep::Messages(&["follow-up"]),
            ]);
        let (addr, _guard) = serve(service.clone(), ServerConfig::new())
            .await
            .expect("serve");
        let handle = Arc::new(OnceLock::new());
        let channel = Channel::connect_with(
            addr,
            pbrs_grpc::ChannelConfig::new()
                .connections(1)
                .max_concurrent_rpcs(1),
        )
        .await
        .expect("connect")
        .byte_budget(1024)
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
                "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
        )
        .expect("policy")
        .observer(AttemptObserver {
            ended: Arc::new(tokio::sync::Notify::new()),
            ready: AtomicUsize::new(0),
            cancel_on_retry_ready: Some(handle.clone()),
        });
        let mut request = Request::new(req("first attempt"));
        request.set_timeout(Duration::from_secs(2));
        let (call_handle, task) = begin_single_request(&channel, request, server_stream);
        handle
            .set(call_handle)
            .expect("register handle before polling the call");
        let status = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("cancel returned")
            .expect("call task")
            .expect_err("HEADERS open cancelled");
        assert_eq!(status.code(), Code::Cancelled);
        assert_eq!(single_request_calls(&service, server_stream), 1);
        assert_eq!(
            channel.retry_stats().policy_retries,
            0,
            "cancellation before HEADERS is not a dispatch"
        );
        assert_eq!(channel.byte_budget_allocated(), 0);
        tokio::time::timeout(
            Duration::from_secs(2),
            follow_up_single_request(&channel, server_stream),
        )
        .await
        .expect("RPC admission reclaimed");
        assert_eq!(single_request_calls(&service, server_stream), 2);
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

async fn interrupted_retry_cause_is_not_counted(per_attempt_timeout: bool) {
    for server_stream in [false, true] {
        let service = if per_attempt_timeout {
            Scripted::new(vec![
                Step::SleepOk(Duration::from_secs(5), "late"),
                Step::Ok("follow-up"),
            ])
            .with_streams(vec![
                StreamStep::SleepFail(Duration::from_secs(5), Code::Unavailable),
                StreamStep::Messages(&["follow-up"]),
            ])
        } else {
            Scripted::new(vec![
                Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_secs(5))),
                Step::Ok("follow-up"),
            ])
            .with_streams(vec![
                StreamStep::FailPushback(
                    Code::Unavailable,
                    Pushback::Delay(Duration::from_secs(5)),
                ),
                StreamStep::Messages(&["follow-up"]),
            ])
        };
        let (addr, _guard) = serve(service.clone(), ServerConfig::new())
            .await
            .expect("serve");
        let ended = Arc::new(tokio::sync::Notify::new());
        let attempt_limit = if per_attempt_timeout {
            r#", "perAttemptRecvTimeout":"0.05s""#
        } else {
            ""
        };
        let config = format!(
            r#"{{"methodConfig":[{{"name":[{{}}],"retryPolicy":{{
            "maxAttempts":3,"initialBackoff":"5s","maxBackoff":"5s",
            "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]{attempt_limit}}}}}]}}"#
        );
        let channel = Channel::connect_with(
            addr,
            pbrs_grpc::ChannelConfig::new()
                .connections(1)
                .max_concurrent_rpcs(1),
        )
        .await
        .expect("connect")
        .byte_budget(1024)
        .service_config(&config)
        .expect("policy")
        .observer(AttemptObserver {
            ended: ended.clone(),
            ready: AtomicUsize::new(0),
            cancel_on_retry_ready: None,
        });
        let mut request = Request::new(req("first attempt"));
        request.set_timeout(Duration::from_secs(2));
        let (handle, task) = begin_single_request(&channel, request, server_stream);
        tokio::time::timeout(Duration::from_secs(1), ended.notified())
            .await
            .expect("first attempt ended");
        let stats = channel.retry_stats();
        assert_eq!(
            (
                stats.policy_retries,
                stats.pushback_delays,
                stats.per_attempt_timeouts
            ),
            (0, 0, 0),
            "an interrupted retry cause is not a dispatched attempt"
        );
        handle.cancel();
        let status = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("backoff interrupted")
            .expect("call task")
            .expect_err("cancelled");
        assert_eq!(status.code(), Code::Cancelled);
        assert_eq!(single_request_calls(&service, server_stream), 1);
        assert_eq!(channel.byte_budget_allocated(), 0);
        tokio::time::timeout(
            Duration::from_secs(2),
            follow_up_single_request(&channel, server_stream),
        )
        .await
        .expect("RPC admission reclaimed");
        assert_eq!(single_request_calls(&service, server_stream), 2);
        let stats = channel.retry_stats();
        assert_eq!(
            (
                stats.policy_retries,
                stats.pushback_delays,
                stats.per_attempt_timeouts
            ),
            (0, 0, 0)
        );
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

#[tokio::test]
async fn cancelled_pushback_records_no_dispatched_retry_cause() {
    interrupted_retry_cause_is_not_counted(false).await;
}

#[tokio::test]
async fn cancelled_attempt_timeout_backoff_records_no_retry_cause() {
    interrupted_retry_cause_is_not_counted(true).await;
}

#[tokio::test]
async fn transparent_replacement_does_not_count_the_policy_dispatch_twice() {
    use pbrs::Serialize;
    for server_stream in [false, true] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("address");
        let requests = Arc::new(AtomicUsize::new(0));
        let seen = requests.clone();
        let entered = Arc::new(tokio::sync::Notify::new());
        let third_entered = entered.clone();
        let release = Arc::new(tokio::sync::Notify::new());
        let third_release = release.clone();
        let server = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((socket, _)) = listener.accept().await {
                let seen = seen.clone();
                let entered = third_entered.clone();
                let release = third_release.clone();
                connections.spawn(async move {
                    let mut conn = h2::server::handshake(socket).await.expect("handshake");
                    while let Some(Ok((head, mut respond))) = conn.accept().await {
                        let request = seen.fetch_add(1, Ordering::SeqCst);
                        // Both the configured retry and its transparent replacement carry one.
                        // The following independent call starts again without the header.
                        assert_previous_attempts(
                            head.headers(),
                            (request == 1 || request == 2).then_some(1),
                        );
                        if request == 1 {
                            respond.send_reset(h2::Reason::REFUSED_STREAM);
                            continue;
                        }
                        if request == 2 {
                            entered.notify_one();
                            release.notified().await;
                        }
                        let response = http::Response::builder()
                            .status(200)
                            .header("content-type", "application/grpc");
                        if request == 0 {
                            respond
                                .send_response(
                                    response
                                        .header("grpc-status", "14")
                                        .body(())
                                        .expect("rejection"),
                                    true,
                                )
                                .expect("trailers-only");
                        } else {
                            let mut send = respond
                                .send_response(response.body(()).expect("headers"), false)
                                .expect("response");
                            let payload =
                                common::reply("follow-up").serialize().expect("serialize");
                            send.send_data(
                                pbrs_grpc::codec::encode(&payload, false).expect("frame"),
                                false,
                            )
                            .expect("DATA");
                            let mut trailers = http::HeaderMap::new();
                            trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
                            send.send_trailers(trailers).expect("trailers");
                        }
                    }
                });
            }
        });
        let _guard = common::ServerGuard(server);
        let channel = Channel::connect_with(
            addr,
            pbrs_grpc::ChannelConfig::new()
                .connections(1)
                .max_concurrent_rpcs(1),
        )
        .await
        .expect("connect")
        .byte_budget(1024)
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
                "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
        )
        .expect("policy");
        let mut request = Request::new(req("side-effect"));
        request.set_timeout(Duration::from_secs(2));
        let (_, task) = begin_single_request(&channel, request, server_stream);
        tokio::time::timeout(Duration::from_secs(1), entered.notified())
            .await
            .expect("transparent replacement entered");
        assert_eq!(requests.load(Ordering::SeqCst), 3);
        let stats = channel.retry_stats();
        assert_eq!(
            stats.policy_retries, 1,
            "policy dispatch counted once before terminal response"
        );
        assert_eq!(stats.transparent_retries, 1);
        release.notify_one();
        let result = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("response returned")
            .expect("call task")
            .expect("success");
        if let Some(mut stream) = result {
            assert_eq!(
                name_of(&stream.message().await.expect("receive").expect("message")),
                "follow-up"
            );
            assert!(stream.message().await.expect("EOF").is_none());
            drop(stream);
        }
        assert_eq!(channel.retry_stats().policy_retries, 1);
        assert_eq!(channel.byte_budget_allocated(), 0);
        tokio::time::timeout(
            Duration::from_secs(2),
            follow_up_single_request(&channel, server_stream),
        )
        .await
        .expect("RPC admission reclaimed");
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

async fn replay_overflow_debit(server_stream: bool) {
    let json = r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
        "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
        "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":6,"tokenRatio":1}}"#;
    for (code, refusal, expected_attempts) in [
        (Code::Unavailable, false, 2),
        (Code::Unavailable, true, 2),
        (Code::InvalidArgument, true, 2),
        (Code::InvalidArgument, false, 3),
    ] {
        let first = if refusal {
            Step::FailPushback(code, Pushback::DoNotRetry)
        } else {
            Step::Fail(code)
        };
        let stream = if refusal {
            StreamStep::FailPushback(code, Pushback::DoNotRetry)
        } else {
            StreamStep::Fail(code)
        };
        // The probe always uses unary, including after a streaming rejection.
        let mut steps = vec![Step::Fail(Code::Unavailable)];
        if !server_stream {
            steps.insert(0, first);
        }
        let service = Scripted::new(steps).with_streams(vec![stream]);
        let (service, channel, _guard) = channel_with(service, json).await;
        let channel = channel.max_encoding_message_size(8);
        // Five protobuf bytes fit. Gzip expands them beyond the replay limit.
        let mut request = Request::new(req("ada"));
        request.set_compress(true);
        request.set_timeout(CALL_BUDGET);
        let status = if server_stream {
            channel
                .server_streaming::<_, HelloReply>(SERVER_HELLO, request)
                .await
                .unwrap_err()
        } else {
            channel
                .unary::<_, HelloReply>(SAY_HELLO, request)
                .await
                .unwrap_err()
        };
        assert_eq!(status.code(), code);
        assert_eq!(status.message(), "scripted");
        assert_eq!(service.calls() + service.stream_calls(), 1);
        assert_eq!(channel.byte_budget_allocated(), 0);
        let stats = channel.retry_stats();
        assert_eq!(stats.policy_retries, 0);
        assert_eq!(stats.pushback_refusals, 0);
        assert_eq!(stats.throttled, 0);
        assert_eq!(stats.exhausted, 0);

        // With one debit the probe goes 5 -> 4 -> 3 and stops at half.
        // Zero debits permit three sends. Two debits permit only one.
        let before = service.calls();
        assert_eq!(
            say_hello(&channel).await.unwrap_err().code(),
            Code::Unavailable
        );
        assert_eq!(
            service.calls() - before,
            expected_attempts,
            "{code:?} refusal={refusal}"
        );
        let stats = channel.retry_stats();
        assert_eq!(stats.throttled, u64::from(expected_attempts == 2));
        assert_eq!(stats.exhausted, u64::from(expected_attempts == 3));
    }
}

#[tokio::test]
async fn unary_replay_overflow_charges_qualifying_failure_once() {
    replay_overflow_debit(false).await;
}

#[tokio::test]
async fn streaming_replay_overflow_charges_qualifying_failure_once() {
    replay_overflow_debit(true).await;
}

#[tokio::test]
async fn oversized_policy_request_never_dispatches_or_debits_throttling() {
    let service = Scripted::new(vec![Step::Fail(Code::Unavailable), Step::Ok("recovered")]);
    let (addr, _guard) = serve(service.clone(), ServerConfig::new())
        .await
        .expect("serve");
    let channel = Channel::connect_with(
        addr,
        pbrs_grpc::ChannelConfig::new()
            .connections(1)
            .max_concurrent_rpcs(1),
    )
    .await
    .expect("connect")
    .max_encoding_message_size(32)
    .byte_budget(1024)
    .service_config(
        r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
            "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
            "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE","RESOURCE_EXHAUSTED"]}}],
            "retryThrottling":{"maxTokens":3,"tokenRatio":1}}"#,
    )
    .expect("policy");
    let status = channel
        .unary::<_, HelloReply>(SAY_HELLO, Request::new(req(&"x".repeat(128))))
        .await
        .expect_err("oversize request");
    assert_eq!(status.code(), Code::ResourceExhausted);
    assert_eq!(service.calls(), 0);
    assert_eq!(channel.retry_stats(), pbrs_grpc::RetryStats::default());
    assert_eq!(channel.byte_budget_allocated(), 0);
    // With maxTokens=3, a second debit would put the bucket below its refusal
    // threshold. This eligible failure can retry only if encode rejection
    // left the shared throttler intact.
    let response = tokio::time::timeout(Duration::from_secs(2), say_hello(&channel))
        .await
        .expect("RPC admission reclaimed")
        .expect("throttler was not debited");
    assert_eq!(name_of(response.get_ref()), "recovered");
    assert_eq!(service.calls(), 2);
    assert_eq!(channel.retry_stats().policy_retries, 1);
    assert_eq!(channel.byte_budget_allocated(), 0);
}

#[tokio::test]
async fn service_config_status_codes_select_retry_and_hedging_attempts() {
    for spelling in [serde_json::json!(14), serde_json::json!("uNaVaIlAbLe")] {
        let policies = [
            serde_json::json!({"name":[{}],"retryPolicy":{
                "maxAttempts":2,"initialBackoff":"0.001s","maxBackoff":"0.001s",
                "backoffMultiplier":1,"retryableStatusCodes":[spelling]}}),
            serde_json::json!({"name":[{}],"hedgingPolicy":{
                "maxAttempts":2,"hedgingDelay":"30s","nonFatalStatusCodes":[spelling]}}),
        ];
        for entry in policies {
            let hedging = entry.get("hedgingPolicy").is_some();
            let config = serde_json::json!({"methodConfig":[entry]}).to_string();
            let service = Scripted::new(vec![Step::Fail(Code::Unavailable), Step::Ok("recovered")]);
            let (service, channel, _guard) = channel_with(service, &config).await;
            let reply = tokio::time::timeout(CALL_BUDGET, say_hello(&channel))
                .await
                .expect("qualifying failure should dispatch the next attempt")
                .expect("second attempt");
            assert_eq!(name_of(reply.get_ref()), "recovered");
            assert_eq!(service.calls(), 2);
            let stats = channel.retry_stats();
            assert_eq!(stats.hedged_sends, u64::from(hedging));
            assert_eq!(stats.policy_retries, u64::from(!hedging));
        }
    }
}

#[tokio::test]
async fn retry_exhausts_attempts() {
    let json = r#"{"methodConfig": [{"name": [{"service": "helloworld.Greeter", "method": "SayHello"}],
        "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) =
        channel_with(Scripted::new(vec![Step::Fail(Code::Unavailable)]), json).await;
    let err = say_hello(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn non_retryable_code_fails_fast() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 4, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) =
        channel_with(Scripted::new(vec![Step::Fail(Code::Internal)]), json).await;
    let err = say_hello(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert_eq!(service.calls(), 1);
}

#[tokio::test]
async fn pushback_do_not_retry_stops_after_one_attempt() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 4, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::FailPushback(
            Code::Unavailable,
            Pushback::DoNotRetry,
        )]),
        json,
    )
    .await;
    let err = say_hello(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(err.retry_pushback(), Some(Pushback::DoNotRetry));
    assert_eq!(service.calls(), 1);
}

#[tokio::test]
async fn server_emits_representable_pushback_on_the_wire() {
    use pbrs::Serialize;

    let max = Duration::from_millis(2_147_483_647);
    let cases = [
        (Duration::ZERO, "0"),
        (Duration::from_nanos(1), "1"),
        (Duration::from_millis(1) + Duration::from_nanos(1), "2"),
        (max, "2147483647"),
        (max + Duration::from_nanos(1), "-1"),
        (Duration::from_millis(2_147_483_648), "-1"),
        (Duration::MAX, "-1"),
    ];
    tokio::time::timeout(CALL_BUDGET, async {
        for (delay, expected) in cases {
            let service = Scripted::new(vec![Step::FailPushback(
                Code::Unavailable,
                Pushback::Delay(delay),
            )]);
            let (addr, _guard) = serve(service, ServerConfig::default())
                .await
                .expect("server");
            let socket = tokio::net::TcpStream::connect(addr).await.expect("connect");
            let (sender, connection) = h2::client::handshake(socket).await.expect("handshake");
            drop(tokio::spawn(async move {
                let _connection_result = connection.await;
            }));
            let request = http::Request::builder()
                .method(http::Method::POST)
                .uri(format!("http://{addr}{SAY_HELLO}"))
                .header(http::header::CONTENT_TYPE, "application/grpc")
                .header(http::header::TE, "trailers")
                .body(())
                .expect("request");
            let mut sender = sender.ready().await.expect("ready");
            let (response, mut request_body) =
                sender.send_request(request, false).expect("send request");
            let payload = req("ada").serialize().expect("encode request");
            request_body
                .send_data(
                    pbrs_grpc::codec::encode(&payload, false).expect("request frame"),
                    true,
                )
                .expect("send request body");

            let response = response.await.expect("response");
            assert_eq!(response.status(), http::StatusCode::OK);
            assert_eq!(
                response
                    .headers()
                    .get("grpc-status")
                    .and_then(|value| value.to_str().ok()),
                Some("14")
            );
            let pushback = response.headers().get_all("grpc-retry-pushback-ms");
            assert_eq!(pushback.iter().count(), 1);
            assert_eq!(
                pushback.iter().next().and_then(|value| value.to_str().ok()),
                Some(expected)
            );
            let mut body = response.into_body();
            assert!(body.data().await.is_none(), "trailers-only response");
            assert!(body.trailers().await.expect("trailers").is_none());
        }
    })
    .await
    .expect("wire pushback cases completed");
}

#[tokio::test]
async fn streaming_pushback_rounds_up_in_trailers() {
    let service = Scripted::new(vec![Step::Fail(Code::Internal)]).with_streams(vec![
        StreamStep::FailAfterPushback(&["first"], Pushback::Delay(Duration::from_nanos(1))),
    ]);
    let (addr, _guard) = serve(service, ServerConfig::default())
        .await
        .expect("server");
    let channel = Channel::connect(addr).await.expect("connect");
    let mut stream = tokio::time::timeout(
        CALL_BUDGET,
        channel.server_streaming::<_, HelloReply>(SERVER_HELLO, Request::new(req("ada"))),
    )
    .await
    .expect("stream headers")
    .expect("response")
    .into_inner();
    let first = tokio::time::timeout(CALL_BUDGET, stream.message())
        .await
        .expect("first message timeout")
        .expect("first message")
        .expect("item");
    assert_eq!(name_of(&first), "first");
    let status = tokio::time::timeout(CALL_BUDGET, stream.message())
        .await
        .expect("terminal status timeout")
        .expect_err("terminal status");
    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(
        status.retry_pushback(),
        Some(Pushback::Delay(Duration::from_millis(1)))
    );
}

#[tokio::test]
async fn pushback_delay_still_retries() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "1s", "maxBackoff": "1s",
        "backoffMultiplier": 1.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_millis(5))),
            Step::Ok("pushed"),
        ]),
        json,
    )
    .await;
    // The 1s computed backoff would blow the call budget; the 5ms pushback
    // wins instead.
    let reply = say_hello(&channel).await.unwrap();
    assert_eq!(name_of(reply.get_ref()), "pushed");
    assert_eq!(service.calls(), 2);
}

#[tokio::test]
async fn explicit_pushback_resets_the_next_unpushed_retry_for_both_rpc_shapes() {
    let json = r#"{"methodConfig": [{"name": [{}], "timeout": "2s", "retryPolicy": {
        "maxAttempts": 4, "initialBackoff": "0.01s", "maxBackoff": "10s",
        "backoffMultiplier": 200.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    for delay in [Duration::ZERO, Duration::from_millis(5)] {
        let pushback = Pushback::Delay(delay);
        let service = Scripted::new(vec![
            Step::Fail(Code::Unavailable),
            Step::FailPushback(Code::Unavailable, pushback),
            Step::Fail(Code::Unavailable),
            Step::Ok("recovered"),
        ])
        .with_streams(vec![
            StreamStep::Fail(Code::Unavailable),
            StreamStep::FailPushback(Code::Unavailable, pushback),
            StreamStep::Fail(Code::Unavailable),
            StreamStep::Messages(&["recovered"]),
        ]);
        let (service, channel, _guard) = channel_with(service, json).await;
        // Reusing the cumulative retry count yields at least eight seconds
        // of jittered backoff at attempt three, beyond the two-second deadline.
        let unary = say_hello(&channel).await;
        let streaming = collect_stream(&channel).await;
        assert_eq!(
            name_of(unary.expect("unary retry after pushback").get_ref()),
            "recovered"
        );
        assert_eq!(
            streaming.expect("streaming retry after pushback"),
            ["recovered"]
        );
        assert_eq!(service.calls(), 4);
        assert_eq!(service.stream_calls(), 4);
        assert_eq!(channel.retry_stats().pushback_delays, 2);
    }
}

#[tokio::test]
async fn repeated_pushback_respects_the_total_attempt_limit() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.01s", "maxBackoff": "0.1s",
        "backoffMultiplier": 2, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let immediate = Pushback::Delay(Duration::ZERO);
    let delayed = Pushback::Delay(Duration::from_millis(3));
    let service = Scripted::new(vec![
        Step::FailPushback(Code::Unavailable, immediate),
        Step::FailPushback(Code::Unavailable, delayed),
        Step::Fail(Code::Unavailable),
        Step::Ok("beyond limit"),
    ])
    .with_streams(vec![
        StreamStep::FailPushback(Code::Unavailable, immediate),
        StreamStep::FailPushback(Code::Unavailable, delayed),
        StreamStep::Fail(Code::Unavailable),
        StreamStep::Messages(&["beyond limit"]),
    ]);
    let (service, channel, _guard) = channel_with(service, json).await;
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(
        collect_stream(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 3);
    assert_eq!(service.stream_calls(), 3);
    assert_eq!(channel.retry_stats().pushback_delays, 4);
}

#[tokio::test]
async fn throttling_disables_retries_when_drained() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.005s", "maxBackoff": "0.01s",
        "backoffMultiplier": 1.0, "retryableStatusCodes": ["UNAVAILABLE"]}}],
        "retryThrottling": {"maxTokens": 4, "tokenRatio": 0.1}}"#;
    for stream in [false, true] {
        let service = Scripted::new(vec![Step::Fail(Code::Unavailable)])
            .with_streams(vec![StreamStep::Fail(Code::Unavailable)]);
        let (service, channel, _guard) = channel_with(service, json).await;
        // 4 -> 3 permits one retry; 3 -> 2 suppresses the next send.
        // Each following RPC still gets its initial attempt.
        for expected in [2, 3, 4] {
            let (_, call) = begin_single_request(&channel, Request::new(req("Ada")), stream);
            assert_eq!(call.await.unwrap().unwrap_err().code(), Code::Unavailable);
            assert_eq!(single_request_calls(&service, stream), expected);
        }
    }
}

#[tokio::test]
async fn sequential_throttling_qualifies_attempts_across_methods() {
    let json = r#"{"methodConfig":[{"name":[{"service":"helloworld.Greeter","method":"SayHello"}],
        "retryPolicy":{"maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
        "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":4,"tokenRatio":2}}"#;
    let service = Scripted::new(vec![
        Step::Fail(Code::InvalidArgument),
        Step::Fail(Code::Unavailable),
        Step::Ok("first"),
        Step::Fail(Code::Unavailable),
        Step::Fail(Code::Unavailable),
        Step::Ok("last"),
    ])
    .with_streams(vec![
        StreamStep::Fail(Code::Unavailable),
        StreamStep::FailPushback(Code::InvalidArgument, Pushback::DoNotRetry),
        StreamStep::Messages(&["credit"]),
    ]);
    let (service, channel, _guard) = channel_with(service, json).await;
    // Neither an unconfigured method's failure nor a fatal code drains the bucket.
    assert_eq!(
        collect_stream(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    assert_eq!(
        name_of(say_hello(&channel).await.unwrap().get_ref()),
        "first"
    );
    assert_eq!(service.calls(), 3);
    // The refusal counts even on the unconfigured method: 4 -> 3. The next
    // eligible failure hits 2, so this RPC cannot send a retry.
    assert_eq!(
        collect_stream(&channel).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 4);
    // A successful call to any method refunds the configured ratio.
    assert_eq!(collect_stream(&channel).await.unwrap(), ["credit"]);
    assert_eq!(
        name_of(say_hello(&channel).await.unwrap().get_ref()),
        "last"
    );
    assert_eq!(service.calls(), 6);
}

#[tokio::test]
async fn server_stream_credits_one_observed_success_across_methods() {
    let config = r#"{"methodConfig":[{"name":[{"service":"helloworld.Greeter","method":"SayHello"}],
        "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
        "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":4,"tokenRatio":2}}"#;
    let refused = Step::FailPushback(Code::Unavailable, Pushback::DoNotRetry);
    let fail = Step::Fail(Code::Unavailable);
    let service = Scripted::new(vec![
        refused,
        refused,
        fail,
        fail,
        fail,
        Step::Ok("recovered"),
    ])
    .with_streams(vec![StreamStep::Messages(&["first"])]);
    let (service, channel, _guard) = channel_with(service, config).await;
    for _ in 0..2 {
        assert_eq!(
            say_hello(&channel).await.unwrap_err().code(),
            Code::Unavailable
        );
    }

    let mut stream = channel
        .server_streaming::<_, HelloReply>(SERVER_HELLO, Request::new(req("ada")))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(name_of(&stream.message().await.unwrap().unwrap()), "first");
    // At two tokens, headers and a message cannot finance a retry.
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 3);
    stream.trailers().await.unwrap();
    assert!(stream.message().await.unwrap().is_none());
    stream.trailers().await.unwrap();
    // One terminal credit moves one token to three. The next failure
    // reaches the threshold again, including after repeated terminal reads.
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 4);
    collect_stream(&channel).await.unwrap();
    assert_eq!(
        name_of(say_hello(&channel).await.unwrap().get_ref()),
        "recovered"
    );
    assert_eq!(service.calls(), 6);
}

#[tokio::test]
async fn committed_stream_debits_only_a_qualifying_peer_failure() {
    let config = r#"{"methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":2,
        "initialBackoff":"0s","maxBackoff":"0s","backoffMultiplier":1,
        "retryableStatusCodes":["UNAVAILABLE"]}}],"retryThrottling":{"maxTokens":4,"tokenRatio":1}}"#;
    for code in [Code::Unavailable, Code::InvalidArgument] {
        let service = Scripted::new(vec![Step::Fail(Code::Unavailable), Step::Ok("retried")])
            .with_streams(vec![StreamStep::FailAfter(&["committed"], code)]);
        let (service, channel, _guard) = channel_with(service, config).await;
        assert_eq!(collect_stream(&channel).await.unwrap_err().code(), code);
        let result = say_hello(&channel).await;
        if code == Code::Unavailable {
            assert_eq!(result.unwrap_err().code(), Code::Unavailable);
            assert_eq!(service.calls(), 1);
        } else {
            assert_eq!(name_of(result.unwrap().get_ref()), "retried");
            assert_eq!(service.calls(), 2);
        }
        assert_eq!(service.stream_calls(), 1);
    }
}

#[tokio::test]
async fn sequential_throttling_debits_exhausted_attempts() {
    let json = r#"{"methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":2,
      "initialBackoff":"0s","maxBackoff":"0s","backoffMultiplier":1,
      "retryableStatusCodes":["UNAVAILABLE"]}}],"retryThrottling":{"maxTokens":6,"tokenRatio":1}}"#;
    let service = Scripted::new(vec![Step::Fail(Code::Unavailable)])
        .with_streams(vec![StreamStep::Fail(Code::Unavailable)]);
    let (service, channel, _guard) = channel_with(service, json).await;
    // Even the final unary attempt is a qualifying failure: 6 -> 5 -> 4.
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 2);
    // The stream's first failed attempt takes the shared bucket to half.
    assert_eq!(
        collect_stream(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.stream_calls(), 1);
}

#[tokio::test]
async fn throttling_refills_on_success() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 2, "initialBackoff": "0.005s", "maxBackoff": "0.01s",
        "backoffMultiplier": 1.0, "retryableStatusCodes": ["UNAVAILABLE"]}}],
        "retryThrottling": {"maxTokens": 4, "tokenRatio": 4.0}}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::Fail(Code::Unavailable),
            Step::Fail(Code::Unavailable),
            Step::Ok("fine"),
            Step::Fail(Code::Unavailable),
            Step::Ok("fine"),
        ]),
        json,
    )
    .await;
    // Both failed attempts debit the bucket from 4 to 2; success refills to 4.
    say_hello(&channel).await.unwrap_err();
    assert_eq!(service.calls(), 2);
    let reply = say_hello(&channel).await.unwrap();
    assert_eq!(name_of(reply.get_ref()), "fine");
    // Still above half, so this call retries its transient failure.
    let reply = say_hello(&channel).await.unwrap();
    assert_eq!(name_of(reply.get_ref()), "fine");
    assert_eq!(service.calls(), 5);
}

fn observe_attempts(channel: Channel) -> (Channel, Arc<tokio::sync::Notify>) {
    let ended = Arc::new(tokio::sync::Notify::new());
    let channel = channel.observer(AttemptObserver {
        ended: ended.clone(),
        ready: AtomicUsize::new(0),
        cancel_on_retry_ready: None,
    });
    (channel, ended)
}

async fn first_attempt_end(ended: &tokio::sync::Notify) {
    tokio::time::timeout(Duration::from_secs(10), ended.notified())
        .await
        .expect("an attempt must finish");
}

#[tokio::test]
async fn hedge_nonfatal_advances_with_another_attempt_in_flight() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":3,"hedgingDelay":"4s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(30), "slow"),
            Step::Fail(Code::Unavailable),
            Step::Ok("third"),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let mut task = tokio::spawn(async move { say_hello(&channel).await });
    first_attempt_end(&ended).await;
    let response = tokio::time::timeout(Duration::from_secs(2), &mut task)
        .await
        .expect("nonfatal outcome must advance the scheduled hedge")
        .expect("join")
        .expect("third attempt");
    assert_eq!(name_of(response.get_ref()), "third");
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn hedge_multiple_nonfatal_completions_advance_multiple_attempts() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":5,"hedgingDelay":"2s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepFail(Duration::from_secs(5), Code::Unavailable),
            Step::SleepFail(Duration::from_secs(3), Code::Unavailable),
            Step::SleepOk(Duration::from_secs(30), "slow third"),
            Step::SleepOk(Duration::from_secs(30), "slow fourth"),
            Step::Ok("fifth"),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let mut task = tokio::spawn(async move { say_hello(&channel).await });
    first_attempt_end(&ended).await;
    let response = tokio::time::timeout(Duration::from_millis(1500), &mut task)
        .await
        .expect("both nonfatal outcomes must advance separate hedges")
        .expect("join")
        .expect("fifth attempt");
    assert_eq!(name_of(response.get_ref()), "fifth");
    assert_eq!(service.calls(), 5);
}

#[tokio::test]
async fn hedge_zero_pushback_advances_with_another_attempt_in_flight() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":3,"hedgingDelay":"4s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(30), "slow"),
            Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::ZERO)),
            Step::Ok("third"),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let mut task = tokio::spawn(async move { say_hello(&channel).await });
    first_attempt_end(&ended).await;
    let response = tokio::time::timeout(Duration::from_secs(2), &mut task)
        .await
        .expect("zero pushback must advance the scheduled hedge")
        .expect("join")
        .expect("third attempt");
    assert_eq!(name_of(response.get_ref()), "third");
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn hedge_pushback_delays_when_no_attempt_is_in_flight() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":2,"hedgingDelay":"5s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_secs(2))),
            Step::Ok("second"),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let mut task = tokio::spawn(async move { say_hello(&channel).await });
    first_attempt_end(&ended).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(750), &mut task)
            .await
            .is_err(),
        "pushback must delay the next hedge"
    );
    assert_eq!(service.calls(), 1);
    let response = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("delayed hedge")
        .expect("join")
        .expect("second attempt");
    assert_eq!(name_of(response.get_ref()), "second");
    assert_eq!(service.calls(), 2);
}

#[tokio::test]
async fn hedge_pushback_replaces_the_timer_with_another_attempt_in_flight() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":3,"hedgingDelay":"0.2s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(30), "slow"),
            Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_secs(2))),
            Step::Ok("third"),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let mut task = tokio::spawn(async move { say_hello(&channel).await });
    first_attempt_end(&ended).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(750), &mut task)
            .await
            .is_err(),
        "pushback must replace the scheduled timer"
    );
    assert_eq!(service.calls(), 2);
    let response = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("delayed hedge")
        .expect("join")
        .expect("third attempt");
    assert_eq!(name_of(response.get_ref()), "third");
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn hedge_do_not_retry_stays_sticky_across_later_nonfatal_results() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":3,"hedgingDelay":"0.1s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepFail(Duration::from_secs(1), Code::Unavailable),
            Step::FailPushback(Code::Unavailable, Pushback::DoNotRetry),
            Step::Ok("must not run"),
        ]),
        json,
    )
    .await;
    let status = say_hello(&channel).await.expect_err("both attempts fail");
    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(service.calls(), 2);
}

#[tokio::test]
async fn each_nonfatal_hedge_failure_debits_before_the_next_send() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":4,"hedgingDelay":"60s","nonFatalStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":4,"tokenRatio":1.0}}"#;
    let (service, channel, _guard) =
        channel_with(Scripted::new(vec![Step::Fail(Code::Unavailable)]), json).await;

    // Immediate nonfatal completions drive the sends. The second qualifying
    // failure reaches half of capacity, so later hedges must be suppressed.
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 2);
    // Even while throttled a new logical call still sends its first attempt.
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn hedge_delayed_send_returns_last_error_when_throttled() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":2,"hedgingDelay":"5s","nonFatalStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":4,"tokenRatio":1}}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_secs(2))),
            Step::FailPushback(Code::Unavailable, Pushback::DoNotRetry),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let first_channel = channel.clone();
    let task = tokio::spawn(async move { say_hello(&first_channel).await });
    first_attempt_end(&ended).await;
    // The first failure leaves three tokens. This independent refusal drops
    // the shared balance to two before the first call's timer tries to send.
    let second = say_hello(&channel).await.expect_err("drain throttle");
    assert_eq!(second.code(), Code::Unavailable);
    let first = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("throttled hedge must not hang")
        .expect("join")
        .expect_err("throttled hedge returns the last error");
    assert_eq!(first.code(), Code::Unavailable);
    assert_eq!(service.calls(), 2);
    assert_eq!(channel.retry_stats().throttled, 1);
}

#[tokio::test]
async fn hedge_pushback_wait_observes_cancel_and_deadline() {
    for cancel in [true, false] {
        let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
            "maxAttempts":2,"hedgingDelay":"10s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
        let (service, channel, _guard) = channel_with(
            Scripted::new(vec![
                Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_secs(5))),
                Step::Ok("must not run"),
            ]),
            json,
        )
        .await;
        let (channel, sink) = binlog::with_log(channel);
        let (channel, ended) = observe_attempts(channel);
        let mut request = Request::new(req("cancel or deadline"));
        request.set_timeout(Duration::from_secs(2));
        let (handle, task) = begin_single_request(&channel, request, false);
        first_attempt_end(&ended).await;
        if cancel {
            handle.cancel();
        }
        let status = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("cancel or deadline completes")
            .expect("join")
            .expect_err("call must fail");
        assert_eq!(
            status.code(),
            if cancel {
                Code::Cancelled
            } else {
                Code::DeadlineExceeded
            }
        );
        assert_eq!(service.calls(), 1);
        assert!(
            !sink
                .records()
                .iter()
                .any(|r| r.entry.event == pbrs_grpc::binlog::EventType::ServerTrailer),
            "an earlier hedge rejection cannot become the cancelled or expired call's trailer"
        );
    }
}

#[tokio::test]
async fn hedge_normal_delay_resumes_after_pushback_send() {
    let json = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
        "maxAttempts":3,"hedgingDelay":"1s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::FailPushback(Code::Unavailable, Pushback::Delay(Duration::from_secs(1))),
            Step::SleepOk(Duration::from_secs(30), "slow"),
            Step::Ok("third"),
        ]),
        json,
    )
    .await;
    let (channel, ended) = observe_attempts(channel);
    let mut task = tokio::spawn(async move { say_hello(&channel).await });
    first_attempt_end(&ended).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while service.calls() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("delayed second attempt");
    assert!(
        tokio::time::timeout(Duration::from_millis(350), &mut task)
            .await
            .is_err(),
        "normal delay must apply before the third attempt"
    );
    assert_eq!(service.calls(), 2);
    let response = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("third attempt")
        .expect("join")
        .expect("successful third");
    assert_eq!(name_of(response.get_ref()), "third");
    assert_eq!(service.calls(), 3);
}

#[tokio::test]
async fn hedge_zero_and_unset_delay_exhaust_attempts() {
    for delay in ["", r#","hedgingDelay":"0s""#] {
        let json = format!(
            r#"{{"methodConfig":[{{"name":[{{}}],"hedgingPolicy":{{"maxAttempts":3{delay},"nonFatalStatusCodes":["UNAVAILABLE"]}}}}]}}"#
        );
        let (service, channel, _guard) =
            channel_with(Scripted::new(vec![Step::Fail(Code::Unavailable)]), &json).await;
        let status = tokio::time::timeout(Duration::from_secs(5), say_hello(&channel))
            .await
            .expect("attempts complete")
            .expect_err("all attempts fail");
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(service.calls(), 3);
    }
}

#[tokio::test]
async fn hedging_first_ok_wins() {
    let json = r#"{"methodConfig": [{"name": [{}],
        "hedgingPolicy": {"maxAttempts": 3, "hedgingDelay": "0.05s",
        "nonFatalStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(1), "slow"),
            Step::Ok("hedged"),
        ]),
        json,
    )
    .await;
    let start = Instant::now();
    let reply = say_hello(&channel).await.unwrap();
    let elapsed = start.elapsed();
    assert_eq!(name_of(reply.get_ref()), "hedged");
    assert_eq!(service.calls(), 2);
    assert!(
        elapsed < Duration::from_millis(800),
        "hedged call took {elapsed:?}"
    );
}

#[tokio::test]
async fn hedging_fatal_status_commits() {
    let json = r#"{"methodConfig": [{"name": [{}],
        "hedgingPolicy": {"maxAttempts": 3, "hedgingDelay": "0.01s",
        "nonFatalStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) =
        channel_with(Scripted::new(vec![Step::Fail(Code::Internal)]), json).await;
    let err = say_hello(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert_eq!(service.calls(), 1);
}

#[tokio::test]
async fn hedging_returns_last_nonfatal_when_exhausted() {
    let json = r#"{"methodConfig": [{"name": [{}],
        "hedgingPolicy": {"maxAttempts": 2, "hedgingDelay": "0.01s",
        "nonFatalStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) =
        channel_with(Scripted::new(vec![Step::Fail(Code::Unavailable)]), json).await;
    let err = say_hello(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(service.calls(), 2);
}

#[tokio::test]
async fn method_config_timeout_applies_without_request_overlay() {
    let json = r#"{"methodConfig": [{"name": [{}], "timeout": "0.05s"}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::SleepOk(Duration::from_secs(5), "slow")]),
        json,
    )
    .await;
    let err = say_hello(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::DeadlineExceeded);
    assert_eq!(service.calls(), 1);
}

#[tokio::test]
async fn the_shorter_of_request_and_method_timeouts_applies() {
    for (method, own) in [("0.05s", 60_000), ("60s", 50)] {
        let json = format!(r#"{{"methodConfig": [{{"name": [{{}}], "timeout": "{method}"}}]}}"#);
        let slow = Step::SleepOk(Duration::from_secs(5), "slow");
        let (_service, channel, _guard) = channel_with(Scripted::new(vec![slow]), &json).await;
        let mut request = Request::new(HelloRequest::new());
        request.set_timeout(Duration::from_millis(own));
        let call = pbrs_grpc::GreeterClient::new(channel).say_hello(request);
        let err = tokio::time::timeout(Duration::from_secs(4), call)
            .await
            .expect("the shorter timeout applies")
            .unwrap_err();
        assert_eq!(err.code(), Code::DeadlineExceeded);
    }
}

#[tokio::test]
async fn per_attempt_timeout_retries_without_listing_deadline() {
    let json = r#"{"methodConfig": [{"name": [{}], "timeout": "10s",
        "retryPolicy": {"maxAttempts": 3,
        "initialBackoff": "0.005s", "maxBackoff": "0.01s",
        "backoffMultiplier": 1.0, "perAttemptRecvTimeout": "0.05s",
        "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(5), "slow"),
            Step::Ok("second"),
        ]),
        json,
    )
    .await;
    let reply = say_hello(&channel).await.unwrap();
    assert_eq!(name_of(reply.get_ref()), "second");
    assert_eq!(service.calls(), 2);
}

#[tokio::test]
async fn receive_timeout_only_retries_slow_attempts_but_keeps_prompt_errors() {
    let json = r#"{"methodConfig": [{"name": [{}], "timeout": "10s",
        "retryPolicy": {"maxAttempts": 2,
        "initialBackoff": "0.005s", "maxBackoff": "0.01s",
        "backoffMultiplier": 1.0, "perAttemptRecvTimeout": "0.1s",
        "retryableStatusCodes": []}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(5), "slow"),
            Step::Ok("second"),
            Step::Fail(Code::Unavailable),
        ]),
        json,
    )
    .await;
    assert_eq!(
        name_of(say_hello(&channel).await.unwrap().get_ref()),
        "second"
    );
    assert_eq!(service.calls(), 2);
    assert_eq!(
        say_hello(&channel).await.unwrap_err().code(),
        Code::Unavailable
    );
    assert_eq!(service.calls(), 3);
    assert_eq!(channel.retry_stats().policy_retries, 1);
    assert_eq!(channel.retry_stats().per_attempt_timeouts, 1);
}

async fn prompt_peer_deadline(listed: bool) {
    struct Cancellations(Arc<AtomicUsize>);

    impl pbrs_grpc::LifecycleObserver for Cancellations {
        fn on_cancellation(&self, _: &pbrs_grpc::CancellationEvent<'_>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let codes = if listed {
        vec!["DEADLINE_EXCEEDED"]
    } else {
        vec![]
    };
    let config = serde_json::json!({"methodConfig":[{"name":[{}],"retryPolicy":{
        "maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
        "backoffMultiplier":1,"perAttemptRecvTimeout":"30s",
        "retryableStatusCodes":codes}}]})
    .to_string();
    let service = Scripted::new(vec![
        Step::Fail(Code::DeadlineExceeded),
        Step::Ok("retried"),
    ])
    .with_streams(vec![
        StreamStep::Fail(Code::DeadlineExceeded),
        StreamStep::Messages(&["retried"]),
    ]);
    let (service, channel, _guard) = channel_with(service, &config).await;
    let cancellations = Arc::new(AtomicUsize::new(0));
    let channel = channel.observer(Cancellations(cancellations.clone()));

    let unary = say_hello(&channel).await;
    let stream = collect_stream(&channel).await;
    let attempts = if listed { 2 } else { 1 };
    assert_eq!(
        (service.calls(), service.stream_calls()),
        (attempts, attempts)
    );
    if listed {
        assert_eq!(name_of(unary.unwrap().get_ref()), "retried");
        assert_eq!(stream.unwrap(), ["retried"]);
    } else {
        for status in [unary.unwrap_err(), stream.unwrap_err()] {
            assert_eq!(status.code(), Code::DeadlineExceeded);
            assert_eq!(status.message(), "scripted");
        }
    }
    let stats = channel.retry_stats();
    assert_eq!(stats.policy_retries, if listed { 2 } else { 0 });
    assert_eq!(stats.per_attempt_timeouts, 0);
    assert_eq!(stats.exhausted, 0);
    assert_eq!(cancellations.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn timeout_only_policy_preserves_prompt_peer_deadline() {
    prompt_peer_deadline(false).await;
}

#[tokio::test]
async fn explicitly_retryable_peer_deadline_is_a_status_retry() {
    prompt_peer_deadline(true).await;
}

#[tokio::test]
async fn streaming_retry_recovers_before_headers() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::Ok("unused")]).with_streams(vec![
            StreamStep::Fail(Code::Unavailable),
            StreamStep::Fail(Code::Unavailable),
            StreamStep::Messages(&["a", "b"]),
        ]),
        json,
    )
    .await;
    let messages = collect_stream(&channel).await.unwrap();
    assert_eq!(messages, vec!["a".to_string(), "b".to_string()]);
    assert_eq!(service.stream_calls(), 3);
}

#[tokio::test]
async fn streaming_retry_exhausts_attempts() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::Ok("unused")])
            .with_streams(vec![StreamStep::Fail(Code::Unavailable)]),
        json,
    )
    .await;
    let err = collect_stream(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(service.stream_calls(), 3);
}

#[tokio::test]
async fn streaming_never_retries_after_first_message() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::Ok("unused")])
            .with_streams(vec![StreamStep::FailAfter(&["first"], Code::Unavailable)]),
        json,
    )
    .await;
    let mut stream = tokio::time::timeout(
        CALL_BUDGET,
        channel.server_streaming(SERVER_HELLO, Request::new(req("ada"))),
    )
    .await
    .expect("stream headers hung")
    .unwrap()
    .into_inner();
    let first = tokio::time::timeout(CALL_BUDGET, stream.message())
        .await
        .expect("first message hung")
        .unwrap()
        .unwrap();
    assert_eq!(name_of(&first), "first");
    let err = tokio::time::timeout(CALL_BUDGET, stream.message())
        .await
        .expect("terminal status hung")
        .unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(service.stream_calls(), 1);
}

#[tokio::test]
async fn streaming_non_retryable_code_fails_fast() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 4, "initialBackoff": "0.01s", "maxBackoff": "0.05s",
        "backoffMultiplier": 2.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::Ok("unused")])
            .with_streams(vec![StreamStep::Fail(Code::Internal)]),
        json,
    )
    .await;
    let err = collect_stream(&channel).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert_eq!(service.stream_calls(), 1);
}

#[tokio::test]
async fn streaming_per_attempt_timeout_retries_slow_headers() {
    let json = r#"{"methodConfig": [{"name": [{}], "timeout": "10s",
        "retryPolicy": {"maxAttempts": 3,
        "initialBackoff": "0.005s", "maxBackoff": "0.01s",
        "backoffMultiplier": 1.0, "perAttemptRecvTimeout": "0.05s",
        "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![Step::Ok("unused")]).with_streams(vec![
            StreamStep::SleepFail(Duration::from_secs(5), Code::Unavailable),
            StreamStep::Messages(&["second"]),
        ]),
        json,
    )
    .await;
    let messages = collect_stream(&channel).await.unwrap();
    assert_eq!(messages, vec!["second".to_string()]);
    assert_eq!(service.stream_calls(), 2);
    assert_eq!(channel.retry_stats().per_attempt_timeouts, 1);
}

#[tokio::test]
async fn retry_stats_count_dispatched_policy_attempts() {
    let json = r#"{"methodConfig": [{"name": [{}], "retryPolicy": {
        "maxAttempts": 3, "initialBackoff": "0.005s", "maxBackoff": "0.01s",
        "backoffMultiplier": 1.0, "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::Fail(Code::Unavailable),
            Step::Fail(Code::Unavailable),
            Step::Ok("recovered"),
            Step::Fail(Code::Unavailable),
            Step::Fail(Code::Unavailable),
            Step::Fail(Code::Unavailable),
        ]),
        json,
    )
    .await;
    say_hello(&channel).await.unwrap();
    say_hello(&channel).await.unwrap_err();
    assert_eq!(service.calls(), 6);
    let stats = channel.retry_stats();
    assert_eq!(stats.calls, 2);
    assert_eq!(stats.policy_retries, 4);
    assert_eq!(stats.exhausted, 1);
    assert_eq!(stats.committed_ok, 1);
    assert_eq!(stats.committed_err, 1);
    assert_eq!(stats.transparent_retries, 0);
    assert_eq!(stats.throttled, 0);
}

#[tokio::test]
async fn retry_stats_count_hedged_sends() {
    let json = r#"{"methodConfig": [{"name": [{}],
        "hedgingPolicy": {"maxAttempts": 3, "hedgingDelay": "0.05s",
        "nonFatalStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (_service, channel, _guard) = channel_with(
        Scripted::new(vec![
            Step::SleepOk(Duration::from_secs(1), "slow"),
            Step::Ok("hedged"),
        ]),
        json,
    )
    .await;
    say_hello(&channel).await.unwrap();
    let stats = channel.retry_stats();
    assert_eq!(stats.calls, 1);
    assert_eq!(stats.hedged_sends, 1);
    assert_eq!(stats.committed_ok, 1);
    assert_eq!(stats.committed_err, 0);
}

#[tokio::test]
async fn invalid_service_config_leaves_channel_unchanged() {
    let (addr, _guard) = serve(
        Scripted::new(vec![Step::Ok("fine")]),
        ServerConfig::default(),
    )
    .await
    .unwrap();
    let channel = Channel::connect(addr).await.unwrap();
    let err = channel
        .clone()
        .service_config(r#"{"methodConfig": [{"name": [{"method": "X"}]}]}"#)
        .unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    let err = channel.clone().service_config("not json").unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    assert!(channel.service_config_doc().is_none());
}

#[tokio::test]
async fn hedge_commits_on_initial_headers_and_cancels_in_flight_sibling() {
    let json = r#"{"methodConfig": [{"name": [{}],
        "hedgingPolicy": {"maxAttempts": 3, "hedgingDelay": "0.02s",
        "nonFatalStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (reset1_tx, reset1_rx) = tokio::sync::oneshot::channel();

    let server = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.expect("handshake");

        // Attempt 1 arrives and stays open without sending response headers.
        let (req1, mut respond1) = conn
            .accept()
            .await
            .expect("attempt 1")
            .expect("attempt 1 headers");
        assert_previous_attempts(req1.headers(), None);
        let mut body1 = req1.into_body();
        while let Some(chunk) = body1.data().await {
            let _ = chunk.expect("attempt 1 body");
        }
        drop(tokio::spawn(async move {
            let reason = std::future::poll_fn(|cx| respond1.poll_reset(cx)).await;
            let _ = reset1_tx.send(reason.expect("attempt 1 reset"));
        }));

        // Attempt 2 arrives after hedgingDelay and sends initial 200 OK headers
        // (without END_STREAM), committing Attempt 2 per gRFC A6.
        let (req2, mut respond2) = conn
            .accept()
            .await
            .expect("attempt 2")
            .expect("attempt 2 headers");
        assert_previous_attempts(req2.headers(), Some(1));
        let mut body2 = req2.into_body();
        while let Some(chunk) = body2.data().await {
            let _ = chunk.expect("attempt 2 body");
        }
        let head = http::Response::builder()
            .status(http::StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/grpc")
            .body(())
            .expect("response head");
        let mut send2 = respond2
            .send_response(head, false)
            .expect("send initial headers");

        // Attempt 1 must receive RST_STREAM(CANCEL) before Attempt 2 finishes
        // its body, and Attempt 3 must never be dispatched.
        let reset_reason = tokio::select! {
            res = reset1_rx => res.expect("reset oneshot"),
            accepted = conn.accept() => panic!("unexpected attempt 3 before reset: {accepted:?}"),
        };
        assert_eq!(reset_reason, h2::Reason::CANCEL);

        let third = tokio::time::timeout(Duration::from_millis(80), conn.accept()).await;
        assert!(
            third.is_err(),
            "committed initial headers must suppress scheduled hedge 3"
        );

        // Even though UNAVAILABLE (14) is in nonFatalStatusCodes, Attempt 2 was
        // already committed by its initial headers so its trailing status is final.
        let mut trailers = http::HeaderMap::new();
        trailers.insert("grpc-status", http::HeaderValue::from_static("14"));
        trailers.insert(
            "grpc-message",
            http::HeaderValue::from_static("committed-attempt-2"),
        );
        send2.send_trailers(trailers).expect("send trailers");

        while let Some(result) = conn.accept().await {
            let _ = result;
        }
    });

    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("channel")
        .service_config(json)
        .expect("service config");
    let status = tokio::time::timeout(CALL_BUDGET, say_hello(&channel))
        .await
        .expect("call completed")
        .expect_err("committed attempt 2 failed with trailers");
    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(status.message(), "committed-attempt-2");

    let stats = channel.retry_stats();
    assert_eq!(stats.calls, 1);
    assert_eq!(stats.hedged_sends, 1);
    assert_eq!(stats.committed_err, 1);
    server.abort();
}

#[tokio::test]
async fn hedge_committed_winner_is_not_preempted_by_late_sibling_fatal_error() {
    use pbrs::Serialize;
    use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, LogRecord, Sink};

    #[derive(Debug)]
    struct HeaderSignal {
        header_seen: tokio::sync::Notify,
    }

    impl Sink for HeaderSignal {
        fn emit(&self, record: &LogRecord) {
            if record.entry.event == EventType::ServerHeader {
                self.header_seen.notify_waiters();
            }
        }
    }

    let json = r#"{"methodConfig": [{"name": [{}],
        "hedgingPolicy": {"maxAttempts": 2, "hedgingDelay": "0.01s",
        "nonFatalStatusCodes": ["UNAVAILABLE"]}}]}"#;
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let signal = Arc::new(HeaderSignal {
        header_seen: tokio::sync::Notify::new(),
    });
    let signal_for_server = Arc::clone(&signal);

    let server = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.expect("handshake");

        let (req1, mut respond1) = conn
            .accept()
            .await
            .expect("attempt 1")
            .expect("attempt 1 headers");
        let mut body1 = req1.into_body();
        while let Some(chunk) = body1.data().await {
            let _ = chunk.expect("attempt 1 body");
        }

        let (req2, mut respond2) = conn
            .accept()
            .await
            .expect("attempt 2")
            .expect("attempt 2 headers");
        let mut body2 = req2.into_body();
        while let Some(chunk) = body2.data().await {
            let _ = chunk.expect("attempt 2 body");
        }

        let notified = signal_for_server.header_seen.notified();
        let head2 = http::Response::builder()
            .status(http::StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/grpc")
            .body(())
            .expect("head2");
        let mut send2 = respond2.send_response(head2, false).expect("send head2");

        // Drive connection until client processes Attempt 2's initial headers.
        tokio::pin!(notified);
        loop {
            tokio::select! {
                () = &mut notified => break,
                accepted = conn.accept() => assert!(accepted.is_none()),
            }
        }

        // If Attempt 1's stream hasn't processed reset yet on the server side,
        // try sending a fatal INTERNAL (13) trailers-only response before Attempt 2
        // sends its reply frame. Attempt 2 must still win.
        let fatal1 = http::Response::builder()
            .status(http::StatusCode::OK)
            .header(http::header::CONTENT_TYPE, "application/grpc")
            .header("grpc-status", "13")
            .header("grpc-message", "late-loser-fatal")
            .body(())
            .expect("fatal1");
        let _ = respond1.send_response(fatal1, true);

        let mut reply = HelloReply::new();
        reply.set_message("winner");
        let payload = reply.serialize().expect("encode reply");
        let frame = pbrs_grpc::codec::encode(&payload, false).expect("frame");
        send2.send_data(frame, false).expect("send reply frame");
        let mut trailers = http::HeaderMap::new();
        trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
        send2.send_trailers(trailers).expect("send trailers");

        while let Some(result) = conn.accept().await {
            let _ = result;
        }
    });

    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), signal);
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("channel")
        .binary_logger(logger)
        .service_config(json)
        .expect("service config");
    let reply = tokio::time::timeout(CALL_BUDGET, say_hello(&channel))
        .await
        .expect("call completed")
        .expect("winner succeeded");
    assert_eq!(name_of(reply.get_ref()), "winner");
    server.abort();
}
