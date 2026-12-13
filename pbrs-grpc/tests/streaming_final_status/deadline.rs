//! A completed response is different from a message with an unread OK trailer.
use super::*;
use pbrs_grpc::{Call, CodecMessage, Metadata};

const TIMEOUT: Duration = Duration::from_secs(3);
const LATE: Duration = Duration::from_secs(4);

fn response_call<T: CodecMessage + Send + 'static>(
    channel: &Channel,
    path: &'static str,
) -> Call<Response<Streaming<T>>> {
    if path == SERVER_STREAM {
        channel.server_streaming(path, Request::new(request()))
    } else {
        let (sender, call) = channel.bidi::<HelloRequest, T>(path, Request::new(()));
        sender.close();
        call
    }
}

async fn open<T: CodecMessage + Send + 'static>(
    channel: &Channel,
    path: &'static str,
) -> Streaming<T> {
    bounded(response_call(channel, path))
        .await
        .expect("response headers")
        .into_inner()
}

fn check_metadata(trailers: &Metadata) {
    assert_eq!(trailers.get("x-terminal"), Some("kept"));
    assert_eq!(
        trailers.get_bin("x-terminal-bin").as_deref(),
        Some([0, 1, 255].as_slice())
    );
}

// (Start at half, credit per success, should the probe retry?)
// At two tokens a single +1 credit leaves three. The probe's first
// failure should stop it at two. A second credit would let it retry.
const SUCCESS_BUDGETS: [(bool, u32, bool); 3] =
    [(false, 4, true), (true, 4, true), (true, 1, false)];

