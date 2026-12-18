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
    BeforeContinuation,
    AfterReset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrailerBlock {
    Single,
    Split,
}

impl TrailerBlock {
    pub(super) fn marker(self) -> &'static str {
        // The pinned h2 peer Huffman-encodes '~' in 13 bits. The decoded
        // list fits the default 16 KiB cap, but the block exceeds one
        // 16 KiB frame. Verify the actual frames in watch_trailers.
        static LONG: std::sync::LazyLock<String> =
            std::sync::LazyLock::new(|| format!("peer{}end", "~".repeat(12 * 1024)));
        match self {
            Self::Single => "peer",
            Self::Split => LONG.as_str(),
        }
    }
}

#[derive(Default)]
enum ReadGate {
    #[default]
    Open,
    Paused,
    ThroughHeaders {
        header: Vec<u8>,
        remaining: usize,
    },
}

#[derive(Default)]
pub(super) struct QueuedTrailers {
    pub(super) release: Notify,
    pub(super) in_flight: Notify,
    input: tokio::sync::Mutex<ReadGate>,
    awaiting_continuation: Notify,
    reader: futures_util::task::AtomicWaker,
    stream: std::sync::atomic::AtomicU32,
    written: Notify,
    pub(super) acknowledged: Notify,
}

// In-flight controls pause only the client transport reads. The request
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
            let Ok(mut input) = gate.input.try_lock() else {
                return Poll::Pending;
            };
            let (header, remaining) = match &mut *input {
                ReadGate::Open => {
                    gate.reader.take();
                    return Pin::new(io).poll_read(cx, buf);
                }
                ReadGate::Paused => return Poll::Pending,
                ReadGate::ThroughHeaders { header, remaining } => (header, remaining),
            };

            // Limit each read to the frame header, then its declared payload.
            // The next poll proves the transport consumed the first frame
            // without seeing any bytes of the following CONTINUATION.
            if *remaining == 0 {
                gate.awaiting_continuation.notify_one();
                return Poll::Pending;
            }
            gate.reader.take();
            let n = (*remaining).min(buf.remaining());
            let mut part = ReadBuf::new(buf.initialize_unfilled_to(n));
            std::task::ready!(Pin::new(io).poll_read(cx, &mut part))?;
            let n = part.filled().len();
            *remaining -= n;
            if header.len() < 9 {
                header.extend_from_slice(part.filled());
                if let Some(&[a, b, c, kind, flags, s0, s1, s2, s3]) = header.first_chunk() {
                    assert_eq!(
                        (kind, flags),
                        (1, 1),
                        "expected HEADERS with only END_STREAM"
                    );
                    let stream = u32::from_be_bytes([s0, s1, s2, s3]) & 0x7fff_ffff;
                    assert_eq!(stream, gate.stream.load(Ordering::Acquire));
                    *remaining = u32::from_be_bytes([0, a, b, c]) as usize;
                }
            }
            buf.advance(n);
            Poll::Ready(Ok(()))
        }
    }

    let (read, write) = tokio::io::split(client);
    tokio::io::join(GatedRead(read, state), write)
}

impl QueuedTrailers {
    async fn pause(&self) {
        *self.input.lock().await = ReadGate::Paused;
    }

    async fn let_headers_through(&self) {
        *self.input.lock().await = ReadGate::ThroughHeaders {
            header: Vec::with_capacity(9),
            remaining: 9,
        };
        self.reader.wake();
    }

    async fn resume(&self) {
        *self.input.lock().await = ReadGate::Open;
        self.reader.wake();
    }

    async fn finish(
        &self,
        send: &mut h2::SendStream<Bytes>,
        code: Code,
        order: TrailerOrder,
        block: TrailerBlock,
        mut ping: h2::PingPong,
    ) {
        self.stream
            .store(send.stream_id().as_u32(), Ordering::Release);
        let mut trailers = HeaderMap::new();
        trailers.insert("grpc-status", (code as u32).into());
        trailers.insert("x-source", http::HeaderValue::from_static(block.marker()));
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
            TrailerOrder::BeforeContinuation => {
                self.release.notified().await;
                self.let_headers_through().await;
            }
        }

