//! Cooperative scheduling and cancellation while a client upload is continuously ready.

#![allow(
    clippy::expect_used,
    clippy::unreachable,
    reason = "test-only encoder needs no decoder and failures must stop the probe"
)]

use bytes::Bytes;
use pbrs_grpc::hello::HelloReply;
use pbrs_grpc::{CallHandle, Channel, Code, CodecMessage, Request, Status, StreamSender};
use std::future::poll_fn;
use std::pin::pin;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicUsize, Ordering},
};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

const TOTAL: usize = 1024;

#[derive(Clone)]
struct Refill {
    tx: Option<StreamSender<Self>>,
    count: Arc<AtomicUsize>,
    cancel: Arc<OnceLock<CallHandle>>,
    cancel_in_len: bool,
}

impl CodecMessage for Refill {
    fn encoded_len(&self) -> usize {
        if self.cancel_in_len {
            if let Some(handle) = self.cancel.get() {
                handle.cancel();
            }
        }
        0
    }
    fn encode_payload<W: pbrs::WireOut>(&self, _: &mut W) -> Result<(), Status> {
        let done = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        if done == 1 && !self.cancel_in_len {
            if let Some(handle) = self.cancel.get() {
                handle.cancel();
            }
        }
        if let Some(tx) = self.tx.as_ref().filter(|_| done < TOTAL) {
            // Emulate an independent ready producer without relying on thread timing.
            let mut send = pin!(tokio::task::unconstrained(tx.send(self.clone())));
            assert!(matches!(
                send.as_mut().poll(&mut Context::from_waker(Waker::noop())),
                Poll::Ready(Ok(()))
            ));
        }
        Ok(())
    }
    fn decode_payload(_: Bytes) -> Result<Self, Status> {
        unreachable!()
    }
    fn empty() -> Self {
        unreachable!()
    }
}

async fn connect() -> (Channel, tokio::task::JoinHandle<()>) {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let driver = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server).await.expect("handshake");
        let request = conn.accept().await.expect("request").expect("stream");
        let _ = conn.accept().await;
        drop(request);
    });
    let channel = Channel::from_io(client, "localhost")
        .await
        .expect("channel");
    (channel, driver)
}

#[derive(Clone, Copy, Debug)]
enum CancelAt {
    Never,
    Length,
    Payload,
}