async fn completed_stream(path: &'static str, drain: bool) {
    for scope in [RetryScope::All, RetryScope::ProbeOnly] {
        for (at_threshold, credit, retries) in SUCCESS_BUDGETS {
            let (channel, peer) =
                budget_peer_with_credit(Reply::ok(path), at_threshold, scope, credit).await;
            let channel = channel.timeout(TIMEOUT);
            let mut replies = open::<HelloReply>(&channel, path).await;
            if drain {
                check_metadata(&bounded(replies.trailers()).await.expect("drain to OK"));
            } else {
                let reply = bounded(replies.message())
                    .await
                    .expect("read")
                    .expect("reply");
                assert_reply(reply, "reply");
                assert!(
                    bounded(replies.message())
                        .await
                        .expect("clean end")
                        .is_none()
                );
            }

            tokio::time::advance(LATE).await;
            for _ in 0..2 {
                check_metadata(
                    &bounded(replies.trailers())
                        .await
                        .expect("completed trailers"),
                );
                assert!(bounded(replies.message()).await.expect("fused").is_none());
            }
            check_probe(&channel, peer, at_threshold, retries).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn after_server_streaming_eof() {
    completed_stream(SERVER_STREAM, false).await;
}

#[tokio::test(start_paused = true)]
async fn after_bidi_eof() {
    completed_stream(BIDI, false).await;
}

#[tokio::test(start_paused = true)]
async fn after_server_streaming_trailers() {
    completed_stream(SERVER_STREAM, true).await;
}

#[tokio::test(start_paused = true)]
async fn after_bidi_trailers() {
    completed_stream(BIDI, true).await;
}

async fn check_probe(channel: &Channel, peer: Peer, at_threshold: bool, retries: bool) {
    assert_upload_probe(channel, &peer, at_threshold, retries).await;
    peer.finish(2 * usize::from(at_threshold) + 2 + usize::from(retries))
        .await;
}

pub(super) fn advance_without_yield(elapsed: Duration) {
    // The first poll advances paused time without giving the timer driver a turn.
    let mut advance = std::pin::pin!(tokio::time::advance(elapsed));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let _advanced = advance.as_mut().poll(&mut cx);
}

async fn decode(path: &'static str, channel: &Channel, read_trailers: bool) -> Result<(), Status> {
    if path == UNARY || path == CLIENT_STREAM {
        let call = if path == UNARY {
            channel.unary::<HelloRequest, CodecReply>(path, Request::new(request()))
        } else {
            let (sender, call) =
                channel.client_streaming::<HelloRequest, CodecReply>(path, Request::new(()));
            sender.close();
            call
        };
        check_metadata(call.await?.trailers());
    } else {
        let mut replies = open::<CodecReply>(channel, path).await;
        replies
            .message()
            .await
            .expect("first read")
            .expect("decoded reply");
        if read_trailers {
            check_metadata(&replies.trailers().await?);
        } else {
            assert!(replies.message().await?.is_none());
        }
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn expiry_during_a_successful_decode() {
    for (path, read_trailers) in [
        (UNARY, false),
        (CLIENT_STREAM, false),
        (SERVER_STREAM, false),
        (SERVER_STREAM, true),
        (BIDI, false),
        (BIDI, true),
    ] {
        for elapsed in [Duration::from_secs(1), LATE] {
            let expired = elapsed >= TIMEOUT && matches!(path, SERVER_STREAM | BIDI);
            for at_threshold in [false, true] {
                for bytes in [REPLY, SECOND] {
                    let target = Reply {
                        chunks: vec![Bytes::from_static(bytes)],
                        ..Reply::ok(path)
                    };
                    let (channel, peer) = upload_budget_peer(target, at_threshold).await;
                    let channel = channel.timeout(TIMEOUT);
                    let start = tokio::time::Instant::now();
                    let decoder = move || {
                        advance_without_yield(elapsed);
                        Ok(CodecReply)
                    };
                    let result = DECODE_REPLY
                        .scope(
                            Box::new(decoder),
                            bounded(decode(path, &channel, read_trailers)),
                        )
                        .await;
                    assert_eq!(start.elapsed(), elapsed);
                    assert_eq!(
                        result.err().map(|s| s.code()),
                        expired.then_some(Code::DeadlineExceeded),
                        "{path}"
                    );
                    check_probe(&channel, peer, at_threshold, !expired || !at_threshold).await;
                }
            }
        }
    }
}

fn empty_reply(path: &'static str) -> Reply {
    Reply {
        terminal: Terminal::HeadersOnlyOk,
        ..Reply::ok(path)
    }
}

async fn check_empty(path: &'static str, trailers_first: bool) {
    for scope in [RetryScope::All, RetryScope::ProbeOnly] {
        for (at_threshold, credit, retries) in SUCCESS_BUDGETS {
            for elapsed in [Duration::from_secs(1), LATE] {
                let (channel, peer) =
                    budget_peer_with_credit(empty_reply(path), at_threshold, scope, credit).await;
                let channel = channel.timeout(TIMEOUT);
                let start = tokio::time::Instant::now();
                let response = bounded(response_call::<HelloReply>(&channel, path))
                    .await
                    .expect("final OK");
                assert_eq!(response.metadata().get("x-initial"), Some("kept"));
                let mut stream = response.into_inner();
                tokio::time::advance(elapsed).await;
                assert_eq!(start.elapsed(), elapsed);
                if trailers_first {
                    assert!(
                        bounded(stream.trailers())
                            .await
                            .expect("validated OK")
                            .is_empty()
                    );
                }
                assert!(
                    bounded(stream.message())
                        .await
                        .expect("validated OK")
                        .is_none()
                );
                assert!(
                    bounded(stream.trailers())
                        .await
                        .expect("empty trailers")
                        .is_empty()
                );
                assert!(bounded(stream.message()).await.expect("fused").is_none());
                check_probe(&channel, peer, at_threshold, retries).await;
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn empty_server_stream_message() {
    check_empty(SERVER_STREAM, false).await;
}

#[tokio::test(start_paused = true)]
async fn empty_server_stream_trailers() {
    check_empty(SERVER_STREAM, true).await;
}

#[tokio::test(start_paused = true)]
async fn empty_bidi_message() {
    check_empty(BIDI, false).await;
}

#[tokio::test(start_paused = true)]
async fn empty_bidi_trailers() {
    check_empty(BIDI, true).await;
}

#[tokio::test(start_paused = true)]
async fn empty_stream_respects_explicit_cancel_before_first_read() {
    for path in [SERVER_STREAM, BIDI] {
        for (after, expected) in [
            (Duration::ZERO, Code::Cancelled),
            (LATE, Code::DeadlineExceeded),
        ] {
            let (channel, peer) = Peer::start(vec![empty_reply(path)]).await;
            let channel = channel.timeout(TIMEOUT);
            let call = response_call::<HelloReply>(&channel, path);
            let handle = call.handle();
            let mut stream = bounded(call).await.expect("final OK").into_inner();
            tokio::time::advance(after).await;
            handle.cancel();
            assert_eq!(
                bounded(stream.message())
                    .await
                    .expect_err("caller cancelled")
                    .code(),
                expected
            );
            peer.finish(1).await;
        }
    }
}

pub(super) async fn empty_during_upload(
    mut recv: h2::RecvStream,
    mut respond: h2::server::SendResponse<Bytes>,
    state: &Observed,
) {
    let data = recv.data().await.expect("request").expect("DATA");
    assert!(!data.is_empty() && !recv.is_end_stream());
    let headers = HttpResponse::builder()
        .header("content-type", "application/grpc")
        .header("grpc-status", "0")
        .body(())
        .expect("headers");
    respond
        .send_response(headers, true)
        .expect("trailers-only OK");
    state.responses.fetch_add(1, Ordering::SeqCst);
    let reset = recv
        .data()
        .await
        .expect("upload reset")
        .expect_err("cancel");
    assert_eq!(reset.reason(), Some(h2::Reason::CANCEL));
    state.reset_after_reply.notify_one();
}

#[tokio::test(start_paused = true)]
async fn empty_bidi_after_the_upload_timer_resets_the_writer() {
    let (channel, peer) = Peer::start(vec![Reply {
        terminal: Terminal::EmptyDuringUpload,
        ..Reply::ok(BIDI)
    }])
    .await;
    let (sender, call) = channel
        .timeout(TIMEOUT)
        .bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    let handle = call.handle();
    bounded(sender.send(request()))
        .await
        .expect("first message");
    let mut stream = bounded(call).await.expect("final OK").into_inner();
    assert!(!sender.is_closed());
    tokio::time::advance(LATE).await;
    bounded(sender.closed()).await;
    bounded(peer.observed.reset_after_reply.notified()).await;
    assert!(!handle.is_cancelled());
    assert!(
        bounded(stream.message())
            .await
            .expect("validated OK")
            .is_none()
    );
    peer.finish_counts(1, 0).await;
}

#[tokio::test(start_paused = true)]
async fn empty_stream_requires_a_response_before_expiry() {
    for path in [SERVER_STREAM, BIDI] {
        let (channel, peer) = Peer::start(vec![Reply {
            terminal: Terminal::HeldOk,
            ..Reply::ok(path)
        }])
        .await;
        let channel = channel.timeout(TIMEOUT);
        let call = response_call::<HelloReply>(&channel, path);
        let err = bounded(call).await.expect_err("no headers");
        assert_eq!(err.code(), Code::DeadlineExceeded);
        bounded(peer.observed.cancelled_before_headers.notified()).await;
        assert_eq!(peer.observed.responses.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn empty_stream_expiry_before_selecting_queued_headers() {
    for path in [SERVER_STREAM, BIDI] {
        let (channel, peer) = Peer::start(vec![empty_reply(path), Reply::ok(UNARY)]).await;
        let channel = channel.timeout(TIMEOUT);
        let start = tokio::time::Instant::now();
        let mut call = std::pin::pin!(response_call::<HelloReply>(&channel, path));
        assert!(futures_util::poll!(&mut call).is_pending());
        bounded(peer.observed.response_queued.notified()).await;
        // Let the connection process a later response, without polling the first call.
        bounded(unary_call(&channel, UNARY))
            .await
            .expect("second call");
        assert_eq!(start.elapsed(), Duration::ZERO);
        advance_without_yield(LATE);
        let result = bounded(call).await;
        assert_eq!(
            result.err().map(|s| s.code()),
            Some(Code::DeadlineExceeded),
            "{path}"
        );
        peer.finish(2).await;
    }
}

#[tokio::test(start_paused = true)]
async fn empty_stream_rules_do_not_cover_an_unread_body() {
    for path in [SERVER_STREAM, BIDI] {
        for non_200_initial_ok in [false, true] {
            let target = Reply {
                non_200_initial_ok,
                ..Reply::ok(path)
            };
            let (channel, peer) = upload_budget_peer(target, true).await;
            let channel = channel.timeout(TIMEOUT);
            let mut replies = open::<HelloReply>(&channel, path).await;
            tokio::time::advance(LATE).await;
            let status = bounded(replies.message()).await.expect_err("unread reply");
            assert_eq!(status.code(), Code::DeadlineExceeded);
            check_probe(&channel, peer, true, false).await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn empty_stream_expiry_while_logging_selected_ok() {
    #[derive(Debug)]
    struct SlowSink;

    impl pbrs_grpc::binlog::Sink for SlowSink {
        fn emit(&self, record: &pbrs_grpc::binlog::LogRecord) {
            if record.entry.event == EventType::ServerTrailer {
                advance_without_yield(LATE);
            }
        }
    }

    for path in [SERVER_STREAM, BIDI] {
        let (channel, peer) = Peer::start(vec![empty_reply(path)]).await;
        let logger = BinaryLogger::new(
            BinaryLogFilter::parse("*").expect("filter"),
            Arc::new(SlowSink),
        );
        let channel = channel.timeout(TIMEOUT).binary_logger(logger);
        let start = tokio::time::Instant::now();
        let mut stream = open::<HelloReply>(&channel, path).await;
        assert_eq!(start.elapsed(), LATE);
        assert!(
            bounded(stream.message())
                .await
                .expect("logged OK")
                .is_none()
        );
        peer.finish(1).await;
    }
}