        send.send_trailers(trailers).expect("final status");
        // A PING initiated at send_trailers can overtake queued HEADERS.
        // Wait for the actual write before asking the client to acknowledge.
        self.written.notified().await;
        let held = matches!(
            order,
            TrailerOrder::InFlight | TrailerOrder::BeforeContinuation
        );
        if held {
            if order == TrailerOrder::BeforeContinuation {
                self.awaiting_continuation.notified().await;
            }
            self.in_flight.notify_one();
            expect_cancel(send).await;
            self.resume().await;
        }
        ping.ping(h2::Ping::opaque())
            .await
            .expect("PING acknowledgement");
        if !held {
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

#[tokio::test]
async fn trailer_witness_stops_between_coalesced_frames() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    bounded(async {
        let state = Arc::new(Observed::default());
        state.queued.stream.store(5, Ordering::Release);
        let (client, mut peer) = tokio::io::duplex(64);
        let mut client = gated_client(client, state.clone());
        state.queued.let_headers_through().await;
        let headers = [0, 0, 3, 1, 1, 0, 0, 0, 5, 0, 1, b'x'];
        let continuation = [0, 0, 2, 9, 4, 0, 0, 0, 5, 1, b'y'];
        peer.write_all(&[&headers[..], &continuation[..]].concat())
            .await
            .expect("frames");
        // Split the nine-byte header across reads. Even with spare capacity,
        // the next read cannot include any of the queued CONTINUATION.
        let mut buf = [0; 64];
        let mut prefix = [0; 4];
        client.read_exact(&mut prefix).await.expect("frame prefix");
        let n = client.read(&mut buf).await.expect("rest of header");
        assert_eq!(n, 5);
        let n = client.read(&mut buf).await.expect("payload");
        assert_eq!(n, 3);
        let mut tail = std::pin::pin!(client.read(&mut buf));
        assert!(futures_util::poll!(&mut tail).is_pending());
        state.queued.awaiting_continuation.notified().await;
        state.queued.resume().await;
        assert_eq!(tail.await.expect("held frame"), continuation.len());
    })
    .await;
}

pub(super) fn watch_trailers(
    state: Arc<Observed>,
    block: TrailerBlock,
) -> impl FnMut(peer_write::Frame) -> bool {
    const HEADERS: u8 = 1;
    const CONTINUATION: u8 = 9;
    const END_STREAM: u8 = 1;
    const END_HEADERS: u8 = 4;
    let mut continuing = None;
    move |frame| {
        let complete = frame.flags & END_HEADERS != 0;
        if let Some(stream) = continuing {
            // A field block must be contiguous on one stream (RFC 9113 section 6.10).
            assert_eq!(frame.kind, CONTINUATION);
            assert_eq!(frame.stream, stream);
        } else {
            // Ignore initial headers and trailers on earlier seed calls.
            if frame.kind != HEADERS
                || frame.flags & END_STREAM == 0
                || frame.stream != state.queued.stream.load(Ordering::Acquire)
            {
                return false;
            }
            assert_eq!(complete, block == TrailerBlock::Single, "{block:?}");
            if !complete {
                continuing = Some(frame.stream);
            }
        }
        if complete {
            state.queued.written.notify_one();
        }
        complete
    }
}

#[tokio::test]
async fn trailer_witness_waits_for_the_complete_target_frame() {
    use tokio::io::AsyncWriteExt;

    let state = Arc::new(Observed::default());
    state.queued.stream.store(5, Ordering::Release);
    let (server, _client) = tokio::io::duplex(128);
    let mut peer = peer_write::PeerWriteWitness::new(
        server,
        Some(watch_trailers(state.clone(), TrailerBlock::Single)),
    );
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

#[tokio::test]
async fn trailer_witness_waits_for_the_final_continuation_payload() {
    use tokio::io::AsyncWriteExt;

    let state = Arc::new(Observed::default());
    state.queued.stream.store(5, Ordering::Release);
    let (server, _client) = tokio::io::duplex(128);
    let mut peer = peer_write::PeerWriteWitness::new(
        server,
        Some(watch_trailers(state.clone(), TrailerBlock::Split)),
    );
    let mut written = std::pin::pin!(state.queued.written.notified());
    // An earlier call, initial HEADERS on stream 5, then a single HPACK
    // literal (x: y) split across final HEADERS and two CONTINUATIONs.
    for part in [
        &[0, 0, 0, 1, 5, 0, 0, 0, 1, 0, 0, 0, 1, 4, 0, 0, 0, 5][..],
        &[0, 0, 1, 1, 1, 0, 0, 0, 5, 0],
        &[0, 0, 2, 9, 0, 0, 0, 0, 5, 1, b'x'],
        &[0, 0, 2, 9, 4, 0, 0, 0, 5, 1],
    ] {
        peer.write_all(part).await.expect("frame prefix");
        assert!(futures_util::poll!(&mut written).is_pending());
    }
    peer.write_all(b"y").await.expect("last literal byte");
    assert!(futures_util::poll!(&mut written).is_ready());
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
    if let Terminal::UploadTrailers(code, order, block) = reply.terminal {
        state
            .queued
            .finish(&mut send, code, order, block, ping.expect("PING handle"))
            .await;
    } else {
        expect_cancel(&mut send).await;
    }
    state.record_response();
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

#[tokio::test]
async fn bidi_cancel_unblocks_a_flow_controlled_writer_before_the_next_read() {
    let reply = Reply {
        terminal: Terminal::ReplyDuringUpload,
        ..Reply::ok(BIDI)
    };
    let (channel, peer) = Peer::start(vec![reply]).await;
    let channel = channel
        .stream_buffer(1)
        .max_send_buffer_size(1024)
        .byte_budget(256 * 1024);
    let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    let handle = call.handle();
    let budget = channel.byte_budget_tracker();
    let cancel = async {
        let replies = call.await.expect("bidi headers").into_inner();
        assert!(budget.allocated() > 0);
        handle.cancel();
        replies
    };

    // Hold the unread response until the blocked writer has woken and
    // the peer has observed RST_STREAM(CANCEL).
    let (mut replies, ()) =
        bounded(async { tokio::join!(cancel, blocked_writer(&sender, &peer.observed)) }).await;
    assert_eq!(budget.allocated(), 0);
    assert_eq!(budget.active_byte_permit_tokens(), 0);
    let status = bounded(replies.message()).await.expect_err("cancelled");
    assert_eq!(status.code(), Code::Cancelled);
    assert!(bounded(replies.message()).await.expect("fused").is_none());
    peer.finish_counts(1, 0).await;
}
