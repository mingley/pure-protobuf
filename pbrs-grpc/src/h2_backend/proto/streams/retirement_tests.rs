//! Actual engine/codec retirement controls, including staging unwind and IO loss.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_types,
    clippy::indexing_slicing,
    reason = "bounded internal engine ownership and wire-frame witnesses"
)]
use super::*;
use std::cell::Cell;
use std::pin::Pin;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;
use tokio::io::{AsyncRead, ReadBuf};

#[derive(Default)]
struct Output {
    bytes: StdMutex<Vec<u8>>,
    writes: AtomicUsize,
    flushes: AtomicUsize,
    fail: AtomicBool,
    vectored: AtomicBool,
    full: AtomicBool,
}
struct Io(Arc<Output>);
impl AsyncRead for Io {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Pending
    }
}
impl AsyncWrite for Io {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.0.fail.load(Ordering::Acquire) {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        self.0.writes.fetch_add(1, Ordering::AcqRel);
        self.0.bytes.lock().unwrap().extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn poll_write_vectored(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        slices: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        if self.0.full.load(Ordering::Acquire) {
            return Poll::Pending;
        }
        self.0.writes.fetch_add(1, Ordering::AcqRel);
        let mut bytes = self.0.bytes.lock().unwrap();
        let before = bytes.len();
        bytes.extend(slices.iter().flat_map(|slice| slice.iter()));
        Poll::Ready(Ok(bytes.len() - before))
    }
    fn is_write_vectored(&self) -> bool {
        self.0.vectored.load(Ordering::Acquire)
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.0.flushes.fetch_add(1, Ordering::AcqRel);
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

struct Probe {
    drops: AtomicUsize,
    unlocked: AtomicUsize,
    available: Box<dyn Fn() -> bool + std::marker::Send + Sync>,
}
struct Owner {
    bytes: Vec<u8>,
    probe: Arc<Probe>,
    panic_on_drop: bool,
}
impl AsRef<[u8]> for Owner {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.probe.drops.fetch_add(1, Ordering::AcqRel);
        if (self.probe.available)() {
            self.probe.unlocked.fetch_add(1, Ordering::AcqRel);
        }
        assert!(!self.panic_on_drop, "controlled queued owner drop panic");
    }
}
#[derive(Default)]
struct Body {
    bytes: Bytes,
    panic: Option<Arc<AtomicBool>>,
    remaining_override: Option<usize>,
    panic_remaining_on: Option<usize>,
    remaining_calls: Cell<usize>,
}
impl Body {
    fn tracked(length: usize, probe: &Arc<Probe>) -> Self {
        Self {
            bytes: Bytes::from_owner(Owner {
                bytes: vec![b'x'; length],
                probe: Arc::clone(probe),
                panic_on_drop: false,
            }),
            ..Self::default()
        }
    }
}
impl Buf for Body {
    fn remaining(&self) -> usize {
        let call = self.remaining_calls.get() + 1;
        self.remaining_calls.set(call);
        assert_ne!(
            self.panic_remaining_on,
            Some(call),
            "controlled payload remaining panic"
        );
        self.remaining_override
            .unwrap_or_else(|| self.bytes.remaining())
    }
    fn chunk(&self) -> &[u8] {
        if self
            .panic
            .as_ref()
            .is_some_and(|armed| armed.load(Ordering::Acquire))
        {
            panic!("controlled second-frame staging panic");
        }
        self.bytes.chunk()
    }
    fn advance(&mut self, count: usize) {
        self.bytes.advance(count);
    }
}
fn available<T>(mutex: &Mutex<T>) -> bool {
    #[cfg(target_os = "linux")]
    {
        mutex.try_lock().is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        match mutex.try_lock() {
            Ok(_) | Err(std::sync::TryLockError::Poisoned(_)) => true,
            Err(std::sync::TryLockError::WouldBlock) => false,
        }
    }
}
fn engine_config(window: u32) -> Config {
    Config {
        initial_max_send_streams: 100,
        local_max_buffer_size: 1024 * 1024,
        local_next_stream_id: StreamId::from(1),
        local_push_enabled: false,
        extended_connect_protocol_enabled: false,
        local_reset_duration: Duration::from_secs(1),
        local_reset_max: 10,
        remote_reset_max: 10,
        remote_init_window_sz: window,
        remote_max_initiated: Some(100),
        local_max_error_reset_streams: Some(100),
        data_frame_budget: 25_600,
        default_small_data_reserve: false,
    }
}

fn lock_probe<P: Peer>(streams: &Streams<Body, P>) -> Arc<Probe> {
    let engine = Arc::downgrade(&streams.inner);
    let buffer = Arc::downgrade(&streams.send_buffer);
    Arc::new(Probe {
        drops: AtomicUsize::new(0),
        unlocked: AtomicUsize::new(0),
        available: Box::new(move || {
            engine
                .upgrade()
                .is_some_and(|inner| available(&inner.state))
                && buffer.upgrade().is_some_and(|send| available(&send.inner))
        }),
    })
}

struct DriverWake {
    probe: Arc<Probe>,
    unlocked: StdMutex<Vec<bool>>,
}

impl std::task::Wake for DriverWake {
    fn wake(self: Arc<Self>) {
        self.unlocked.lock().unwrap().push((self.probe.available)());
    }
}

#[test]
fn last_connection_handle_wakes_outside_the_lock() {
    let mut streams = Streams::<Body, client::Peer>::new(engine_config(65_535));
    let driver = Arc::new(DriverWake {
        probe: lock_probe(&streams),
        unlocked: StdMutex::new(Vec::new()),
    });
    let waker = Waker::from(driver.clone());
    let mut cx = Context::from_waker(&waker);
    let mut codec = Codec::new(Io(Arc::new(Output::default())));
    for same_task in [false, true] {
        assert!(matches!(
            streams.poll_complete(&mut cx, &mut codec, same_task),
            Poll::Ready(Ok(()))
        ));
        let handle = streams.clone();
        drop(handle.clone());
        assert!(driver.unlocked.lock().unwrap().is_empty());
        drop(handle);
        assert!(!streams.has_streams_or_other_references());
        let mut wakes = driver.unlocked.lock().unwrap();
        assert_eq!(*wakes, [true]);
        wakes.clear();
    }
}

#[derive(Clone, Copy)]
enum Credit {
    PeerReset,
    Cancel,
    Read,
    Manual,
    Discard,
    Resize,
}

fn credit_wake(mode: Credit) {
    let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let id = StreamId::from(1);
    if matches!(mode, Credit::PeerReset) {
        streams
            .as_dyn()
            .recv_reset(frame::Reset::new(id, Reason::CANCEL))
            .unwrap();
    } else if !matches!(mode, Credit::Resize) {
        streams
            .recv_headers(Box::new(frame::Headers::new(
                id,
                frame::Pseudo::response(http::StatusCode::OK),
                HeaderMap::new(),
            )))
            .unwrap();
        // Exceed half the window to force a connection update.
        for _ in 0..2 {
            streams
                .recv_data(frame::Data::new(id, Bytes::from(vec![0; 16_384])))
                .unwrap();
        }
        assert_eq!(send.opaque.used_recv_capacity(), 32_768);
    }
    let driver = Arc::new(DriverWake {
        probe,
        unlocked: StdMutex::new(Vec::new()),
    });
    let waker = Waker::from(driver.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(matches!(
        streams.poll_complete(&mut cx, &mut codec, false),
        Poll::Ready(Ok(()))
    ));
    let before = output.bytes.lock().unwrap().len();
    match mode {
        Credit::PeerReset | Credit::Cancel => drop(send),
        Credit::Read => {
            assert!(matches!(send.opaque.poll_response(&cx), Poll::Ready(Ok(_))));
            for _ in 0..2 {
                assert!(matches!(send.opaque.poll_data_released(&cx),
                    Poll::Ready(Some(Ok(bytes))) if bytes.len() == 16_384));
            }
            assert_eq!(send.opaque.used_recv_capacity(), 0);
        }
        Credit::Manual => {
            assert!(send.opaque.release_capacity(32_769).is_err());
            assert!(driver.unlocked.lock().unwrap().is_empty());
            send.opaque.release_capacity(32_768).unwrap();
        }
        Credit::Discard => send.opaque.clear_recv_buffer(),
        Credit::Resize => streams.set_target_connection_window_size(98_303).unwrap(),
    }
    assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
    assert!(matches!(
        streams.poll_complete(&mut cx, &mut codec, true),
        Poll::Ready(Ok(()))
    ));
    let bytes = output.bytes.lock().unwrap();
    let frames = &bytes[before..];
    let reset = [0, 0, 4, 3, 0, 0, 0, 0, 1, 0, 0, 0, 8];
    let connection = [0, 0, 4, 8, 0, 0, 0, 0, 0, 0, 0, 128, 0];
    let stream = [0, 0, 4, 8, 0, 0, 0, 0, 1, 0, 0, 128, 0];
    let expected: &[_] = match mode {
        Credit::PeerReset => &[],
        Credit::Cancel => &[connection, reset],
        Credit::Read | Credit::Manual => &[connection, stream],
        Credit::Discard | Credit::Resize => &[connection],
    };
    assert_eq!(frames.len(), 13 * expected.len());
    for wanted in expected {
        assert!(frames.chunks_exact(13).any(|f| f == wanted), "{frames:?}");
    }
    drop(bytes);
    streams.recv_eof(true).unwrap();
}

#[test]
fn last_closed_stream_wakes_outside_the_lock() {
    credit_wake(Credit::PeerReset);
}

#[test]
fn last_cancelled_stream_wakes_outside_the_lock() {
    credit_wake(Credit::Cancel);
}

#[test]
fn credit_wake_read() {
    credit_wake(Credit::Read);
}

#[test]
fn credit_wake_manual() {
    credit_wake(Credit::Manual);
}

#[test]
fn credit_wake_discard() {
    credit_wake(Credit::Discard);
}

#[test]
fn credit_wake_resize() {
    credit_wake(Credit::Resize);
}

#[test]
fn request_admission_wakes_the_driver_once_after_both_guards() {
    enum Admission {
        Legacy,
        Explicit,
        Standard,
    }
    for admission in [Admission::Legacy, Admission::Explicit, Admission::Standard] {
        let mut streams = Streams::<Body, client::Peer>::new(engine_config(65_535));
        let driver = Arc::new(DriverWake {
            probe: lock_probe(&streams),
            unlocked: StdMutex::new(Vec::new()),
        });
        let waker = Waker::from(driver.clone());
        let output = Arc::new(Output::default());
        let mut codec = Codec::new(Io(output.clone()));
        assert!(matches!(
            streams.poll_complete(&mut Context::from_waker(&waker), &mut codec, false),
            Poll::Ready(Ok(()))
        ));
        let request = || Request::post("http://localhost/test.Upload/Write");
        let invalid = request().header("connection", "close").body(()).unwrap();
        let cx = Context::from_waker(Waker::noop());
        // Rejecting a request must preserve the idle driver's registration.
        if matches!(admission, Admission::Legacy) {
            assert!(streams.send_request(invalid, false, None).is_err());
        } else {
            let mut pending = client::PendingRequest::Explicit(Some(invalid));
            assert!(matches!(
                streams.poll_send_request(&mut pending, false, &cx, &mut None),
                Poll::Ready(Err(_))
            ));
        }
        assert!(driver.unlocked.lock().unwrap().is_empty());

        let (mut send, _response) = if matches!(admission, Admission::Legacy) {
            let (send, _) = streams
                .send_request(request().body(()).unwrap(), false, None)
                .unwrap();
            (send, None)
        } else {
            let mut pending = if matches!(admission, Admission::Standard) {
                client::PendingRequest::Standard(crate::wire::headers::StandardPost {
                    https: false,
                    authority: "localhost",
                    path: "/test.Upload/Write",
                })
            } else {
                client::PendingRequest::Explicit(Some(request().body(()).unwrap()))
            };
            let Poll::Ready(Ok((send, response, _))) =
                streams.poll_send_request(&mut pending, false, &cx, &mut None)
            else {
                panic!("valid request must be admitted");
            };
            (send, Some(response))
        };
        assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
        let body = Body::tracked(3, &driver.probe);
        assert!(matches!(send.try_send_data(body, true), Ok(Ok(()))));
        assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
        complete(&mut streams, &mut codec).unwrap();
        assert_eq!(
            output.bytes.lock().unwrap()[3],
            1,
            "HEADERS opens the stream"
        );
        assert_eq!(data(&output), [(1, vec![b'x'; 3])]);
        streams.recv_eof(true).unwrap();
    }
}

fn setup(
    window: u32,
) -> (
    Streams<Body, client::Peer>,
    StreamRef<Body>,
    Arc<Probe>,
    Codec<Io, Prioritized<Body>>,
    Arc<Output>,
) {
    let mut streams = Streams::<Body, client::Peer>::new(engine_config(window));
    let (send, pending) = streams
        .send_request(
            Request::builder()
                .uri("http://localhost/retirement")
                .body(())
                .unwrap(),
            false,
            None,
        )
        .unwrap();
    assert!(!pending);
    let probe = lock_probe(&streams);
    let output = Arc::new(Output::default());
    let codec = Codec::new(Io(Arc::clone(&output)));
    (streams, send, probe, codec, output)
}
fn complete<P: Peer>(
    streams: &mut Streams<Body, P>,
    codec: &mut Codec<Io, Prioritized<Body>>,
) -> io::Result<()> {
    match streams.poll_complete(&mut Context::from_waker(Waker::noop()), codec, false) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("in-memory IO must not park"),
    }
}
fn data(output: &Output) -> Vec<(u8, Vec<u8>)> {
    let raw = output.bytes.lock().unwrap();
    let mut bytes = raw.as_slice();
    let mut frames = Vec::new();
    while !bytes.is_empty() {
        let (head, rest) = bytes.split_at_checked(9).unwrap();
        let length =
            (usize::from(head[0]) << 16) | (usize::from(head[1]) << 8) | usize::from(head[2]);
        let (body, tail) = rest.split_at_checked(length).unwrap();
        if head[3] == 0 {
            frames.push((head[4], body.to_vec()));
        }
        bytes = tail;
    }
    frames
}
fn observed(probe: &Probe, count: usize) {
    assert_eq!(probe.drops.load(Ordering::Acquire), count);
    assert_eq!(
        probe.unlocked.load(Ordering::Acquire),
        count,
        "owner must acquire actual engine AND send-buffer locks during Drop"
    );
}

#[derive(Clone, Copy)]
enum Rejection {
    Reset,
    HalfClosed,
    Closed,
}

fn rejected_owner_case(rejection: Rejection, try_send: bool) {
    for length in [0, 64] {
        for end in [false, true] {
            let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
            complete(&mut streams, &mut codec).unwrap();
            match rejection {
                Rejection::Reset => send.send_reset(Reason::CANCEL),
                Rejection::HalfClosed | Rejection::Closed => {
                    send.send_data(Body::default(), true).unwrap();
                    complete(&mut streams, &mut codec).unwrap();
                    if matches!(rejection, Rejection::Closed) {
                        streams.recv_eof(true).unwrap();
                    }
                }
            }
            let body = Body::tracked(length, &probe);
            if try_send {
                assert!(matches!(send.try_send_data(body, end), Ok(Err(_))));
            } else {
                assert!(send.send_data(body, end).is_err());
            }
            observed(&probe, 1);
            streams.recv_eof(true).unwrap();
        }
    }
}

#[test]
fn rejected_direct_reset_payload_is_dropped_after_both_guards() {
    rejected_owner_case(Rejection::Reset, false);
}

#[test]
fn rejected_direct_half_closed_payload_is_dropped_after_both_guards() {
    rejected_owner_case(Rejection::HalfClosed, false);
}

#[test]
fn rejected_direct_closed_payload_is_dropped_after_both_guards() {
    rejected_owner_case(Rejection::Closed, false);
}

#[test]
fn rejected_try_reset_payload_is_dropped_after_both_guards() {
    rejected_owner_case(Rejection::Reset, true);
}

#[test]
fn rejected_try_half_closed_payload_is_dropped_after_both_guards() {
    rejected_owner_case(Rejection::HalfClosed, true);
}

#[test]
fn rejected_try_closed_payload_is_dropped_after_both_guards() {
    rejected_owner_case(Rejection::Closed, true);
}

#[test]
fn rejected_virtual_oversize_keeps_size_error_precedence_without_allocating_its_claim() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::default(), true).unwrap();
    complete(&mut streams, &mut codec).unwrap();
    let mut body = Body::tracked(1, &probe);
    body.remaining_override = Some(0x8000_0000);
    assert_eq!(body.bytes.len(), 1);
    let error = send.send_data(body, true).unwrap_err();
    assert!(error.to_string().contains("payload too big"));
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn oversized_write_returns_for_chunking_and_leaves_room_for_a_reservation() {
    let mut config = engine_config(65_535);
    config.local_max_buffer_size = u32::MAX as usize;
    let mut streams = Streams::<Body, client::Peer>::new(config);
    let request = Request::builder()
        .uri("http://localhost/large-write")
        .body(())
        .unwrap();
    let (mut send, _) = streams.send_request(request, false, None).unwrap();
    let limit = proto::MAX_WINDOW_SIZE;
    // Only the lengths are large. Never poll the codec for this virtual body.
    let mut body = Body {
        bytes: Bytes::from_static(b"x"),
        remaining_override: Some(limit as usize + 1),
        ..Body::default()
    };
    body = send.try_send_data(body, true).unwrap_err();
    assert_eq!(body.remaining(), limit as usize + 1);
    body.remaining_override = Some(limit as usize);
    assert!(matches!(send.try_send_data(body, false), Ok(Ok(()))));
    send.reserve_capacity(usize::MAX);
    {
        let mut inner = streams.inner.lock().unwrap();
        let stream = inner.store.resolve(send.opaque.key);
        assert_eq!(stream.buffered_send_data, limit as usize);
        assert_eq!(stream.requested_send_capacity, 2 * limit);
    }
    streams.recv_eof(true).unwrap();
}

#[test]
fn rejected_full_try_returns_original_payload_without_dropping_it() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let mut body = Body::tracked(1, &probe);
    body.remaining_override = Some(1024 * 1024 + 1);
    let pointer = body.bytes.as_ptr();
    let returned = send.try_send_data(body, false).unwrap_err();
    assert_eq!(returned.bytes.as_ptr(), pointer);
    assert_eq!(returned.remaining_override, Some(1024 * 1024 + 1));
    observed(&probe, 0);
    drop(returned);
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

fn rejected_remaining_panic_case(try_send: bool) {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let mut body = Body::tracked(1, &probe);
    body.panic_remaining_on = Some(if try_send { 2 } else { 1 });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if try_send {
            let _result = send.try_send_data(body, false);
        } else {
            let _result = send.send_data(body, false);
        }
    }));
    #[cfg(not(target_os = "linux"))]
    {
        streams.inner.state.clear_poison();
        streams.send_buffer.inner.clear_poison();
    }
    assert!(result.is_err());
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn rejected_direct_remaining_panic_drops_payload_after_both_guards() {
    rejected_remaining_panic_case(false);
}