async fn probe(direct: bool, trigger: CancelAt) {
    let cancel_on_first = !matches!(trigger, CancelAt::Never);
    let cancel_in_len = matches!(trigger, CancelAt::Length);
    let (channel, driver) = connect().await;
    let count = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(OnceLock::new());
    let mut msg = Refill {
        tx: None,
        count: count.clone(),
        cancel: cancel.clone(),
        cancel_in_len,
    };
    let path = "/helloworld.Greeter/ClientHello";
    let call = if direct {
        let items = tokio_stream::iter(std::iter::repeat_n(msg, TOTAL).map(Ok));
        channel
            .stream_buffer(8)
            .client_streaming_from_stream::<_, HelloReply, _>(path, Request::new(items))
    } else {
        let (tx, call) = channel
            .stream_buffer(1)
            .client_streaming::<Refill, HelloReply>(path, Request::new(()));
        msg.tx = Some(tx.clone());
        tx.send(msg).await.expect("first");
        call
    };
    if cancel_on_first {
        assert!(cancel.set(call.handle()).is_ok());
    }
    let mut call = pin!(call);
    if cancel_on_first {
        let error = call.as_mut().await.expect_err("cancelled");
        assert_eq!(error.code(), Code::Cancelled);
    } else {
        poll_fn(|cx| {
            assert!(call.as_mut().poll(cx).is_pending());
            if count.load(Ordering::Relaxed) > 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
    let seen = count.load(Ordering::Relaxed);
    driver.abort();
    if cancel_on_first {
        assert_eq!(
            seen,
            usize::from(!cancel_in_len),
            "cancelled upload, direct={direct}, trigger={trigger:?}"
        );
    } else {
        assert!(
            (1..=64).contains(&seen),
            "encoded {seen} messages in one poll, direct={direct}"
        );
    }
}

#[tokio::test]
async fn continuously_ready_uploads_yield_after_one_burst() {
    for direct in [true, false] {
        tokio::time::timeout(Duration::from_secs(5), probe(direct, CancelAt::Never))
            .await
            .expect("server should receive the upload");
    }
}

#[tokio::test]
async fn cancellation_stops_encoding_even_with_ready_input() {
    for direct in [true, false] {
        for trigger in [CancelAt::Length, CancelAt::Payload] {
            tokio::time::timeout(Duration::from_secs(5), probe(direct, trigger))
                .await
                .expect("cancelled upload should stop");
        }
    }
}

fn with_policy(channel: Channel, retry: bool) -> Channel {
    if retry {
        channel
            .service_config(
                r#"{"methodConfig":[{
                    "name":[{"service":"helloworld.Greeter"}],
                    "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
                    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
            )
            .expect("upload retry policy")
    } else {
        channel
    }
}

async fn preclosed_cancel(bidi: bool, retry: bool, cancel_in_len: bool) {
    let (channel, driver) = connect().await;
    let channel = with_policy(channel.stream_buffer(4).byte_budget(64), retry);
    let count = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(OnceLock::new());
    let msg = Refill {
        tx: None,
        count: count.clone(),
        cancel: cancel.clone(),
        cancel_in_len,
    };
    let close = |tx: StreamSender<Refill>, handle| async move {
        for _ in 0..4 {
            tx.send(msg.clone()).await.expect("queue request");
        }
        tx.close();
        assert!(cancel.set(handle).is_ok());
    };
    let status = if bidi {
        let (tx, call) =
            channel.bidi::<Refill, HelloReply>("/helloworld.Greeter/StreamHello", Request::new(()));
        close(tx, call.handle()).await;
        call.await.expect_err("cancelled bidi upload")
    } else {
        let (tx, call) = channel.client_streaming::<Refill, HelloReply>(
            "/helloworld.Greeter/ClientHello",
            Request::new(()),
        );
        close(tx, call.handle()).await;
        call.await.expect_err("cancelled client upload")
    };
    driver.abort();
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(channel.byte_budget_allocated(), 0);
    assert_eq!(
        count.load(Ordering::Relaxed),
        usize::from(!cancel_in_len),
        "bidi={bidi}, retry={retry}, cancel_in_len={cancel_in_len}"
    );
}

#[tokio::test]
async fn preclosed_upload_stops_at_the_cancelling_encoder() {
    for bidi in [false, true] {
        for retry in [false, true] {
            for cancel_in_len in [false, true] {
                tokio::time::timeout(
                    Duration::from_secs(5),
                    preclosed_cancel(bidi, retry, cancel_in_len),
                )
                .await
                .expect("cancelled upload should stop");
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum BatchCase {
    CancelBeforeFailure,
    ExpireInLength,
    CancelInSharedLength,
    ExpireInSharedLength,
    ExpireBeforeLimit,
    ExpireBeforeEncode,
    ExpireAndFail { code: Code, rich: bool },
    SenderFailure,
    ByteLimit,
}

#[derive(Clone)]
struct BatchMessage {
    case: BatchCase,
    handle: Arc<OnceLock<CallHandle>>,
    encoded: Arc<AtomicUsize>,
}

// Advance the paused clock synchronously. Neither the call nor the writer
// can poll its deadline timer between this callback and the next message.
fn expire() {
    let elapsed = Duration::from_secs(1);
    let before = tokio::time::Instant::now();
    let mut advance = pin!(tokio::time::advance(elapsed));
    let _advanced = advance
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()));
    assert_eq!(tokio::time::Instant::now(), before + elapsed);
}

impl CodecMessage for BatchMessage {
    fn shared_bytes_len(&self) -> usize {
        match self.case {
            BatchCase::CancelInSharedLength => self.handle.get().expect("armed").cancel(),
            BatchCase::ExpireInSharedLength => expire(),
            _ => {}
        }
        0
    }

    fn encoded_len(&self) -> usize {
        if self.handle.get().is_some() && matches!(self.case, BatchCase::ExpireInLength) {
            expire();
        }
        0
    }

    fn encode_payload<W: pbrs::WireOut>(&self, _: &mut W) -> Result<(), Status> {
        if self.encoded.fetch_add(1, Ordering::Relaxed) != 0 {
            return Ok(());
        }
        match self.case {
            BatchCase::CancelBeforeFailure => self.handle.get().expect("armed").cancel(),
            BatchCase::ExpireBeforeLimit | BatchCase::ExpireBeforeEncode => expire(),
            BatchCase::ExpireAndFail { code, rich } => {
                expire();
                let mut failure = Status::from_code(code);
                if rich {
                    failure = Status::with_details(
                        code,
                        "encoder failed",
                        Bytes::from_static(b"sentinel"),
                    );
                    failure
                        .metadata_mut()
                        .insert("x-source", "codec")
                        .expect("metadata");
                }
                return Err(failure);
            }
            _ => {}
        }
        Ok(())
    }

    fn decode_payload(_: Bytes) -> Result<Self, Status> {
        unreachable!()
    }

    fn empty() -> Self {
        unreachable!()
    }
}

struct Cancellations(Arc<AtomicUsize>);

impl pbrs_grpc::LifecycleObserver for Cancellations {
    fn on_cancellation(&self, _: &pbrs_grpc::CancellationEvent<'_>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

async fn batch(case: BatchCase, bidi: bool, retry: bool, closed: bool) {
    use BatchCase::*;
    use futures_util::{TryFutureExt, future::Either};
    let (client, server) = tokio::io::duplex(64 * 1024);
    let (channel, peer) = tokio::join!(
        Channel::from_io(client, "localhost"),
        h2::server::handshake(server)
    );
    let mut peer = peer.expect("peer");
    // An empty message occupies exactly five bytes until the batch flushes.
    let budget = if matches!(case, ByteLimit | ExpireBeforeLimit) {
        5
    } else {
        10
    };
    let channel = with_policy(
        channel
            .expect("channel")
            .stream_buffer(2)
            .byte_budget(budget),
        retry,
    );
    let mut req = Request::new(());
    let cancellations = Arc::new(AtomicUsize::new(0));
    let channel = channel.observer(Cancellations(cancellations.clone()));
    if !matches!(
        case,
        CancelBeforeFailure | CancelInSharedLength | SenderFailure
    ) {
        req.set_timeout(Duration::from_secs(1));
    }
    let (tx, handle, call) = if bidi {
        let (tx, call) =
            channel.bidi::<BatchMessage, HelloReply>("/helloworld.Greeter/StreamHello", req);
        (tx, call.handle(), Either::Left(call.map_ok(drop)))
    } else {
        let (tx, call) = channel
            .client_streaming::<BatchMessage, HelloReply>("/helloworld.Greeter/ClientHello", req);
        (tx, call.handle(), Either::Right(call.map_ok(drop)))
    };
    let mut call = pin!(call);
    let open = if closed {
        None
    } else {
        // Ensure the peer has seen HEADERS so the reset is observable.
        tokio::select! {
            stream = peer.accept() => Some(stream.expect("request").expect("stream")),
            outcome = &mut call => unreachable!("call ended before upload: {outcome:?}"),
        }
    };
    let encoded = Arc::new(AtomicUsize::new(0));
    let armed = Arc::new(OnceLock::new());
    let item = BatchMessage {
        case,
        handle: armed.clone(),
        encoded: encoded.clone(),
    };
    // Fill the two free slots in one turn of the current-thread runtime.
    // In particular, a bidi writer must see both items when it wakes.
    tokio::task::unconstrained(async {
        tx.send(item.clone()).await.expect("first");
        if matches!(case, CancelBeforeFailure | SenderFailure) {
            tx.clone().fail(Status::invalid_argument("queued")).await;
        } else {
            tx.send(item).await.expect("second");
        }
    })
    .await;
    if closed {
        tx.close();
    }
    assert!(armed.set(handle).is_ok());
    let status = call.await.expect_err("upload must stop");
    assert_eq!(channel.byte_budget_allocated(), 0);
    assert_eq!(channel.byte_budget_tracker().active_byte_permit_tokens(), 0);
    if let Some((mut request, _response)) = open {
        tokio::select! {
            chunk = request.body_mut().data() => {
                let reset = chunk.expect("reset before EOF").expect_err("unexpected request DATA");
                assert!(reset.is_remote() && reset.is_reset());
                assert_eq!(reset.reason(), Some(h2::Reason::CANCEL));
            }
            next = peer.accept() => unreachable!("unexpected retry or closed connection: {next:?}"),
        }
    }
    let code = match case {
        CancelBeforeFailure | CancelInSharedLength => Code::Cancelled,
        ExpireInLength | ExpireInSharedLength | ExpireBeforeLimit | ExpireBeforeEncode => {
            Code::DeadlineExceeded
        }
        ExpireAndFail { code, rich } => {
            assert_eq!(
                status.code(),
                code,
                "{case:?} retry={retry} closed={closed}"
            );
            assert_eq!(status.message(), if rich { "encoder failed" } else { "" });
            assert_eq!(
                status.details(),
                if rich { b"sentinel".as_slice() } else { &[] }
            );
            assert_eq!(status.metadata().get("x-source"), rich.then_some("codec"));
            assert_eq!(
                cancellations.load(Ordering::Relaxed),
                0,
                "codec failure is not a timer"
            );
            assert_eq!(channel.retry_stats().policy_retries, 0);
            code
        }
        SenderFailure => {
            assert_eq!(status.message(), "queued");
            Code::InvalidArgument
        }
        ByteLimit => Code::ResourceExhausted,
    };
    let context = format!("{case:?} bidi={bidi} retry={retry} closed={closed}");
    assert_eq!(status.code(), code, "{context}");
    let expected = usize::from(!matches!(
        case,
        ExpireInLength | ExpireInSharedLength | CancelInSharedLength
    ));
    assert_eq!(encoded.load(Ordering::Relaxed), expected, "{context}");
    assert_eq!(
        channel.byte_budget_tracker().peak_allocated(),
        if matches!(case, ExpireInLength) { 0 } else { 5 },
        "{context}"
    );
}

async fn batch_cases(cases: &[BatchCase]) {
    for &case in cases {
        for closed in [false, true] {
            for retry in [false, true] {
                for bidi in [false, true] {
                    tokio::time::timeout(Duration::from_secs(5), batch(case, bidi, retry, closed))
                        .await
                        .expect("upload and reset");
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn cancellation_precedes_an_unreached_sender_failure() {
    batch_cases(&[BatchCase::SenderFailure, BatchCase::CancelBeforeFailure]).await;
}

#[tokio::test(start_paused = true)]
async fn deadline_precedes_the_next_byte_charge() {
    batch_cases(&[BatchCase::ByteLimit, BatchCase::ExpireBeforeLimit]).await;
}

#[tokio::test(start_paused = true)]
async fn deadline_stops_the_next_encode() {
    batch_cases(&[BatchCase::ExpireBeforeEncode]).await;
}

#[tokio::test(start_paused = true)]
async fn expiry_in_length_skips_payload_and_budget() {
    batch_cases(&[BatchCase::ExpireInLength]).await;
}

#[tokio::test(start_paused = true)]
async fn cancel_in_the_shared_length_hint_skips_the_payload() {
    batch_cases(&[BatchCase::CancelInSharedLength]).await;
}

#[tokio::test(start_paused = true)]
async fn expiry_in_the_shared_length_hint_skips_the_payload() {
    batch_cases(&[BatchCase::ExpireInSharedLength]).await;
}

// The client-streaming call selects the codec failure in the same poll
// that invoked it. A separate bidi writer can lose to the call timer.
async fn encoder_failures(code: Code) {
    for rich in [true, false] {
        for closed in [false, true] {
            for retry in [false, true] {
                let case = BatchCase::ExpireAndFail { code, rich };
                tokio::time::timeout(Duration::from_secs(5), batch(case, false, retry, closed))
                    .await
                    .expect("encoder failure and reset");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn failed_encoder_preserves_its_own_status() {
    encoder_failures(Code::InvalidArgument).await;
}

#[tokio::test(start_paused = true)]
async fn encoder_unavailability_is_not_a_transport_loss() {
    encoder_failures(Code::Unavailable).await;
}

#[tokio::test(start_paused = true)]
async fn encoder_cancellation_is_not_a_transport_reset() {
    encoder_failures(Code::Cancelled).await;
}

#[tokio::test(start_paused = true)]
async fn encoder_deadline_is_not_the_client_timer() {
    encoder_failures(Code::DeadlineExceeded).await;
}

async fn single_request(case: BatchCase, stream: bool, compressed: bool) {
    use BatchCase::*;
    let (client, server) = tokio::io::duplex(64 * 1024);
    let (channel, peer) = tokio::join!(
        Channel::from_io(client, "localhost"),
        h2::server::handshake(server)
    );
    let mut peer = peer.expect("peer");
    let cancellations = Arc::new(AtomicUsize::new(0));
    let channel = channel
        .expect("channel")
        .observer(Cancellations(cancellations.clone()));
    let encoded = Arc::new(AtomicUsize::new(0));
    let handle = Arc::new(OnceLock::new());
    let mut request = Request::new(BatchMessage {
        case,
        encoded: encoded.clone(),
        handle: handle.clone(),
    });
    request.set_compress(compressed);
    request.set_timeout(Duration::from_secs(1));
    let path = "/helloworld.Greeter/Send";
    let status = if stream {
        let call = channel.server_streaming::<_, HelloReply>(path, request);
        assert!(handle.set(call.handle()).is_ok());
        call.await.err().expect("cancelled server stream")
    } else {
        let call = channel.unary::<_, HelloReply>(path, request);
        assert!(handle.set(call.handle()).is_ok());
        call.await.err().expect("cancelled unary request")
    };
    let cancelled = matches!(case, CancelInSharedLength);
    let code = if cancelled {
        Code::Cancelled
    } else {
        Code::DeadlineExceeded
    };
    let context = format!("{case:?} stream={stream} compressed={compressed}");
    assert_eq!(status.code(), code, "{context}");
    assert_eq!(encoded.load(Ordering::Relaxed), 0, "{context}");
    assert_eq!(cancellations.load(Ordering::Relaxed), 1, "{context}");
    assert_eq!(channel.byte_budget_allocated(), 0);
    assert_eq!(channel.retry_stats().policy_retries, 0);
    tokio::select! {
        stream = peer.accept() => unreachable!("request opened after cancellation: {stream:?}"),
        () = tokio::time::sleep(Duration::from_millis(1)) => {}
    }
}

#[tokio::test(start_paused = true)]
async fn sizing_stops_single_message_requests_before_encoding() {
    for stream in [false, true] {
        single_request(BatchCase::ExpireInLength, stream, false).await;
        single_request(BatchCase::ExpireInLength, stream, true).await;
        single_request(BatchCase::CancelInSharedLength, stream, false).await;
        single_request(BatchCase::ExpireInSharedLength, stream, false).await;
    }
}
