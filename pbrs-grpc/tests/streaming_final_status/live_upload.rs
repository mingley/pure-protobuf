//! Keep an HTTP/2 upload open through a response callback or decoder.
use super::*;
use pbrs_grpc::StreamSender;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};

const UPLOAD_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrailerOrder {
    BeforeRead,
    DuringLog,
    InFlight,
    AfterReset,
}

#[derive(Default)]
pub(super) struct QueuedTrailers {
    pub(super) release: Notify,
    pub(super) in_flight: Notify,
    paused: tokio::sync::Mutex<bool>,
    reader: futures_util::task::AtomicWaker,
    stream: std::sync::atomic::AtomicU32,
    written: Notify,
    pub(super) acknowledged: Notify,
}

// Only the in-flight control pauses the client transport. The request
// half must remain writable so CANCEL can still reach the peer.
pub(super) fn gated_client(
    client: DuplexStream,
    state: Arc<Observed>,
) -> impl AsyncRead + AsyncWrite + Unpin {
    struct GatedRead(tokio::io::ReadHalf<DuplexStream>, Arc<Observed>);

    impl AsyncRead for GatedRead {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            let Self(io, state) = self.get_mut();
            // Lock through the nonblocking poll. No already-started read
            // can slip past the pause and consume the final HEADERS.
            let gate = &state.queued;
            gate.reader.register(cx.waker());
            // Only pause and resume contend here. Both lead to a wake
            // after resume has released the lock.
            let Ok(paused) = gate.paused.try_lock() else {
                return Poll::Pending;
            };
            if *paused {
                return Poll::Pending;
            }
            gate.reader.take();
            Pin::new(io).poll_read(cx, buf)
        }
    }

    let (read, write) = tokio::io::split(client);
    tokio::io::join(GatedRead(read, state), write)
}

impl QueuedTrailers {
    async fn pause(&self) {
        *self.paused.lock().await = true;
    }

    async fn resume(&self) {
        *self.paused.lock().await = false;
        self.reader.wake();
    }

    async fn finish(
        &self,
        send: &mut h2::SendStream<Bytes>,
        code: Code,
        order: TrailerOrder,
        mut ping: h2::PingPong,
    ) {
        self.stream
            .store(send.stream_id().as_u32(), Ordering::Release);
        let mut trailers = HeaderMap::new();
        trailers.insert("grpc-status", (code as u32).into());
        trailers.insert("x-source", "peer".parse().expect("marker"));
        if code == Code::InvalidArgument {
            // Match the status and refusal forwarded by the sender on purpose.
            trailers.insert("grpc-retry-pushback-ms", "-1".parse().expect("refusal"));
        }
        match order {
            TrailerOrder::AfterReset => {
                expect_cancel(send).await;
                send.send_trailers(trailers)
                    .expect_err("stream already reset");
                return;
            }
            TrailerOrder::BeforeRead => {}
            TrailerOrder::DuringLog => self.release.notified().await,
            TrailerOrder::InFlight => {
                self.release.notified().await;
                self.pause().await;
            }
        }

        send.send_trailers(trailers).expect("final status");
        // A PING initiated at send_trailers can overtake queued HEADERS.
        // Wait for the actual write before asking the client to acknowledge.
        self.written.notified().await;
        if order == TrailerOrder::InFlight {
            self.in_flight.notify_one();
            expect_cancel(send).await;
            self.resume().await;
        }
        ping.ping(h2::Ping::opaque())
            .await
            .expect("PING acknowledgement");
        if order != TrailerOrder::InFlight {
            self.acknowledged.notify_one();
            expect_cancel(send).await;
        }
    }
}

#[tokio::test]
async fn trailer_witness_can_hold_input_without_blocking_output() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    bounded(async {
        let state = Arc::new(Observed::default());
        let (client, mut peer) = tokio::io::duplex(8);
        let (mut read, mut write) = tokio::io::split(gated_client(client, state.clone()));
        state.queued.pause().await;
        peer.write_u8(1).await.expect("peer wrote");
        let mut incoming = std::pin::pin!(read.read_u8());
        assert!(futures_util::poll!(&mut incoming).is_pending());
        write.write_u8(2).await.expect("client wrote");
        assert_eq!(peer.read_u8().await.expect("outgoing byte"), 2);
        state.queued.resume().await;
        assert_eq!(incoming.await.expect("held byte"), 1);
    })
    .await;
}

pub(super) fn watch_trailers(state: Arc<Observed>) -> impl FnMut(peer_write::Frame) -> bool {
    move |frame| {
        // END_HEADERS and END_STREAM on one HEADERS frame. Seed calls can
        // send trailers-only responses on earlier streams.
        if frame.kind == 1
            && frame.flags & 5 == 5
            && frame.stream == state.queued.stream.load(Ordering::Acquire)
        {
            state.queued.written.notify_one();
            return true;
        }
        false
    }
}

#[tokio::test]
async fn trailer_witness_waits_for_the_complete_target_frame() {
    use tokio::io::AsyncWriteExt;

    let state = Arc::new(Observed::default());
    state.queued.stream.store(5, Ordering::Release);
    let (server, _client) = tokio::io::duplex(128);
    let mut peer = peer_write::PeerWriteWitness::new(server, Some(watch_trailers(state.clone())));
    let mut written = std::pin::pin!(state.queued.written.notified());
    // A seed call's final HEADERS, the target's initial HEADERS, and then
    // the target's final frame split across both its header and payload.
    for part in [
        &[
            0, 0, 0, 1, 5, 0, 0, 0, 1, 0, 0, 0, 1, 4, 0, 0, 0, 5, 0, 0, 2, 1, 5,
        ][..],
        &[0, 0, 0, 5, 0x80],
    ] {
        peer.write_all(part).await.expect("partial frames");
        assert!(futures_util::poll!(&mut written).is_pending());
    }
    peer.write_all(&[0x81]).await.expect("last payload byte");
    bounded(written).await;
}

pub(super) async fn reply(
    request: http::Request<h2::RecvStream>,
    mut respond: h2::server::SendResponse<Bytes>,
    reply: Reply,
    state: &Observed,
    ping: Option<h2::PingPong>,
) {
    assert!(!request.headers().contains_key("grpc-previous-rpc-attempts"));
    let mut recv = request.into_body();
    let chunk = recv.data().await.expect("upload body").expect("first DATA");
    assert!(!chunk.is_empty() && chunk.len() < UPLOAD_BYTES);
    assert!(!recv.is_end_stream());
    // Leave the sender live and withhold receive credit for the first DATA.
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
    if let Terminal::UploadTrailers(code, order) = reply.terminal {
        state
            .queued
            .finish(&mut send, code, order, ping.expect("PING handle"))
            .await;
    } else {
        expect_cancel(&mut send).await;
    }
    state.responses.fetch_add(1, Ordering::SeqCst);
    state.reset_after_reply.notify_one();
}

async fn expect_cancel(send: &mut h2::SendStream<Bytes>) {
    let reset = std::future::poll_fn(|cx| send.poll_reset(cx))
        .await
        .expect("client reset");
    assert_eq!(reset, h2::Reason::CANCEL);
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