#[test]
fn rejected_try_remaining_panic_drops_payload_after_both_guards() {
    rejected_remaining_panic_case(true);
}

fn rejected_terminal_data_case(before_headers: bool) {
    let mut config = engine_config(65_535);
    config.local_next_stream_id = StreamId::from(2);
    let mut streams = Streams::<Body, server::Peer>::new(config);
    let request = Request::builder()
        .uri("http://localhost/terminal")
        .body(())
        .unwrap();
    streams
        .recv_headers(
            client::Peer::convert_send_message(StreamId::from(1), request, None, false).unwrap(),
        )
        .unwrap();
    let (mut send, _) = streams.next_incoming().unwrap();
    let probe = lock_probe(&streams);
    let output = Arc::new(Output::default());
    let mut codec = Codec::new(Io(output));
    if !before_headers {
        send.send_response(Response::new(()), false).unwrap();
        complete(&mut streams, &mut codec).unwrap();
    }
    let mut body = Body::tracked(1, &probe);
    body.remaining_override = Some(0x8000_0000);
    let result = send.finish_response(
        Response::new(()),
        HeaderMap::new(),
        Some(body),
        server::DeadlineEnding::Data,
    );
    assert!(result.unwrap_err().to_string().contains("payload too big"));
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn rejected_terminal_data_before_headers_drops_payload_after_both_guards() {
    rejected_terminal_data_case(true);
}

#[test]
fn rejected_terminal_data_after_headers_drops_payload_after_both_guards() {
    rejected_terminal_data_case(false);
}

fn expect_completed_future_panic(f: impl FnOnce()) {
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .expect_err("completed response future must reject inner access");
    let message = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str));
    assert_eq!(message, Some("response future already completed"));
}

fn assert_completed_response_future(future: &mut client::ResponseFuture) {
    let debug = format!("{future:?}");
    assert!(debug.contains("taken: true"));
    assert!(debug.contains("<moved>"));
    expect_completed_future_panic(|| {
        let _stream_id = future.stream_id();
    });
    expect_completed_future_panic(|| {
        let mut cx = Context::from_waker(Waker::noop());
        let _result = future.poll_informational(&mut cx);
    });
    expect_completed_future_panic(|| {
        let _promises = future.push_promises();
    });
    expect_completed_future_panic(|| {
        let mut cx = Context::from_waker(Waker::noop());
        let _result = std::future::Future::poll(Pin::new(&mut *future), &mut cx);
    });
}

fn queued_response_for_future(streams: &mut Streams<Body, client::Peer>) {
    let mut head = frame::Headers::new(
        StreamId::from(1),
        frame::Pseudo::response(http::StatusCode::OK),
        HeaderMap::new(),
    );
    head.set_end_stream();
    streams.recv_headers(Box::new(head)).unwrap();
}

