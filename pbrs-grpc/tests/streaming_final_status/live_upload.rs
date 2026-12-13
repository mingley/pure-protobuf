//! Cancel in a response decoder while an HTTP/2 upload still needs credit.
use super::*;
use pbrs_grpc::StreamSender;

const UPLOAD_BYTES: usize = 128 * 1024;

pub(super) async fn reply(
    request: http::Request<h2::RecvStream>,
    mut respond: h2::server::SendResponse<Bytes>,
    reply: Reply,
    state: &Observed,
) {
    assert!(!request.headers().contains_key("grpc-previous-rpc-attempts"));
    let mut recv = request.into_body();
    let chunk = recv.data().await.expect("upload body").expect("first DATA");
    assert!(!chunk.is_empty() && chunk.len() < UPLOAD_BYTES);
    assert!(!recv.is_end_stream());
    // Withhold receive credit for the partial request and leave response trailers open.
    state.waiting_headers.notify_one();
    state.release_headers.notified().await;
    let headers = HttpResponse::builder()
        .header("content-type", "application/grpc")
        .body(())
        .expect("response headers");
    let mut send = respond.send_response(headers, false).expect("headers");
    for chunk in reply.chunks {
        send.send_data(chunk, false).expect("reply DATA");
    }
    state.responses.fetch_add(1, Ordering::SeqCst);
    let reset = std::future::poll_fn(|cx| send.poll_reset(cx))
        .await
        .expect("client reset");
    assert_eq!(reset, h2::Reason::CANCEL);
    state.reset_after_reply.notify_one();
}

async fn blocked_writer(sender: &StreamSender<HelloRequest>, state: &Observed) {
    let mut large = HelloRequest::new();
    large.set_name("x".repeat(UPLOAD_BYTES));
    sender.send(large).await.expect("start upload");
    state.waiting_headers.notified().await;
    sender
        .send(request())
        .await
        .expect("fill the one-slot queue");
    let mut blocked = std::pin::pin!(sender.send(request()));
    assert!(futures_util::poll!(&mut blocked).is_pending());
    state.release_headers.notify_one();
    let status = blocked.await.expect_err("blocked writer must wake");
    assert_eq!(status.code(), Code::Cancelled);
    sender.closed().await;
    state.reset_after_reply.notified().await;
}

async fn read_while_blocked<T: std::fmt::Debug>(
    channel: &Channel,
    peer: &Peer,
    sender: StreamSender<HelloRequest>,
    handle: pbrs_grpc::CallHandle,
    read: impl Future<Output = Result<T, Status>>,
    foreign: Status,
    action: DecoderAction,
) {
    let observer = handle.clone();
    let at_decode = sender.clone();
    let budget = channel.byte_budget_tracker().clone();
    let decode = move || {
        assert!(!at_decode.is_closed());
        assert!(budget.allocated() > 0);
        assert!(budget.active_byte_permit_tokens() > 0);
        assert!(!handle.is_cancelled());
        action.decode(&handle, &foreign)
    };
    let read = DECODE_REPLY.scope(Box::new(decode), read);
    let (result, ()) = tokio::join!(read, blocked_writer(&sender, &peer.observed));
    let status = result.expect_err("decoder failed or cancelled");
    if matches!(action, DecoderAction::ForwardError) {
        assert!(!observer.is_cancelled());
        assert_eq!(status.code(), Code::InvalidArgument);
        assert_eq!(
            status.retry_pushback(),
            Some(pbrs_grpc::Pushback::DoNotRetry)
        );
    } else {
        assert!(observer.is_cancelled());
        assert_eq!(status.code(), Code::Cancelled, "{action:?}");
        assert_eq!(status.retry_pushback(), None);
    }
    assert!(sender.is_closed());
    while !channel.is_byte_budget_quiescent()
        || channel.byte_budget_tracker().active_byte_permit_tokens() != 0
    {
        tokio::task::yield_now().await;
    }
}

async fn run_upload(
    channel: &Channel,
    peer: &Peer,
    path: &'static str,
    foreign: Status,
    action: DecoderAction,
) {
    if path == CLIENT_STREAM {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, CodecReply>(path, Request::new(()));
        let handle = call.handle();
        read_while_blocked(channel, peer, sender, handle, call, foreign, action).await;
    } else {
        let (sender, call) = channel.bidi::<HelloRequest, CodecReply>(path, Request::new(()));
        let handle = call.handle();
        let mut replies = None;
        let read = async {
            let stream = call.await.expect("bidi headers").into_inner();
            replies.insert(stream).message().await
        };
        read_while_blocked(channel, peer, sender, handle, read, foreign, action).await;
        // Keep the response alive until reset and sender closure are observed.
        let mut stream = replies.expect("live response");
        assert!(stream.message().await.expect("fused read").is_none());
    }
}

async fn exercise(path: &'static str, scope: RetryScope) {
    let foreign = foreign_refusal().await;
    for at_threshold in [false, true] {
        for bytes in [REPLY, SECOND] {
            for action in [
                DecoderAction::ForwardError,
                DecoderAction::CancelThenForwardError,
                DecoderAction::CancelThenSucceed,
            ] {
                let target = Reply {
                    chunks: vec![Bytes::from_static(bytes)],
                    terminal: Terminal::ReplyDuringUpload,
                    ..Reply::ok(path)
                };
                let (channel, peer) = budget_peer(target, at_threshold, scope).await;
                let channel = channel
                    .stream_buffer(1)
                    .max_send_buffer_size(1024)
                    .max_concurrent_rpcs(1)
                    .byte_budget(256 * 1024);
                let before = channel.retry_stats();
                bounded(run_upload(&channel, &peer, path, foreign.clone(), action)).await;
                // Only policy-enabled uploads enter the retry executor.
                let after = channel.retry_stats();
                assert_eq!(
                    after.calls,
                    before.calls + u64::from(matches!(scope, RetryScope::All))
                );
                assert_eq!(after.policy_retries, before.policy_retries);
                assert_eq!(after.pushback_refusals, before.pushback_refusals);
                assert_upload_probe(&channel, &peer, at_threshold, !at_threshold).await;
                let attempts = if at_threshold { 4 } else { 3 };
                peer.finish_counts(attempts, attempts - 1).await;
            }
        }
    }
}

#[tokio::test]
async fn client_streaming_direct() {
    exercise(CLIENT_STREAM, RetryScope::ProbeOnly).await;
}

#[tokio::test]
async fn client_streaming_with_retry_policy() {
    exercise(CLIENT_STREAM, RetryScope::All).await;
}

#[tokio::test]
async fn bidi_direct() {
    exercise(BIDI, RetryScope::ProbeOnly).await;
}

#[tokio::test]
async fn bidi_with_retry_policy() {
    exercise(BIDI, RetryScope::All).await;
}