#[test]
fn response_future_after_ready_rejects_access_without_reading_moved_handle() {
    let (mut streams, send, _, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let mut future = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
    assert_eq!(future.stream_id().as_u32(), 1);
    assert!(!format!("{future:?}").contains("<moved>"));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(matches!(future.poll_informational(&mut cx), Poll::Pending));
    assert!(matches!(
        std::future::Future::poll(Pin::new(&mut future), &mut cx),
        Poll::Pending
    ));
    queued_response_for_future(&mut streams);
    let response = match std::future::Future::poll(Pin::new(&mut future), &mut cx) {
        Poll::Ready(Ok(response)) => response,
        other => panic!("expected response: {other:?}"),
    };
    assert_completed_response_future(&mut future);
    streams.recv_eof(true).unwrap();
    drop(send);
    drop(response);
    drop(codec);
    drop(streams);
    // At this point the moved body and all engine owners are gone.
    let mut future = std::hint::black_box(future);
    assert_completed_response_future(&mut future);
}

#[test]
fn pushed_response_future_after_ready_rejects_access_without_reading_moved_handle() {
    let (mut streams, send, _, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let mut future = client::PushedResponseFuture::from_test_stream(send.clone_to_opaque());
    assert_eq!(future.stream_id().as_u32(), 1);
    assert!(!format!("{future:?}").contains("<moved>"));
    queued_response_for_future(&mut streams);
    let mut cx = Context::from_waker(Waker::noop());
    let response = match std::future::Future::poll(Pin::new(&mut future), &mut cx) {
        Poll::Ready(Ok(response)) => response,
        other => panic!("expected pushed response wrapper: {other:?}"),
    };
    let check = |future: &mut client::PushedResponseFuture| {
        let debug = format!("{future:?}");
        assert!(debug.contains("taken: true"));
        assert!(debug.contains("<moved>"));
        expect_completed_future_panic(|| {
            let _stream_id = future.stream_id();
        });
        expect_completed_future_panic(|| {
            let mut cx = Context::from_waker(Waker::noop());
            let _result = std::future::Future::poll(Pin::new(&mut *future), &mut cx);
        });
    };
    check(&mut future);
    streams.recv_eof(true).unwrap();
    drop(send);
    drop(response);
    drop(codec);
    drop(streams);
    let mut future = std::hint::black_box(future);
    check(&mut future);
}

#[test]
fn response_future_error_keeps_its_owned_handle() {
    let (mut streams, send, _, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let mut future = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
    streams.recv_eof(true).unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    assert!(matches!(
        std::future::Future::poll(Pin::new(&mut future), &mut cx),
        Poll::Ready(Err(_))
    ));
    assert!(!format!("{future:?}").contains("<moved>"));
    assert_eq!(future.stream_id().as_u32(), 1);
    drop(send);
    drop(future);
    drop(codec);
    drop(streams);
}

#[test]
fn padded_received_data_keeps_payload_and_releases_padding_credit() {
    let (mut streams, mut send, _, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    streams
        .recv_headers(Box::new(frame::Headers::new(
            StreamId::from(1),
            frame::Pseudo::response(http::StatusCode::OK),
            HeaderMap::new(),
        )))
        .unwrap();
    let padded = frame::Data::load(
        frame::Head::new(frame::Kind::Data, 0x9, StreamId::from(1)),
        Bytes::from_static(&[2, b'x', 0, 0]),
    )
    .unwrap();
    streams.recv_data(padded).unwrap();
    let cx = Context::from_waker(Waker::noop());
    assert!(matches!(send.opaque.poll_response(&cx), Poll::Ready(Ok(_))));
    assert!(
        matches!(send.opaque.poll_data(&cx), Poll::Ready(Some(Ok(bytes))) if bytes == b"x"[..])
    );
    send.opaque.release_capacity(1).unwrap();
    assert_eq!(send.opaque.used_recv_capacity(), 0);
    streams.recv_eof(false).unwrap();
}

#[test]
fn receive_batch_leaves_oversized_data_queued_with_its_credit() {
    let (mut streams, mut send, _, mut codec, _) = setup(65_535);
    let mut settings = frame::Settings::default();
    settings.set_initial_window_size(Some(256 * 1024));
    streams.apply_local_settings(&settings).unwrap();
    streams
        .set_target_connection_window_size(256 * 1024)
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    let id = StreamId::from(1);
    streams
        .recv_headers(Box::new(frame::Headers::new(
            id,
            frame::Pseudo::response(http::StatusCode::OK),
            HeaderMap::new(),
        )))
        .unwrap();
    let cx = Context::from_waker(Waker::noop());
    assert!(matches!(send.opaque.poll_response(&cx), Poll::Ready(Ok(_))));

    let padded = frame::Data::load(
        frame::Head::new(frame::Kind::Data, 0x8, id),
        Bytes::from_static(&[2, b'b', 0, 0]),
    )
    .unwrap();
    streams
        .recv_data(frame::Data::new(id, Bytes::from_static(b"a")))
        .unwrap();
    streams.recv_data(padded).unwrap();
    let large = Bytes::from(vec![7; 65_537]);
    let mut last = frame::Data::new(id, large.clone());
    last.set_end_stream(true);
    streams.recv_data(last).unwrap();

    let mut rest = std::collections::VecDeque::new();
    assert!(matches!(
        send.opaque.poll_data_batch_released(&cx, Some(&mut rest)),
        Poll::Ready(Some(Ok((first, 2)))) if first == b"a"[..]
    ));
    assert_eq!(rest.pop_front().unwrap(), b"b"[..]);
    assert!(rest.is_empty());
    assert_eq!(send.opaque.used_recv_capacity(), 65_537);
    assert!(matches!(
        send.opaque.poll_data_batch_released(&cx, Some(&mut rest)),
        Poll::Ready(Some(Ok((first, 65_537)))) if first == large
    ));
    assert!(rest.is_empty());
    assert_eq!(send.opaque.used_recv_capacity(), 0);
    assert!(matches!(send.opaque.poll_data(&cx), Poll::Ready(None)));
    streams.recv_eof(false).unwrap();
}

fn accepted_terminal_case(before_headers: bool, trailers: bool) {
    let mut config = engine_config(65_535);
    config.local_next_stream_id = StreamId::from(2);
    let mut streams = Streams::<Body, server::Peer>::new(config);
    let request = Request::builder()
        .uri("http://localhost/terminal")
        .body(())
        .unwrap();
    streams
        .recv_headers(
            client::Peer::convert_send_message(StreamId::from(1), request, None, false).unwrap(),
        )
        .unwrap();
    let (mut send, _) = streams.next_incoming().unwrap();
    let probe = lock_probe(&streams);
    let output = Arc::new(Output::default());
    let mut codec = Codec::new(Io(Arc::clone(&output)));
    if !before_headers {
        send.send_response(Response::new(()), false).unwrap();
        complete(&mut streams, &mut codec).unwrap();
    }
    let body = Body::tracked(64, &probe);
    let ending = if trailers {
        send.send_data(body, false).unwrap();
        None
    } else {
        Some(body)
    };
    let ending_kind = if trailers {
        server::DeadlineEnding::Trailers
    } else {
        server::DeadlineEnding::Data
    };
    assert!(
        send.finish_response(Response::new(()), HeaderMap::new(), ending, ending_kind)
            .unwrap()
    );
    complete(&mut streams, &mut codec).unwrap();
    if trailers {
        assert!(
            data(&output).is_empty(),
            "queued body must be discarded before terminal trailers"
        );
        let raw = output.bytes.lock().unwrap();
        let mut bytes = raw.as_slice();
        let mut headers = Vec::new();
        while !bytes.is_empty() {
            let (head, rest) = bytes.split_at_checked(9).unwrap();
            let length =
                (usize::from(head[0]) << 16) | (usize::from(head[1]) << 8) | usize::from(head[2]);
            if head[3] == 1 {
                headers.push(head[4]);
            }
            bytes = rest.split_at_checked(length).unwrap().1;
        }
        assert_eq!(headers.len(), 2);
        assert_eq!(headers[0] & 1, 0);
        assert_eq!(headers[1] & 1, 1);
    } else {
        assert_eq!(data(&output), vec![(1, vec![b'x'; 64])]);
    }
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn accepted_terminal_data_keeps_payload_and_end_stream_before_and_after_headers() {
    accepted_terminal_case(true, false);
    accepted_terminal_case(false, false);
}

#[test]
fn accepted_terminal_trailers_discard_queued_body_and_keep_header_order() {
    accepted_terminal_case(false, true);
}

#[test]
fn excess_reserved_capacity_is_reclaimed_before_end_stream_data() {
    let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.reserve_capacity(1_024);
    send.send_data(Body::tracked(64, &probe), true).unwrap();
    complete(&mut streams, &mut codec).unwrap();
    let frames = data(&output);
    assert_eq!(frames, vec![(1, vec![b'x'; 64])]);
    observed(&probe, 1);
    streams.recv_eof(false).unwrap();
}

#[test]
fn reset_discards_queued_payload_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    send.send_reset(Reason::CANCEL);
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn peer_reset_discards_queued_payload_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    streams
        .as_dyn()
        .recv_reset(frame::Reset::new(StreamId::from(1), Reason::CANCEL))
        .unwrap();
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn eof_discards_queued_payload_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    streams.recv_eof(true).unwrap();
    observed(&probe, 1);
}

#[test]
fn goaway_discards_only_unprocessed_stream_payloads_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
    let (mut later, pending) = streams
        .send_request(
            Request::builder()
                .uri("http://localhost/later")
                .body(())
                .unwrap(),
            false,
            None,
        )
        .unwrap();
    assert!(!pending);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    later.send_data(Body::tracked(96, &probe), false).unwrap();
    streams
        .as_dyn()
        .recv_go_away(&frame::GoAway::new(StreamId::from(1), Reason::NO_ERROR))
        .unwrap();
    observed(&probe, 1);
    complete(&mut streams, &mut codec).unwrap();
    observed(&probe, 2);
    assert_eq!(data(&output), vec![(0, vec![b'x'; 64])]);
    streams.recv_eof(true).unwrap();
}

#[test]
fn window_error_discards_queued_payload_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    streams
        .as_dyn()
        .recv_window_update(frame::WindowUpdate::new(StreamId::from(1), 0x7fff_ffff))
        .unwrap();
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn connection_error_discards_all_queued_payloads_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    for _ in 0..17 {
        send.send_data(Body::tracked(64, &probe), false).unwrap();
    }
    streams
        .as_dyn()
        .handle_error(Error::library_go_away(Reason::INTERNAL_ERROR));
    observed(&probe, 17);
    streams.recv_eof(true).unwrap();
}

#[test]
fn queued_owner_panic_drops_remaining_payloads_with_engine_unlocked() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    let panics = Body {
        bytes: Bytes::from_owner(Owner {
            bytes: vec![b'x'; 64],
            probe: Arc::clone(&probe),
            panic_on_drop: true,
        }),
        ..Body::default()
    };
    send.send_data(panics, false).unwrap();
    send.send_data(Body::tracked(96, &probe), false).unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        send.send_reset(Reason::CANCEL);
    }));
    assert!(result.is_err(), "controlled owner must panic");
    observed(&probe, 2);
    assert_eq!(send.capacity(), 0);
    let later = Body {
        bytes: Bytes::from_static(b"later"),
        ..Body::default()
    };
    assert!(send.send_data(later, false).is_err());
    observed(&probe, 2);
    streams.recv_eof(true).unwrap();
}

#[test]
fn settings_shrink_after_capacity_check_delays_the_write_until_credit_returns() {
    let (mut streams, mut send, probe, mut codec, output) = setup(3);
    complete(&mut streams, &mut codec).unwrap();
    send.reserve_capacity(8);
    let granted = send.capacity();
    assert_eq!(granted, 3);

    // A peer can reduce its window between observing capacity and queueing.
    let mut settings = frame::Settings::default();
    settings.set_initial_window_size(Some(0));
    streams.apply_remote_settings(&settings, false).unwrap();
    assert_eq!(send.capacity(), 0);
    send.send_data(Body::tracked(granted as usize, &probe), true)
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    assert!(data(&output).is_empty());
    observed(&probe, 0);

    settings.set_initial_window_size(Some(1));
    streams.apply_remote_settings(&settings, false).unwrap();
    complete(&mut streams, &mut codec).unwrap();
    assert_eq!(data(&output), [(0, vec![b'x'])]);
    observed(&probe, 0);

    settings.set_initial_window_size(Some(3));
    streams.apply_remote_settings(&settings, false).unwrap();
    complete(&mut streams, &mut codec).unwrap();
    assert_eq!(data(&output), [(0, vec![b'x']), (1, vec![b'x'; 2])]);
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn settings_window_error_discards_queued_payload_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    streams
        .as_dyn()
        .recv_window_update(frame::WindowUpdate::new(
            StreamId::from(1),
            0x7fff_ffff - 65_535,
        ))
        .unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    let mut settings = frame::Settings::default();
    settings.set_initial_window_size(Some(65_536));
    assert!(streams.apply_remote_settings(&settings, false).is_err());
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[derive(Clone, Copy)]
enum AdmissionChange {
    Settings,
    Eof,
    ConnectionError,
    PeerGoAway,
    LocalGoAway,
    LastLegacyId { invalid: bool },
}

fn admission_change(change: AdmissionChange) {
    let mut config = engine_config(65_535);
    config.initial_max_send_streams = 0;
    let penultimate = StreamId::from(u32::from(StreamId::MAX) - 2);
    if matches!(change, AdmissionChange::LastLegacyId { .. }) {
        config.local_next_stream_id = penultimate;
    }
    let mut streams = Streams::<Body, client::Peer>::new(config);
    let probe = || {
        Arc::new(DriverWake {
            probe: lock_probe(&streams),
            unlocked: StdMutex::new(Vec::new()),
        })
    };
    let (old, current, cancelled) = (probe(), probe(), probe());
    let request = || {
        client::PendingRequest::Explicit(Some(
            Request::post("http://localhost/test.Upload/Write")
                .body(())
                .unwrap(),
        ))
    };
    let mut pending = request();
    let mut waiter = None;
    for task in [&old, &current, &current] {
        let waker = Waker::from(task.clone());
        let cx = Context::from_waker(&waker);
        assert!(
            streams
                .poll_send_request(&mut pending, false, &cx, &mut waiter)
                .is_pending()
        );
    }
    {
        let waker = Waker::from(cancelled.clone());
        let cx = Context::from_waker(&waker);
        let mut registration = None;
        assert!(
            streams
                .poll_send_request(&mut request(), false, &cx, &mut registration)
                .is_pending()
        );
    }
    assert!(current.unlocked.lock().unwrap().is_empty());
    match change {
        AdmissionChange::Settings => {
            let mut settings = frame::Settings::default();
            settings.set_max_concurrent_streams(Some(1));
            streams.apply_remote_settings(&settings, false).unwrap();
        }
        AdmissionChange::Eof => streams.recv_eof(true).unwrap(),
        AdmissionChange::ConnectionError => {
            streams
                .as_dyn()
                .handle_error(Error::library_go_away(Reason::INTERNAL_ERROR));
        }
        AdmissionChange::PeerGoAway => {
            streams
                .as_dyn()
                .recv_go_away(&frame::GoAway::new(0.into(), Reason::NO_ERROR))
                .unwrap();
        }
        AdmissionChange::LocalGoAway => streams.as_dyn().send_go_away(0.into()),
        AdmissionChange::LastLegacyId { invalid } => {
            let post = || Request::post("http://localhost/test.Upload/Write");
            let (first, _) = streams
                .send_request(post().body(()).unwrap(), true, None)
                .unwrap();
            assert_eq!(first.stream_id(), penultimate);
            assert!(current.unlocked.lock().unwrap().is_empty());

            let last = if invalid {
                Request::post("/relative").version(http::Version::HTTP_2)
            } else {
                post()
            };
            let result = streams.send_request(last.body(()).unwrap(), true, None);
            if invalid {
                assert!(matches!(
                    result,
                    Err(SendError::User(UserError::MissingUriSchemeAndAuthority))
                ));
            } else {
                assert_eq!(result.as_ref().unwrap().0.stream_id(), StreamId::MAX);
            }
            // Neither dropping the handles nor polling the driver should be necessary.
            assert_eq!(*current.unlocked.lock().unwrap(), [true]);
        }
    }
    assert!(old.unlocked.lock().unwrap().is_empty());
    assert!(cancelled.unlocked.lock().unwrap().is_empty());
    assert_eq!(*current.unlocked.lock().unwrap(), [true]);
    let cx = Context::from_waker(Waker::noop());
    let retry = streams.poll_send_request(&mut pending, false, &cx, &mut waiter);
    match change {
        AdmissionChange::Settings => assert!(matches!(retry, Poll::Ready(Ok(_)))),
        // A local GOAWAY limits incoming streams. Our peer's limit is still zero.
        AdmissionChange::LocalGoAway => assert!(retry.is_pending()),
        AdmissionChange::LastLegacyId { .. } => {
            let Poll::Ready(Err(error)) = retry else {
                panic!("exhausted stream IDs must fail even at zero capacity");
            };
            let expected = crate::h2_backend::Error::from(UserError::OverflowedStreamId);
            assert_eq!(error.to_string(), expected.to_string());
            assert!(matches!(pending, client::PendingRequest::Explicit(Some(_))));
            streams.recv_eof(true).unwrap();
            assert_eq!(*current.unlocked.lock().unwrap(), [true]);
        }
        _ => assert!(matches!(retry, Poll::Ready(Err(_)))),
    }
}

#[test]
fn admission_change_settings() {
    admission_change(AdmissionChange::Settings);
}

#[test]
fn admission_change_eof() {
    admission_change(AdmissionChange::Eof);
}

#[test]
fn admission_change_connection_error() {
    admission_change(AdmissionChange::ConnectionError);
}

#[test]
fn admission_change_peer_go_away() {
    admission_change(AdmissionChange::PeerGoAway);
}

#[test]
fn admission_change_local_go_away() {
    admission_change(AdmissionChange::LocalGoAway);
}

#[test]
fn admission_change_last_legacy_id() {
    admission_change(AdmissionChange::LastLegacyId { invalid: false });
}

#[test]
fn admission_change_rejected_last_legacy_id() {
    admission_change(AdmissionChange::LastLegacyId { invalid: true });
}

#[test]
fn cancellation_returns_capacity_to_a_waiting_sibling_after_unlock() {
    let (mut streams, mut first, probe, mut codec, output) = setup(65_535);
    let (mut sibling, _) = streams
        .send_request(
            Request::builder()
                .uri("http://localhost/sibling")
                .body(())
                .unwrap(),
            false,
            None,
        )
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    output.bytes.lock().unwrap().clear();
    first.reserve_capacity(65_535);
    assert_eq!(first.capacity(), 65_535);
    sibling.reserve_capacity(7);
    assert_eq!(sibling.capacity(), 0);
    let waiter = Arc::new(DriverWake {
        probe,
        unlocked: StdMutex::new(Vec::new()),
    });
    let waker = Waker::from(waiter.clone());
    let cx = Context::from_waker(&waker);
    assert!(sibling.poll_capacity(&cx).is_pending());
    drop(first);
    assert!(matches!(
        sibling.poll_capacity(&cx),
        Poll::Ready(Some(Ok(7)))
    ));
    complete(&mut streams, &mut codec).unwrap();
    assert_eq!(
        *output.bytes.lock().unwrap(),
        [0, 0, 4, 3, 0, 0, 0, 0, 1, 0, 0, 0, 8]
    );
    assert_eq!(*waiter.unlocked.lock().unwrap(), [true]);
    streams.recv_eof(true).unwrap();
}

/// Queued DATA has no other wake once a sibling hands back the credit it needs.
#[test]
fn shrinking_a_reservation_wakes_the_driver_for_queued_sibling_data() {
    let (mut streams, mut first, probe, mut codec, output) = setup(65_535);
    let (mut sibling, _) = streams
        .send_request(
            Request::builder()
                .uri("http://localhost/sibling")
                .body(())
                .unwrap(),
            false,
            None,
        )
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    output.bytes.lock().unwrap().clear();
    first.reserve_capacity(65_535);
    sibling
        .send_data(Body::tracked(7, &probe), false)
        .unwrap();
    let driver = Arc::new(DriverWake {
        probe: Arc::clone(&probe),
        unlocked: StdMutex::new(Vec::new()),
    });
    let waker = Waker::from(driver.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(matches!(
        streams.poll_complete(&mut cx, &mut codec, false),
        Poll::Ready(Ok(()))
    ));
    assert!(data(&output).is_empty(), "the sibling has no credit yet");
    // Enough credit stays with the first stream, so nobody can send more.
    first.reserve_capacity(65_535);
    assert!(driver.unlocked.lock().unwrap().is_empty());
    first.reserve_capacity(0);
    assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
    assert!(matches!(
        streams.poll_complete(&mut cx, &mut codec, true),
        Poll::Ready(Ok(()))
    ));
    assert_eq!(data(&output), [(0, vec![b'x'; 7])]);
    // Returned credit that nothing is waiting for needs no connection poll.
    first.reserve_capacity(64);
    first.reserve_capacity(0);
    assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
    streams.recv_eof(true).unwrap();
}

#[test]
fn oversized_request_wakes_after_unlock_and_sends_431_before_reset() {
    use crate::h2_backend::hpack;
    use bytes::BytesMut;

    for dynamic in [false, true] {
        let mut config = engine_config(65_535);
        config.local_next_stream_id = StreamId::from(2);
        let mut streams = Streams::<Body, server::Peer>::new(config);
        let output = Arc::new(Output::default());
        let mut codec = Codec::new(Io(Arc::clone(&output)));
        let driver = Arc::new(DriverWake {
            probe: lock_probe(&streams),
            unlocked: StdMutex::new(Vec::new()),
        });
        let waker = Waker::from(driver.clone());
        assert!(matches!(
            streams.poll_complete(&mut Context::from_waker(&waker), &mut codec, false),
            Poll::Ready(Ok(()))
        ));
        let id = StreamId::from(1);
        // POST, http, /, :authority x, and a literal field over the limit.
        let head = frame::Head::new(frame::Kind::Headers, 4, id);
        let block = BytesMut::from(&b"\x83\x86\x84\x01\x01x\x00\x01y\x01z"[..]);
        let (mut request, mut payload) = frame::Headers::load(head, block).unwrap();
        request
            .load_hpack(&mut payload, 180, &mut hpack::Decoder::new(4096))
            .unwrap();
        assert!(request.is_over_size());
        if dynamic {
            streams.as_dyn().recv_headers(request).unwrap();
        } else {
            streams.recv_headers(request).unwrap();
        }
        assert!(streams.next_incoming().is_none());
        complete(&mut streams, &mut codec).unwrap();
        let wire = output.bytes.lock().unwrap();
        assert_eq!(&wire[3..9], &[1, 5, 0, 0, 0, 1]);
        let len = u32::from_be_bytes([0, wire[0], wire[1], wire[2]]) as usize;
        let head = frame::Head::new(frame::Kind::Headers, wire[4], id);
        let (mut response, mut payload) =
            frame::Headers::load(head, BytesMut::from(&wire[9..9 + len])).unwrap();
        response
            .load_hpack(&mut payload, 4096, &mut hpack::Decoder::new(4096))
            .unwrap();
        assert_eq!(
            response.pseudo().status,
            Some(http::StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE)
        );
        assert_eq!(&wire[9 + len..], &[0, 0, 4, 3, 0, 0, 0, 0, 1, 0, 0, 0, 1]);
        assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
    }
}

#[test]
fn scheduled_reset_discards_queued_payload_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
    complete(&mut streams, &mut codec).unwrap();
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    {
        let mut inner = streams.inner.lock().unwrap();
        let me = &mut *inner;
        let mut stream = me.store.resolve(send.opaque.key);
        assert!(me.actions.send.schedule_implicit_reset(
            &mut stream,
            Reason::CANCEL,
            &mut me.counts,
        ));
    }
    complete(&mut streams, &mut codec).unwrap();
    observed(&probe, 1);
    assert!(data(&output).is_empty());
    streams.recv_eof(true).unwrap();
}

fn pending_open_reset(window: u32) {
    for (end, trailers) in [(false, false), (true, false), (false, true)] {
        let (mut streams, mut send, probe, mut codec, output) = setup(window);
        assert!(send.is_pending_open());
        send.send_data(Body::tracked(64, &probe), false).unwrap();
        send.send_data(Body::tracked(0, &probe), end).unwrap();
        if trailers {
            send.send_trailers(HeaderMap::new()).unwrap();
        }
        send.send_reset(Reason::CANCEL);
        let dropped = probe.drops.load(Ordering::Acquire);
        send.send_reset(Reason::CANCEL);
        complete(&mut streams, &mut codec).unwrap();

        let bytes = output.bytes.lock().unwrap();
        let mut wire = bytes.as_slice();
        let mut kinds = Vec::new();
        while !wire.is_empty() {
            let (head, rest) = wire.split_at_checked(9).unwrap();
            let length =
                (usize::from(head[0]) << 16) | (usize::from(head[1]) << 8) | usize::from(head[2]);
            let (payload, rest) = rest.split_at_checked(length).unwrap();
            assert_eq!(u32::from_be_bytes(head[5..9].try_into().unwrap()), 1);
            kinds.push(head[3]);
            if head[3] == 3 {
                assert_eq!(payload, &u32::from(Reason::CANCEL).to_be_bytes());
            }
            wire = rest;
        }
        assert_eq!(
            kinds,
            [1, 3],
            "only opening HEADERS then RST_STREAM, window={window}, dropped before flush={dropped}"
        );
        drop(bytes);
        assert_eq!(
            dropped, 2,
            "reset releases queued DATA before the writer runs"
        );
        observed(&probe, 2);
        streams.recv_eof(true).unwrap();
    }
}

#[test]
fn pending_open_reset_preserves_headers_before_wire_reset() {
    pending_open_reset(65_535);
}

#[test]
fn pending_open_reset_does_not_wait_for_data_credit() {
    pending_open_reset(0);
}

#[test]
fn multiple_retirement_batches_preserve_one_encoded_write_and_flush() {
    let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
    for index in 0..33 {
        send.send_data(Body::tracked(64, &probe), index == 32)
            .unwrap();
    }
    complete(&mut streams, &mut codec).unwrap();
    observed(&probe, 33);
    let frames = data(&output);
    assert_eq!(frames.len(), 33);
    assert!(frames.iter().all(|(_, bytes)| bytes == &vec![b'x'; 64]));
    assert!(frames.iter().take(32).all(|(flags, _)| flags & 1 == 0));
    assert_eq!(frames.last().unwrap().0 & 1, 1);
    assert_eq!(
        output.writes.load(Ordering::Acquire),
        1,
        "retirement boundaries must not force writes"
    );
    assert_eq!(
        output.flushes.load(Ordering::Acquire),
        1,
        "retirement boundaries must not force flushes"
    );
    eprintln!(
        "retirement scratch: Bytes={} Body={}",
        std::mem::size_of::<RetiredData<Bytes>>(),
        std::mem::size_of::<RetiredData<Body>>()
    );
    streams.recv_eof(true).unwrap();
}

#[test]
fn paused_stream_does_not_strand_released_connection_credit() {
    let (mut streams, mut first, _, mut codec, output) = setup(65_535);
    let (mut paused, _) = streams
        .send_request(
            Request::builder()
                .uri("http://localhost/paused")
                .body(())
                .unwrap(),
            false,
            None,
        )
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    output.bytes.lock().unwrap().clear();
    let mut cx = Context::from_waker(Waker::noop());
    for (id, response) in [(1, &mut first.opaque), (3, &mut paused.opaque)] {
        streams
            .recv_headers(Box::new(frame::Headers::new(
                StreamId::from(id),
                frame::Pseudo::response(http::StatusCode::OK),
                HeaderMap::new(),
            )))
            .unwrap();
        assert!(matches!(response.poll_response(&cx), Poll::Ready(Ok(_))));
    }

    // Too little credit to advertise until another stream fills the window.
    streams
        .recv_data(frame::Data::new(1.into(), Bytes::from_static(b"first")))
        .unwrap();
    assert!(matches!(
        first.opaque.poll_data_released(&cx),
        Poll::Ready(Some(Ok(_)))
    ));
    assert!(matches!(
        streams.poll_complete(&mut cx, &mut codec, true),
        Poll::Ready(Ok(()))
    ));
    assert!(output.bytes.lock().unwrap().is_empty());

    for len in [16_384, 16_384, 16_384, 16_378] {
        streams
            .recv_data(frame::Data::new(3.into(), Bytes::from(vec![0; len])))
            .unwrap();
    }
    assert!(matches!(
        streams.poll_complete(&mut cx, &mut codec, true),
        Poll::Ready(Ok(()))
    ));
    assert_eq!(paused.opaque.used_recv_capacity(), 65_530);
    // Exactly one connection WINDOW_UPDATE for the five consumed bytes.
    assert_eq!(
        output.bytes.lock().unwrap().as_slice(),
        &[0, 0, 4, 8, 0, 0, 0, 0, 0, 0, 0, 0, 5]
    );
    streams.recv_eof(true).unwrap();
}

#[test]
fn partial_credit_keeps_owner_and_restores_end_stream_only_on_tail() {
    let (mut streams, mut send, probe, mut codec, output) = setup(16);
    send.send_data(Body::tracked(40, &probe), true).unwrap();
    complete(&mut streams, &mut codec).unwrap();
    observed(&probe, 0);
    let prefix = data(&output);
    assert_eq!(prefix.iter().map(|(_, b)| b.len()).sum::<usize>(), 16);
    assert!(prefix.iter().all(|(flags, _)| flags & 1 == 0));
    complete(&mut streams, &mut codec).unwrap();
    assert_eq!(data(&output), prefix, "no progress before WINDOW_UPDATE");
    streams
        .as_dyn()
        .recv_window_update(frame::WindowUpdate::new(StreamId::from(0), 24))
        .unwrap();
    streams
        .as_dyn()
        .recv_window_update(frame::WindowUpdate::new(StreamId::from(1), 24))
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    observed(&probe, 1);
    let frames = data(&output);
    assert_eq!(frames.iter().map(|(_, b)| b.len()).sum::<usize>(), 40);
    assert_eq!(frames.last().unwrap().0 & 1, 1);
    streams.recv_eof(true).unwrap();
}

/// One message is complete, and credit ends inside the other.
fn two_streams_in_one_write(reset: bool) {
    const WHOLE: usize = 60_000;
    const CUT: usize = 50_000;
    let (mut streams, mut first, probe, _, output) = setup((WHOLE + CUT) as u32);
    output.vectored.store(true, Ordering::Release);
    let mut codec = Codec::new(Io(Arc::clone(&output)));
    let (mut second, _) = streams
        .send_request(
            Request::builder()
                .uri("http://localhost/second")
                .body(())
                .unwrap(),
            false,
            None,
        )
        .unwrap();
    complete(&mut streams, &mut codec).unwrap();
    let before = output.writes.load(Ordering::Acquire);
    first
        .send_data(Body::tracked(WHOLE, &probe), false)
        .unwrap();
    second.send_data(Body::tracked(90_000, &probe), true).unwrap();

    output.full.store(true, Ordering::Release);
    let mut cx = Context::from_waker(Waker::noop());
    assert!(streams.poll_complete(&mut cx, &mut codec, true).is_pending());
    assert!(first.poll_send_drained(&cx).is_pending());
    observed(&probe, 0);
    if reset {
        second.send_reset(Reason::CANCEL);
    }
    output.full.store(false, Ordering::Release);
    complete(&mut streams, &mut codec).unwrap();
    assert!(first.poll_send_drained(&cx).is_ready());
    let sizes = || {
        let frames = data(&output);
        let bytes: usize = frames.iter().map(|(_, body)| body.len()).sum();
        (bytes, frames.iter().any(|(flags, _)| flags & 1 == 1))
    };
    assert_eq!(sizes(), (WHOLE + CUT, false));
    if reset {
        observed(&probe, 2);
    } else {
        observed(&probe, 1);
        assert_eq!(output.writes.load(Ordering::Acquire), before + 1);
        for id in [0, 3] {
            streams
                .as_dyn()
                .recv_window_update(frame::WindowUpdate::new(StreamId::from(id), 40_000))
                .unwrap();
        }
        complete(&mut streams, &mut codec).unwrap();
        observed(&probe, 2);
        assert_eq!(sizes(), (WHOLE + 90_000, true));
    }
    streams.recv_eof(true).unwrap();
}

#[test]
fn a_partial_message_resumes_after_sharing_a_write() {
    two_streams_in_one_write(false);
}

#[test]
fn a_reset_drops_only_the_unsent_tail_of_a_shared_write() {
    two_streams_in_one_write(true);
}

fn force_postflush(payload: usize, window: u32) {
    let (mut streams, mut send, probe, mut codec, output) = setup(window);
    send.send_data(Body::tracked(payload, &probe), true)
        .unwrap();
    let mut retired = RetiredData::new();
    let mut discarded = Vec::new();
    let status = {
        let mut inner = streams.inner.lock().unwrap();
        inner
            .buffer_pending(
                &streams.send_buffer,
                &mut codec,
                &mut retired,
                &mut discarded,
            )
            .unwrap()
    };
    assert_eq!(status, BufferStatus::CodecFull);
    drop(retired);
    drop(discarded);
    assert!(matches!(
        codec.flush(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
    assert!(codec.has_last_data_frame());
    observed(&probe, 0);
    let mut retired = RetiredData::new();
    let partial = {
        let mut inner = streams.inner.lock().unwrap();
        inner.reclaim_written_frames(&streams.send_buffer, &mut codec, &mut retired)
    };
    assert_eq!(
        partial,
        payload > window as usize,
        "postflush helper must inspect original tail, not exhausted HTTP2 chunk limit"
    );
    observed(&probe, 0);
    drop(retired);
    if partial {
        observed(&probe, 0);
        let prefix = data(&output);
        assert!(prefix.iter().all(|(flags, _)| flags & 1 == 0));
        let remaining = u32::try_from(payload).unwrap() - window;
        streams
            .as_dyn()
            .recv_window_update(frame::WindowUpdate::new(StreamId::from(0), remaining))
            .unwrap();
        streams
            .as_dyn()
            .recv_window_update(frame::WindowUpdate::new(StreamId::from(1), remaining))
            .unwrap();
        complete(&mut streams, &mut codec).unwrap();
    }
    observed(&probe, 1);
    let frames = data(&output);
    assert_eq!(frames.iter().map(|(_, b)| b.len()).sum::<usize>(), payload);
    assert_eq!(frames.last().unwrap().0 & 1, 1);
    streams.recv_eof(true).unwrap();
}
#[test]
fn postflush_consumed_owner_is_retired_outside_engine() {
    force_postflush(16_384, 16_384);
}
#[test]
fn postflush_partial_owner_is_requeued_with_original_eos() {
    force_postflush(20_000, 16_384);
}

#[test]
fn staging_panic_releases_previously_retired_owner_after_both_guards() {
    let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    let armed = Arc::new(AtomicBool::new(false));
    send.send_data(
        Body {
            bytes: Bytes::from_static(&[7; 64]),
            panic: Some(Arc::clone(&armed)),
            ..Body::default()
        },
        true,
    )
    .unwrap();
    armed.store(true, Ordering::Release);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        complete(&mut streams, &mut codec)
    }));
    #[cfg(not(target_os = "linux"))]
    {
        streams.inner.state.clear_poison();
        streams.send_buffer.inner.clear_poison();
    }
    assert!(
        result.is_err(),
        "controlled second frame must panic during staging"
    );
    observed(&probe, 1);
    streams.recv_eof(true).unwrap();
}

#[test]
fn io_failure_and_codec_teardown_release_retired_and_chained_owners_unlocked() {
    let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
    send.send_data(Body::tracked(64, &probe), false).unwrap();
    send.send_data(Body::tracked(16_384, &probe), true).unwrap();
    output.fail.store(true, Ordering::Release);
    assert_eq!(
        complete(&mut streams, &mut codec).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    observed(&probe, 1); // copied owner was drained before failed IO
    drop(codec); // the still-chained codec owner is reclaimed at teardown
    observed(&probe, 2);
    assert!(output.bytes.lock().unwrap().is_empty());
    streams.recv_eof(true).unwrap();
}

mod stream_credit {
    use super::*;

    type Client = Streams<Body, client::Peer>;
    type Writer = Codec<Io, Prioritized<Body>>;

    const TWO_BYTES: &[u8] = &[0, 0, 4, 8, 0, 0, 0, 0, 1, 0, 0, 0, 2];
    const FOUR_BYTES: &[u8] = &[0, 0, 4, 8, 0, 0, 0, 0, 1, 0, 0, 0, 4];

    fn flush(streams: &mut Client, codec: &mut Writer, output: &Output, expected: &[u8]) {
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(
            streams.poll_complete(&mut cx, codec, true),
            Poll::Ready(Ok(()))
        ));
        assert_eq!(output.bytes.lock().unwrap().as_slice(), expected);
        output.bytes.lock().unwrap().clear();
        // Even a forced second poll must not advertise the same credit again.
        complete(streams, codec).unwrap();
        assert!(output.bytes.lock().unwrap().is_empty());
    }

    fn partial_read() -> (Client, StreamRef<Body>, Writer, Arc<Output>) {
        let (mut streams, mut send, _, mut codec, output) = setup(65_535);
        let mut settings = frame::Settings::default();
        settings.set_initial_window_size(Some(10));
        streams.apply_local_settings(&settings).unwrap();
        complete(&mut streams, &mut codec).unwrap();
        output.bytes.lock().unwrap().clear();
        streams
            .recv_headers(Box::new(frame::Headers::new(
                1.into(),
                frame::Pseudo::response(http::StatusCode::OK),
                HeaderMap::new(),
            )))
            .unwrap();
        let cx = Context::from_waker(Waker::noop());
        assert!(matches!(send.opaque.poll_response(&cx), Poll::Ready(Ok(_))));
        streams
            .recv_data(frame::Data::new(1.into(), Bytes::from_static(b"abcd")))
            .unwrap();
        assert!(matches!(
            send.opaque.poll_data(&cx),
            Poll::Ready(Some(Ok(_)))
        ));
        // The peer still has six bytes. Releasing two is below the threshold of three.
        send.opaque.release_capacity(2).unwrap();
        assert_eq!(send.opaque.used_recv_capacity(), 2);
        flush(&mut streams, &mut codec, &output, &[]);
        (streams, send, codec, output)
    }

    #[test]
    fn paused_reader_does_not_strand_credit_when_peer_fills_the_window() {
        let (mut streams, send, mut codec, output) = partial_read();
        streams
            .recv_data(frame::Data::new(1.into(), Bytes::from_static(b"efghij")))
            .unwrap();
        assert_eq!(send.opaque.used_recv_capacity(), 8);
        flush(&mut streams, &mut codec, &output, TWO_BYTES);
        streams
            .recv_data(frame::Data::new(1.into(), Bytes::from_static(b"kl")))
            .unwrap();
        assert_eq!(send.opaque.used_recv_capacity(), 10);
        flush(&mut streams, &mut codec, &output, &[]);
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn shrinking_window_reaches_threshold_and_coalesces_updates() {
        // The first byte lowers the threshold to floor(5 / 2) = 2. Further
        // DATA before the poll coalesces, and END_STREAM cancels the update.
        for (count, end) in [(1, false), (3, false), (1, true)] {
            let (mut streams, send, mut codec, output) = partial_read();
            for _ in 0..count {
                streams
                    .recv_data(frame::Data::new(1.into(), Bytes::from_static(b"x")))
                    .unwrap();
            }
            if end {
                let mut fin = frame::Data::new(1.into(), Bytes::new());
                fin.set_end_stream(true);
                streams.recv_data(fin).unwrap();
            }
            assert_eq!(send.opaque.used_recv_capacity(), 2 + count);
            let expected = if end { &[] } else { TWO_BYTES };
            flush(&mut streams, &mut codec, &output, expected);
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn padding_is_returned_once_and_terminal_streams_need_no_credit() {
        for (padded, end) in [(true, false), (true, true), (false, true)] {
            let (mut streams, send, mut codec, output) = partial_read();
            let mut data = if padded {
                frame::Data::load(
                    frame::Head::new(frame::Kind::Data, 0x8, 1.into()),
                    Bytes::from_static(&[1, b'e', b'f', b'g', b'h', 0]),
                )
                .unwrap()
            } else {
                frame::Data::new(1.into(), Bytes::from_static(b"efghij"))
            };
            data.set_end_stream(end);
            streams.recv_data(data).unwrap();
            assert_eq!(send.opaque.used_recv_capacity(), if padded { 6 } else { 8 });
            let expected = if end { &[] } else { FOUR_BYTES };
            flush(&mut streams, &mut codec, &output, expected);
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn settings_reduction_also_rechecks_partial_credit() {
        for window in [4, 3] {
            let (mut streams, send, mut codec, output) = partial_read();
            let mut settings = frame::Settings::default();
            settings.set_initial_window_size(Some(window));
            streams.apply_local_settings(&settings).unwrap();
            // The peer has zero or negative credit before the update.
            assert_eq!(send.opaque.used_recv_capacity(), 2);
            flush(&mut streams, &mut codec, &output, TWO_BYTES);
            streams.recv_eof(true).unwrap();
        }
    }
}
enum FinishStream {
    Headers,
    Data,
    PeerReset,
    LocalReset,
    Drop,
}

fn release_admission(end: FinishStream) {
    let mut config = engine_config(65_535);
    config.initial_max_send_streams = 1;
    let mut streams = Streams::<Body, client::Peer>::new(config);
    let mut codec = Codec::new(Io(Arc::new(Output::default())));
    let call = || {
        Request::post("http://localhost/test.Rpc/Read")
            .body(())
            .unwrap()
    };
    let (mut first, _) = streams.send_request(call(), true, None).unwrap();
    complete(&mut streams, &mut codec).unwrap();
    let task = Arc::new(DriverWake {
        probe: lock_probe(&streams),
        unlocked: StdMutex::new(Vec::new()),
    });
    let waker = Waker::from(task.clone());
    let cx = Context::from_waker(&waker);
    let mut pending = client::PendingRequest::Explicit(Some(call()));
    let mut waiter = None;
    assert!(
        streams
            .poll_send_request(&mut pending, true, &cx, &mut waiter)
            .is_pending()
    );
    let id = StreamId::from(1);
    match end {
        FinishStream::Headers => queued_response_for_future(&mut streams),
        FinishStream::Data => {
            let head = frame::Headers::new(
                id,
                frame::Pseudo::response(http::StatusCode::OK),
                HeaderMap::new(),
            );
            streams.as_dyn().recv_headers(Box::new(head)).unwrap();
            streams
                .as_dyn()
                .recv_data(frame::Data::new(id, Bytes::from_static(b"x")))
                .unwrap();
            assert!(task.unlocked.lock().unwrap().is_empty());
            assert!(
                streams
                    .poll_send_request(&mut pending, true, &cx, &mut waiter)
                    .is_pending()
            );
            let mut data = frame::Data::new(id, Bytes::from_static(b"y"));
            data.set_end_stream(true);
            streams.as_dyn().recv_data(data).unwrap();
        }
        FinishStream::PeerReset => streams
            .as_dyn()
            .recv_reset(frame::Reset::new(id, Reason::CANCEL))
            .unwrap(),
        FinishStream::LocalReset => first.send_reset(Reason::CANCEL),
        FinishStream::Drop => drop(first),
    }
    complete(&mut streams, &mut codec).unwrap();
    assert_eq!(*task.unlocked.lock().unwrap(), [true]);
    let Poll::Ready(Ok((second, _, _))) =
        streams.poll_send_request(&mut pending, true, &cx, &mut waiter)
    else {
        panic!("terminal stream did not release the slot");
    };
    assert_eq!(second.stream_id(), StreamId::from(3));
    streams.recv_eof(true).unwrap();
}

#[test]
fn admission_release_headers() {
    release_admission(FinishStream::Headers);
}

#[test]
fn admission_release_data() {
    release_admission(FinishStream::Data);
}

#[test]
fn admission_release_peer_reset() {
    release_admission(FinishStream::PeerReset);
}

#[test]
fn admission_release_local_reset() {
    release_admission(FinishStream::LocalReset);
}

#[test]
fn admission_release_drop() {
    release_admission(FinishStream::Drop);
}

mod stream_wake {
    use super::*;
    use std::future::{Future, poll_fn};
    use std::task::Wake;

    // A synchronous executor can poll the same stream from Wake::wake.
    // Record locked callbacks without reentering so failures cannot deadlock.
    struct Inline {
        probe: Arc<Probe>,
        future: StdMutex<Pin<Box<dyn Future<Output = ()> + std::marker::Send>>>,
        polls: StdMutex<Vec<Option<Poll<()>>>>,
    }

    impl Inline {
        fn park(
            probe: Arc<Probe>,
            future: impl Future<Output = ()> + std::marker::Send + 'static,
        ) -> Arc<Self> {
            let task = Arc::new(Self {
                probe,
                future: StdMutex::new(Box::pin(future)),
                polls: StdMutex::new(Vec::new()),
            });
            assert!(task.poll_once().is_pending());
            task
        }

        fn poll_once(self: &Arc<Self>) -> Poll<()> {
            let waker = Waker::from(self.clone());
            self.future
                .try_lock()
                .unwrap()
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
        }
    }

    impl Wake for Inline {
        fn wake(self: Arc<Self>) {
            let result = (self.probe.available)().then(|| self.poll_once());
            self.polls.lock().unwrap().push(result);
        }
    }

    fn receive(park_before_headers: bool) {
        for dynamic in [false, true] {
            let (mut streams, send, probe, mut codec, _) = setup(65_535);
            complete(&mut streams, &mut codec).unwrap();
            let response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
            let mut headers = || {
                let mut head = frame::Headers::response_boxed(
                    1.into(),
                    http::StatusCode::OK,
                    HeaderMap::new(),
                );
                if dynamic {
                    head.preset_stock_response();
                    streams.as_dyn().recv_headers(head).unwrap();
                } else {
                    streams.recv_headers(head).unwrap();
                }
            };
            if !park_before_headers {
                headers();
            }
            let task = Inline::park(probe, async move {
                let mut body = response.await.unwrap().into_body();
                assert_eq!(body.data().await.unwrap().unwrap(), b"abc"[..]);
                body.flow_control().release_capacity(3).unwrap();
                assert_eq!(body.trailers().await.unwrap().unwrap()["grpc-status"], "0");
            });
            if park_before_headers {
                headers();
                assert_eq!(*task.polls.lock().unwrap(), [Some(Poll::Pending)]);
            }
            let data = frame::Data::new(1.into(), Bytes::from_static(b"abc"));
            if dynamic {
                streams.as_dyn().recv_data(data).unwrap();
            } else {
                streams.recv_data(data).unwrap();
            }
            assert_eq!(
                task.polls.lock().unwrap().last(),
                Some(&Some(Poll::Pending))
            );
            let mut trailers = HeaderMap::new();
            trailers.insert("grpc-status", "0".parse().unwrap());
            streams
                .recv_headers(frame::Headers::trailers_boxed(1.into(), trailers))
                .unwrap();
            let expected = [
                Some(Poll::Pending),
                Some(Poll::Pending),
                Some(Poll::Ready(())),
            ];
            let skip = usize::from(!park_before_headers);
            assert_eq!(*task.polls.lock().unwrap(), expected[skip..]);
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn headers_wake_a_response_future_that_immediately_waits_for_data() {
        receive(true);
    }

    #[test]
    fn data_wakes_a_reader_that_immediately_waits_for_trailers() {
        receive(false);
    }

    #[test]
    fn resets_wake_the_waiting_response_after_queue_cleanup() {
        for remote in [true, false] {
            let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
            complete(&mut streams, &mut codec).unwrap();
            let response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
            let task = Inline::park(probe, async move {
                assert_eq!(response.await.unwrap_err().reason(), Some(Reason::CANCEL));
            });
            if remote {
                streams
                    .as_dyn()
                    .recv_reset(frame::Reset::new(1.into(), Reason::CANCEL))
                    .unwrap();
            } else {
                send.send_reset(Reason::CANCEL);
            }
            assert_eq!(*task.polls.lock().unwrap(), [Some(Poll::Ready(()))]);
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn eof_wakes_every_pending_response_once() {
        let mut streams = Streams::<Body, client::Peer>::new(engine_config(65_535));
        let mut codec = Codec::new(Io(Arc::new(Output::default())));
        let mut tasks = Vec::new();
        for _ in 0..12 {
            let request = Request::post("http://localhost/read").body(()).unwrap();
            let (send, _) = streams.send_request(request, true, None).unwrap();
            let response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
            tasks.push(Inline::park(lock_probe(&streams), async move {
                assert!(response.await.is_err());
            }));
        }
        complete(&mut streams, &mut codec).unwrap();
        streams.recv_eof(true).unwrap();
        for task in tasks {
            assert_eq!(*task.polls.lock().unwrap(), [Some(Poll::Ready(()))]);
        }
    }

    #[test]
    fn either_window_can_resume_a_waiting_sender() {
        for ids in [[0, 1], [1, 0]] {
            let (mut streams, send, probe, mut codec, _) = setup(0);
            complete(&mut streams, &mut codec).unwrap();
            let mut send = crate::h2_backend::SendStream::new(send);
            send.reserve_capacity(7);
            let task = Inline::park(probe, async move {
                let capacity = poll_fn(|cx| send.poll_capacity(cx)).await;
                assert_eq!(capacity.unwrap().unwrap(), 7);
            });
            for id in ids {
                streams
                    .as_dyn()
                    .recv_window_update(frame::WindowUpdate::new(id.into(), 7))
                    .unwrap();
            }
            assert_eq!(*task.polls.lock().unwrap(), [Some(Poll::Ready(()))]);
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn opening_a_stream_releases_the_pending_sender() {
        let (mut streams, send, probe, mut codec, _) = setup(65_535);
        let waiter = Arc::new(DriverWake {
            probe,
            unlocked: StdMutex::new(Vec::new()),
        });
        let waker = Waker::from(waiter.clone());
        let cx = Context::from_waker(&waker);
        assert!(
            streams
                .poll_pending_open(&cx, Some(&send.opaque))
                .is_pending()
        );
        complete(&mut streams, &mut codec).unwrap();
        assert_eq!(*waiter.unlocked.lock().unwrap(), [true]);
        assert!(matches!(
            streams.poll_pending_open(&cx, Some(&send.opaque)),
            Poll::Ready(Ok(()))
        ));
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn sending_data_wakes_the_driver_after_queueing() {
        let (mut streams, mut send, probe, mut codec, output) = setup(65_535);
        let driver = Arc::new(DriverWake {
            probe,
            unlocked: StdMutex::new(Vec::new()),
        });
        let waker = Waker::from(driver.clone());
        let mut cx = Context::from_waker(&waker);
        assert!(matches!(
            streams.poll_complete(&mut cx, &mut codec, false),
            Poll::Ready(Ok(()))
        ));
        send.send_data(
            Body {
                bytes: Bytes::from_static(b"abc"),
                ..Body::default()
            },
            true,
        )
        .unwrap();
        assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
        complete(&mut streams, &mut codec).unwrap();
        assert_eq!(data(&output), [(1, b"abc".to_vec())]);
        streams.recv_eof(true).unwrap();
    }
}

mod replace_waiter {
    use super::*;

    struct Previous {
        probe: Arc<Probe>,
        woken: Arc<AtomicBool>,
    }

    impl std::task::Wake for Previous {
        fn wake(self: Arc<Self>) {
            self.woken.store(true, Ordering::Release);
        }
    }

    impl Drop for Previous {
        fn drop(&mut self) {
            self.probe.drops.fetch_add(1, Ordering::AcqRel);
            if (self.probe.available)() {
                self.probe.unlocked.fetch_add(1, Ordering::AcqRel);
            }
        }
    }

    fn previous(probe: &Arc<Probe>, woken: &Arc<AtomicBool>) -> Waker {
        Waker::from(Arc::new(Previous {
            probe: probe.clone(),
            woken: woken.clone(),
        }))
    }

    #[test]
    fn clean_client_retirement_releases_stale_tasks_after_unlock() {
        let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        let woken = Arc::new(AtomicBool::new(false));
        // A successful drain can leave a reset registration behind.
        assert!(matches!(
            send.poll_send_drained(&Context::from_waker(&previous(&probe, &woken))),
            Poll::Ready(Ok(()))
        ));
        assert!(
            send.opaque
                .poll_pushed(&Context::from_waker(&previous(&probe, &woken)))
                .is_pending()
        );
        send.send_data(Body::default(), true).unwrap();
        complete(&mut streams, &mut codec).unwrap();
        queued_response_for_future(&mut streams);
        observed(&probe, 0);
        drop(send);
        observed(&probe, 2);
        assert!(!woken.load(Ordering::Acquire));
    }

    #[test]
    fn clean_server_retirement_releases_stale_task_after_unlock() {
        let mut config = engine_config(65_535);
        config.local_next_stream_id = StreamId::from(2);
        let mut streams = Streams::<Body, server::Peer>::new(config);
        let request = Request::post("http://localhost/test.Rpc/Read")
            .body(())
            .unwrap();
        streams
            .recv_headers(
                client::Peer::convert_send_message(1.into(), request, None, true).unwrap(),
            )
            .unwrap();
        let (mut send, _) = streams.next_incoming().unwrap();
        let probe = lock_probe(&streams);
        let woken = Arc::new(AtomicBool::new(false));
        assert!(
            send.poll_reset(
                &Context::from_waker(&previous(&probe, &woken)),
                proto::PollReset::AwaitingHeaders,
            )
            .is_pending()
        );
        send.send_response(Response::new(()), true).unwrap();
        // With no handles left, buffering the last HEADERS removes the slot.
        drop(send);
        observed(&probe, 0);
        let mut codec = Codec::new(Io(Arc::new(Output::default())));
        complete(&mut streams, &mut codec).unwrap();
        observed(&probe, 1);
        assert!(!woken.load(Ordering::Acquire));
    }

    fn replace(probe: Arc<Probe>, mut poll: impl FnMut(&mut Context<'_>)) -> Arc<DriverWake> {
        let woken = Arc::new(AtomicBool::new(false));
        {
            let previous = previous(&probe, &woken);
            poll(&mut Context::from_waker(&previous));
        }
        // Only the engine owns the old registration. Its final Drop may
        // reenter either lock synchronously.
        observed(&probe, 0);
        let current = Arc::new(DriverWake {
            probe: probe.clone(),
            unlocked: StdMutex::new(Vec::new()),
        });
        let waker = Waker::from(current.clone());
        for _ in 0..2 {
            poll(&mut Context::from_waker(&waker));
            observed(&probe, 1);
            assert!(!woken.load(Ordering::Acquire));
            assert!(current.unlocked.lock().unwrap().is_empty());
        }
        current
    }

    #[test]
    fn response_then_body_go_only_to_the_current_reader() {
        let (mut streams, send, probe, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        let mut response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
        let headers = replace(probe, |cx| {
            assert!(Pin::new(&mut response).poll(cx).is_pending())
        });
        streams
            .recv_headers(frame::Headers::response_boxed(
                1.into(),
                http::StatusCode::OK,
                HeaderMap::new(),
            ))
            .unwrap();
        assert_eq!(*headers.unlocked.lock().unwrap(), [true]);
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(Ok(response)) = Pin::new(&mut response).poll(&mut cx) else {
            panic!("current reader did not receive the response");
        };
        let mut body = response.into_body();
        let reader = replace(lock_probe(&streams), |cx| {
            assert!(body.poll_data(cx).is_pending())
        });
        streams
            .recv_data(frame::Data::new(1.into(), Bytes::from_static(b"abc")))
            .unwrap();
        assert_eq!(*reader.unlocked.lock().unwrap(), [true]);
        assert_eq!(body.flow_control().used_capacity(), 3);
        assert!(
            matches!(body.poll_data_released(&mut cx), Poll::Ready(Some(Ok(bytes))) if bytes == b"abc"[..])
        );
        assert_eq!(body.flow_control().used_capacity(), 0);
        let trailers = replace(lock_probe(&streams), |cx| {
            assert!(body.poll_trailers(cx).is_pending())
        });
        streams
            .recv_headers(frame::Headers::trailers_boxed(1.into(), HeaderMap::new()))
            .unwrap();
        assert_eq!(*trailers.unlocked.lock().unwrap(), [true]);
        assert!(matches!(
            body.poll_trailers(&mut cx),
            Poll::Ready(Ok(Some(_)))
        ));
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn a_replaced_sender_keeps_its_reservation() {
        let (mut streams, mut send, probe, mut codec, _) = setup(0);
        complete(&mut streams, &mut codec).unwrap();
        send.reserve_capacity(7);
        let sender = replace(probe, |cx| assert!(send.poll_capacity(cx).is_pending()));
        for id in [1, 0] {
            streams
                .as_dyn()
                .recv_window_update(frame::WindowUpdate::new(id.into(), 7))
                .unwrap();
        }
        assert_eq!(*sender.unlocked.lock().unwrap(), [true]);
        assert_eq!(send.capacity(), 7);
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn drain_replaces_both_the_reset_and_drain_registrations() {
        let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        send.send_data(
            Body {
                bytes: Bytes::from_static(b"abc"),
                ..Body::default()
            },
            false,
        )
        .unwrap();
        let drain = replace(probe, |cx| assert!(send.poll_send_drained(cx).is_pending()));
        complete(&mut streams, &mut codec).unwrap();
        assert_eq!(*drain.unlocked.lock().unwrap(), [true]);
        assert!(matches!(
            send.poll_send_drained(&Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(()))
        ));
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn changing_driver_tasks_preserves_the_next_write_wake() {
        let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
        let driver = replace(probe, |cx| {
            assert!(matches!(
                streams.poll_complete(cx, &mut codec, false),
                Poll::Ready(Ok(()))
            ));
        });
        send.send_data(Body::default(), true).unwrap();
        assert_eq!(*driver.unlocked.lock().unwrap(), [true]);
        complete(&mut streams, &mut codec).unwrap();
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn pending_push_reader_only_wakes_on_eof() {
        let (mut streams, mut send, probe, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        let push = replace(probe, |cx| {
            assert!(send.opaque.poll_pushed(cx).is_pending())
        });
        streams.recv_eof(true).unwrap();
        assert_eq!(*push.unlocked.lock().unwrap(), [true]);
    }

    fn request() -> client::PendingRequest<'static> {
        client::PendingRequest::Explicit(Some(
            Request::post("http://localhost/read").body(()).unwrap(),
        ))
    }

    #[allow(unsafe_code, reason = "Wake does not expose the waker clone callback")]
    fn probe_waker_clone<T>(
        peer: Streams<Body, client::Peer>,
        on_first_clone: fn(&mut Streams<Body, client::Peer>),
        poll: impl FnOnce(&mut Context<'_>) -> T,
    ) -> (T, usize) {
        use std::task::{RawWaker, RawWakerVTable};

        struct Check {
            peer: Streams<Body, client::Peer>,
            on_first_clone: fn(&mut Streams<Body, client::Peer>),
            clones: usize,
            engine_free: bool,
            buffer_free: bool,
        }
        thread_local! {
            static CHECK: Cell<Option<Check>> = const { Cell::new(None) };
        }

        fn on_clone(_: *const ()) -> RawWaker {
            if let Some(mut check) = CHECK.take() {
                check.clones += 1;
                check.engine_free &= available(&check.peer.inner.state);
                check.buffer_free &= available(&check.peer.send_buffer.inner);
                if check.clones == 1 && check.engine_free && check.buffer_free {
                    (check.on_first_clone)(&mut check.peer);
                }
                // Even dropping the peer needs the engine mutex. Defer
                // destruction and assertions until poll has returned.
                CHECK.set(Some(check));
            }
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(on_clone, |_| {}, |_| {}, |_| {});

        // SAFETY: All callbacks ignore the null data pointer. Clones share
        // the static table, own no resources and access only thread-local
        // state. Wake and drop are no-ops on every thread.
        let waker = unsafe { Waker::new(std::ptr::null(), &VTABLE) };
        CHECK.set(Some(Check {
            peer,
            on_first_clone,
            clones: 0,
            engine_free: true,
            buffer_free: true,
        }));
        let result = poll(&mut Context::from_waker(&waker));
        let check = CHECK.take().unwrap();
        assert!(check.engine_free, "waker cloned under the stream mutex");
        assert!(
            check.buffer_free,
            "waker cloned under the send-buffer mutex"
        );
        (result, check.clones)
    }

    fn park_previous_reader(
        response: &mut client::ResponseFuture,
        probe: &Arc<Probe>,
    ) -> Arc<AtomicBool> {
        let woken = Arc::new(AtomicBool::new(false));
        {
            let old = previous(probe, &woken);
            let mut cx = Context::from_waker(&old);
            assert!(Pin::new(response).poll(&mut cx).is_pending());
        }
        // Only the engine owns the old registration now.
        observed(probe, 0);
        woken
    }

    fn response_during_clone(
        event: fn(&mut Streams<Body, client::Peer>),
        check: impl Fn(&client::ResponseFuture, <client::ResponseFuture as std::future::Future>::Output),
    ) {
        for replace in [false, true] {
            let (mut streams, send, probe, mut codec, _) = setup(65_535);
            complete(&mut streams, &mut codec).unwrap();
            let mut response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
            let previous = replace.then(|| park_previous_reader(&mut response, &probe));
            // The peer supplies the only event while the new task is being
            // cloned. No later frame will wake a missed registration.
            let (result, clones) = probe_waker_clone(streams.clone(), event, |cx| {
                Pin::new(&mut response).poll(cx)
            });
            assert_eq!(clones, 1);
            let Poll::Ready(result) = result else {
                panic!("response missed the event delivered during clone");
            };
            check(&response, result);
            if let Some(woken) = previous {
                observed(&probe, 1);
                assert!(!woken.load(Ordering::Acquire));
            }
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn response_rechecks_headers_received_by_waker_clone() {
        response_during_clone(queued_response_for_future, |_, result| {
            assert_eq!(result.unwrap().status(), http::StatusCode::OK);
        });
    }

    fn reset_response(peer: &mut Streams<Body, client::Peer>) {
        peer.as_dyn()
            .recv_reset(frame::Reset::new(1.into(), Reason::CANCEL))
            .unwrap();
    }

    #[test]
    fn response_rechecks_reset_received_by_waker_clone() {
        response_during_clone(reset_response, |response, result| {
            let error = result.unwrap_err();
            assert!(error.is_reset() && error.is_remote());
            assert_eq!(error.reason(), Some(Reason::CANCEL));
            assert_eq!(response.stream_id().as_u32(), 1);
        });
    }

    #[test]
    fn reset_wakes_only_the_current_response_reader() {
        let (mut streams, send, probe, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        let mut response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
        let reader = replace(probe, |cx| {
            assert!(Pin::new(&mut response).poll(cx).is_pending())
        });
        reset_response(&mut streams);
        assert_eq!(*reader.unlocked.lock().unwrap(), [true]);
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(Err(error)) = Pin::new(&mut response).poll(&mut cx) else {
            panic!("current reader missed the reset");
        };
        assert_eq!(error.reason(), Some(Reason::CANCEL));
        streams.recv_eof(true).unwrap();
        assert_eq!(*reader.unlocked.lock().unwrap(), [true]);
    }

    #[test]
    fn ready_response_skips_waker_clone() {
        let (mut streams, send, _, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        let mut response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
        queued_response_for_future(&mut streams);
        let (result, clones) = probe_waker_clone(
            streams.clone(),
            |_| {},
            |cx| Pin::new(&mut response).poll(cx),
        );
        assert_eq!(clones, 0);
        assert!(matches!(result, Poll::Ready(Ok(_))));
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn pending_response_reuses_one_waker_clone_after_migration() {
        let (mut streams, send, probe, mut codec, _) = setup(65_535);
        complete(&mut streams, &mut codec).unwrap();
        let mut response = client::ResponseFuture::from_test_stream(send.clone_to_opaque());
        let woken = park_previous_reader(&mut response, &probe);
        // Migration releases the previous task outside both locks. Another
        // poll by the same task needs no clone.
        let ((), clones) = probe_waker_clone(
            streams.clone(),
            |_| {},
            |cx| {
                for _ in 0..2 {
                    assert!(Pin::new(&mut response).poll(cx).is_pending());
                    observed(&probe, 1);
                }
            },
        );
        assert_eq!(clones, 1);
        queued_response_for_future(&mut streams);
        assert!(!woken.load(Ordering::Acquire));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(
            Pin::new(&mut response).poll(&mut cx),
            Poll::Ready(Ok(_))
        ));
        streams.recv_eof(true).unwrap();
    }

    #[test]
    fn admission_rechecks_capacity_opened_by_waker_clone() {
        fn open_slot(peer: &mut Streams<Body, client::Peer>) {
            let mut settings = frame::Settings::default();
            settings.set_max_concurrent_streams(Some(1));
            peer.apply_remote_settings(&settings, false).unwrap();
        }
        for replace in [false, true] {
            let mut config = engine_config(65_535);
            config.initial_max_send_streams = 0;
            let mut streams = Streams::<Body, client::Peer>::new(config);
            let mut pending = request();
            let mut waiter = None;
            if replace {
                let cx = Context::from_waker(Waker::noop());
                assert!(
                    streams
                        .poll_send_request(&mut pending, true, &cx, &mut waiter)
                        .is_pending()
                );
            }
            let (result, clones) = probe_waker_clone(streams.clone(), open_slot, |cx| {
                streams.poll_send_request(&mut pending, true, cx, &mut waiter)
            });
            assert_eq!(clones, 1);
            let Poll::Ready(Ok((send, _, _))) = result else {
                panic!("admission missed the slot opened during clone");
            };
            assert_eq!(send.stream_id(), StreamId::from(1));
            streams.recv_eof(true).unwrap();
        }
    }

    #[test]
    fn admission_replacement_can_open_capacity_from_drop() {
        struct OpenSlot {
            probe: Arc<Probe>,
            peer: std::sync::Weak<StdMutex<Streams<Body, client::Peer>>>,
            woken: Arc<AtomicBool>,
        }

        impl std::task::Wake for OpenSlot {
            fn wake(self: Arc<Self>) {
                self.woken.store(true, Ordering::Release);
            }
        }

        impl Drop for OpenSlot {
            fn drop(&mut self) {
                self.probe.drops.fetch_add(1, Ordering::AcqRel);
                if (self.probe.available)() {
                    self.probe.unlocked.fetch_add(1, Ordering::AcqRel);
                    let mut settings = frame::Settings::default();
                    settings.set_max_concurrent_streams(Some(1));
                    let peer = self.peer.upgrade().unwrap();
                    peer.lock()
                        .unwrap()
                        .apply_remote_settings(&settings, false)
                        .unwrap();
                }
            }
        }

        let mut config = engine_config(65_535);
        config.initial_max_send_streams = 0;
        let mut streams = Streams::<Body, client::Peer>::new(config);
        let peer = Arc::new(StdMutex::new(streams.clone()));
        let probe = lock_probe(&streams);
        let woken = Arc::new(AtomicBool::new(false));
        let old = Waker::from(Arc::new(OpenSlot {
            probe: probe.clone(),
            peer: Arc::downgrade(&peer),
            woken: woken.clone(),
        }));
        let mut pending = request();
        let mut waiter = None;
        assert!(
            streams
                .poll_send_request(&mut pending, true, &Context::from_waker(&old), &mut waiter)
                .is_pending()
        );
        drop(old);
        observed(&probe, 0);

        // Drop can make the slot available before this poll returns Pending.
        // The replacement must already own the registration at that point.
        let current = Arc::new(DriverWake {
            probe: lock_probe(&streams),
            unlocked: StdMutex::new(Vec::new()),
        });
        let waker = Waker::from(current.clone());
        let cx = Context::from_waker(&waker);
        assert!(
            streams
                .poll_send_request(&mut pending, true, &cx, &mut waiter)
                .is_pending()
        );
        observed(&probe, 1);
        assert!(!woken.load(Ordering::Acquire));
        assert_eq!(*current.unlocked.lock().unwrap(), [true]);

        let Poll::Ready(Ok((send, _, _))) =
            streams.poll_send_request(&mut pending, true, &cx, &mut waiter)
        else {
            panic!("replacement missed the newly available slot");
        };
        assert_eq!(send.stream_id(), StreamId::from(1));
        streams.recv_eof(true).unwrap();
        assert_eq!(*current.unlocked.lock().unwrap(), [true]);
    }

    #[test]
    fn admission_replacement_preserves_cancellation_and_uncontended_setup() {
        let mut config = engine_config(65_535);
        config.initial_max_send_streams = 1;
        let mut streams = Streams::<Body, client::Peer>::new(config);
        let mut codec = Codec::new(Io(Arc::new(Output::default())));
        let mut waiter = None;
        let cx = Context::from_waker(Waker::noop());
        let Poll::Ready(Ok((_send, _response, _))) =
            streams.poll_send_request(&mut request(), true, &cx, &mut waiter)
        else {
            panic!("first request should fit");
        };
        assert!(waiter.is_none());
        complete(&mut streams, &mut codec).unwrap();

        let mut pending = request();
        let current = replace(lock_probe(&streams), |cx| {
            assert!(
                streams
                    .poll_send_request(&mut pending, true, cx, &mut waiter)
                    .is_pending()
            );
        });
        drop(waiter);
        assert_eq!(Arc::strong_count(&current), 1);
        queued_response_for_future(&mut streams);
        streams.recv_eof(true).unwrap();
        assert!(current.unlocked.lock().unwrap().is_empty());
    }
}
