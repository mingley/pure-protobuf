use crate::h2_backend as h2;
use bytes::Bytes;
use h2::client::SendRequest;
use http::Request;
use std::future::Future;
use std::pin::Pin;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

type Opened = (h2::client::ResponseFuture, h2::SendStream<Bytes>);

#[derive(Debug)]
struct Frame {
    kind: u8,
    flags: u8,
    id: u32,
    payload: Vec<u8>,
}

async fn frame(peer: &mut DuplexStream) -> Frame {
    let mut header = [0; 9];
    peer.read_exact(&mut header).await.unwrap();
    let length =
        usize::from(header[0]) * 65536 + usize::from(header[1]) * 256 + usize::from(header[2]);
    assert!(length <= 16384);
    let mut payload = vec![0; length];
    peer.read_exact(&mut payload).await.unwrap();
    Frame {
        kind: header[3],
        flags: header[4],
        id: u32::from_be_bytes(header[5..9].try_into().unwrap()) & 0x7fff_ffff,
        payload,
    }
}

async fn settings(peer: &mut DuplexStream, limit: u32) {
    let mut bytes = vec![0, 0, 6, 4, 0, 0, 0, 0, 0, 0, 3];
    bytes.extend_from_slice(&limit.to_be_bytes());
    peer.write_all(&bytes).await.unwrap();
    peer.flush().await.unwrap();
    loop {
        let next = frame(peer).await;
        if next.kind == 4 && next.flags == 1 {
            break;
        }
    }
}

async fn reset(peer: &mut DuplexStream, id: u32) {
    let mut bytes = vec![0, 0, 4, 3, 0];
    bytes.extend_from_slice(&id.to_be_bytes());
    bytes.extend_from_slice(&8u32.to_be_bytes());
    peer.write_all(&bytes).await.unwrap();
    peer.flush().await.unwrap();
}

async fn quiet(peer: &mut DuplexStream) {
    while let Ok(next) = tokio::time::timeout(Duration::from_millis(30), frame(peer)).await {
        assert_eq!(next.id, 0, "unexpected stream frame: {next:?}");
    }
}

async fn headers(peer: &mut DuplexStream) -> u32 {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let next = frame(peer).await;
            if next.kind == 1 {
                return next.id;
            }
        }
    })
    .await
    .expect("HEADERS stalled")
}

async fn connection(
    limit: Option<u32>,
) -> (
    SendRequest<Bytes>,
    tokio::task::JoinHandle<()>,
    DuplexStream,
) {
    let (io, mut peer) = tokio::io::duplex(65536);
    let (send, conn) = h2::client::Builder::new()
        .initial_max_send_streams(0)
        .handshake(io)
        .await
        .unwrap();
    let driver = tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut preface = [0; 24];
    peer.read_exact(&mut preface).await.unwrap();
    assert_eq!(&preface, b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n");
    assert_eq!(frame(&mut peer).await.kind, 4);
    if let Some(limit) = limit {
        settings(&mut peer, limit).await;
    }
    (send, driver, peer)
}

fn request() -> Request<()> {
    Request::builder()
        .uri("http://localhost/probe")
        .body(())
        .unwrap()
}

async fn pending_request(
    send: &SendRequest<Bytes>,
) -> tokio::task::JoinHandle<Result<Opened, h2::Error>> {
    let mut send = send.clone();
    let (armed, wait) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let mut armed = Some(armed);
        let mut pending = Box::pin(send.send_request_when_ready(request(), true));
        std::future::poll_fn(|cx| {
            let outcome = pending.as_mut().poll(cx);
            if outcome.is_pending() {
                if let Some(armed) = armed.take() {
                    armed.send(()).unwrap();
                }
            }
            outcome
        })
        .await
    });
    wait.await.expect("future did not register while full");
    task
}

struct DropGuard(Arc<AtomicUsize>);
impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn expired_pending_request_is_untouched_and_never_allocates_stream() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    let dropped = Arc::new(AtomicUsize::new(0));
    let mut second = request();
    second
        .extensions_mut()
        .insert(Arc::new(DropGuard(dropped.clone())));
    assert!(
        tokio::time::timeout(
            Duration::from_millis(50),
            send.send_request_when_ready(second, true)
        )
        .await
        .is_err()
    );
    assert_eq!(
        dropped.load(Ordering::SeqCst),
        1,
        "pending request retained after deadline"
    );
    settings(&mut peer, 2).await;
    quiet(&mut peer).await;
    let next = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(
        headers(&mut peer).await,
        3,
        "expired request allocated a stream ID"
    );
    drop((first, next));
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn initial_settings_zero_and_growth_wake_pending_request() {
    let (send, driver, mut peer) = connection(None).await;
    let task = pending_request(&send).await;
    quiet(&mut peer).await;
    settings(&mut peer, 0).await;
    quiet(&mut peer).await;
    assert!(!task.is_finished());
    settings(&mut peer, 1).await;
    let opened = task.await.unwrap().unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    drop(opened);
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn shrink_below_active_count_does_not_admit_another_request() {
    let (mut send, driver, mut peer) = connection(Some(2)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    let second = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 3);
    let task = pending_request(&send).await;
    settings(&mut peer, 1).await;
    reset(&mut peer, 1).await;
    quiet(&mut peer).await;
    assert!(!task.is_finished(), "one active stream still consumes cap1");
    reset(&mut peer, 3).await;
    let next = task.await.unwrap().unwrap();
    assert_eq!(headers(&mut peer).await, 5);
    drop((first, second, next));
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn many_waiters_wake_without_oversubscribing_capacity() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    let mut tasks = Vec::new();
    for _ in 0..8 {
        tasks.push(pending_request(&send).await);
    }
    settings(&mut peer, 3).await;
    let mut ids = vec![headers(&mut peer).await, headers(&mut peer).await];
    quiet(&mut peer).await;
    assert_eq!(tasks.iter().filter(|t| t.is_finished()).count(), 2);
    settings(&mut peer, 9).await;
    for _ in 0..6 {
        ids.push(headers(&mut peer).await);
    }
    ids.sort_unstable();
    assert_eq!(ids, (3..=17).step_by(2).collect::<Vec<_>>());
    let mut opened = vec![first];
    for task in tasks {
        opened.push(task.await.unwrap().unwrap());
    }
    drop(opened);
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn admission_survives_cancellation_and_refill_at_capacity_one() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);

    let mut live = Vec::new();
    let mut canceled = Vec::new();
    for _ in 0..3 {
        live.push(pending_request(&send).await);
        canceled.push(pending_request(&send).await);
    }
    // Join each cancellation before refilling its slot while stream 1 is open.
    for task in canceled {
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        live.push(pending_request(&send).await);
    }
    quiet(&mut peer).await;
    assert!(live.iter().all(|task| !task.is_finished()));

    let mut id = 1;
    for admitted in 1..=live.len() {
        reset(&mut peer, id).await;
        id += 2;
        assert_eq!(headers(&mut peer).await, id);
        quiet(&mut peer).await;
        assert_eq!(live.iter().filter(|t| t.is_finished()).count(), admitted);
    }
    for task in live {
        drop(task.await.unwrap().unwrap());
    }
    drop(first);
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn connection_death_wakes_even_a_zero_capacity_waiter() {
    let (send, driver, peer) = connection(Some(0)).await;
    let pending = pending_request(&send).await;
    drop(peer);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    driver.abort();
}

// Unique task ownership measures cancellation retention; the counter also
// makes Wake observable without relying on a static noop waker.
struct WakeGuard(Arc<AtomicUsize>);
impl Wake for WakeGuard {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test(start_paused = true)]
async fn waiting_requests_open_streams_in_arrival_order() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let mut opened = vec![send.send_request_when_ready(request(), true).await.unwrap()];
    assert_eq!(headers(&mut peer).await, 1);
    let mut waiting = Vec::new();
    for _ in 0..32 {
        waiting.push(pending_request(&send).await);
    }
    for (n, oldest) in waiting.into_iter().enumerate() {
        let id = u32::try_from(2 * n + 1).unwrap();
        // A newcomer polled in the same turn as the release cannot jump in.
        let late = pending_request(&send).await;
        reset(&mut peer, id).await;
        assert_eq!(headers(&mut peer).await, id + 2);
        opened.push(
            tokio::time::timeout(Duration::from_millis(1), oldest)
                .await
                .expect("a later request took the slot")
                .unwrap()
                .unwrap(),
        );
        assert!(!late.is_finished());
        late.abort();
        assert!(late.await.unwrap_err().is_cancelled());
    }
    drop(opened);
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn high_turnover_keeps_the_peer_limit_and_arrival_order() {
    const LIMIT: u32 = 16;
    let (send, driver, mut peer) = connection(Some(LIMIT)).await;
    let finished = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut calls = Vec::new();
    for n in 0..600 {
        let mut send = send.clone();
        let finished = finished.clone();
        calls.push(tokio::spawn(async move {
            let mut pending = send.send_request_when_ready(request(), true);
            pending.queue_ahead();
            let opened = pending.await.unwrap();
            finished.lock().unwrap().push(n);
            let _reset = opened.0.await;
        }));
        tokio::task::yield_now().await;
    }
    let mut next = 1;
    let mut closed = 1;
    while next < 1200 {
        while next < 1200 && next - closed < 2 * LIMIT {
            assert_eq!(headers(&mut peer).await, next);
            next += 2;
        }
        // Every slot is taken. A request queued ahead must stay off the wire.
        assert!(
            tokio::time::timeout(Duration::from_micros(900), headers(&mut peer))
                .await
                .is_err()
        );
        while closed < next {
            reset(&mut peer, closed).await;
            closed += 2;
        }
    }
    for call in calls {
        call.await.unwrap();
    }
    let order = finished.lock().unwrap();
    assert!(order.is_sorted(), "requests opened out of order: {order:?}");
    driver.abort();
}

/// Register with a task that is never scheduled again.
fn park(pending: Pin<&mut impl Future>) {
    let mut cx = Context::from_waker(Waker::noop());
    assert!(pending.poll(&mut cx).is_pending());
}

#[tokio::test(start_paused = true)]
async fn a_slot_held_for_an_unpolled_request_passes_on_after_the_grace_period() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    let (mut a, mut b) = (send.clone(), send.clone());
    let mut parked = Box::pin(a.send_request_when_ready(request(), true));
    park(parked.as_mut());
    let mut also_parked = Box::pin(b.send_request_when_ready(request(), true));
    park(also_parked.as_mut());
    let live = pending_request(&send).await;
    let start = tokio::time::Instant::now();
    reset(&mut peer, 1).await;
    let next = live.await.unwrap().unwrap();
    assert_eq!(headers(&mut peer).await, 3);
    assert!(start.elapsed() < Duration::from_millis(50));

    // Both kept their age. Each precedes a request that queued later.
    let late = pending_request(&send).await;
    park(parked.as_mut());
    reset(&mut peer, 3).await;
    let resumed = parked.await.unwrap();
    assert_eq!(headers(&mut peer).await, 5);
    reset(&mut peer, 5).await;
    let late = late.await.unwrap().unwrap();
    assert_eq!(headers(&mut peer).await, 7);
    drop((first, next, also_parked, resumed, late));
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn canceling_a_granted_request_passes_its_slot_on_at_once() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    let mut a = send.clone();
    let mut parked = Box::pin(a.send_request_when_ready(request(), true));
    park(parked.as_mut());
    let live = pending_request(&send).await;
    reset(&mut peer, 1).await;
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert!(!live.is_finished());
    drop(parked);
    let next = tokio::time::timeout(Duration::from_millis(1), live)
        .await
        .expect("canceled grant held the slot")
        .unwrap()
        .unwrap();
    assert_eq!(headers(&mut peer).await, 3);
    drop((first, next));
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn a_lower_peer_limit_returns_a_granted_request_to_the_front() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let first = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    let mut a = send.clone();
    let mut oldest = Box::pin(a.send_request_when_ready(request(), true));
    park(oldest.as_mut());
    let later = pending_request(&send).await;
    reset(&mut peer, 1).await;
    settings(&mut peer, 0).await;
    park(oldest.as_mut());
    settings(&mut peer, 1).await;
    let oldest = oldest.await.unwrap();
    assert_eq!(headers(&mut peer).await, 3);
    assert!(!later.is_finished());
    reset(&mut peer, 3).await;
    let later = later.await.unwrap().unwrap();
    assert_eq!(headers(&mut peer).await, 5);
    drop((first, oldest, later));
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn canceled_future_releases_task_waker_while_sender_remains_live() {
    let (mut send, driver, mut peer) = connection(Some(0)).await;
    let wakes = Arc::new(AtomicUsize::new(0));
    let waker = Arc::new(WakeGuard(wakes.clone()));
    let weak = Arc::downgrade(&waker);
    let waker = Waker::from(waker);
    waker.wake_by_ref();
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    let mut pending = Box::pin(send.send_request_when_ready(request(), true));
    {
        let mut cx = Context::from_waker(&waker);
        assert!(matches!(pending.as_mut().poll(&mut cx), Poll::Pending));
    }
    drop(waker);
    drop(pending);
    assert!(
        weak.upgrade().is_none(),
        "canceled registration retained its task"
    );
    settings(&mut peer, 1).await;
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    let opened = send.send_request_when_ready(request(), true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    drop(opened);
    driver.abort();
}

#[tokio::test(start_paused = true)]
async fn extension_drop_can_reenter_sender_without_deadlocking_stream_lock() {
    let (mut send, driver, mut peer) = connection(Some(1)).await;
    let mut req = request();
    req.extensions_mut().insert(Arc::new(send.clone()));
    let opened = send.send_request_when_ready(req, true).await.unwrap();
    assert_eq!(headers(&mut peer).await, 1);
    drop(opened);
    driver.abort();
}

#[path = "admission_additional_tests.rs"]
mod additional;

/// A pending client is free to wait for its previous response before
/// starting the next request. Do not defer socket work across that wait.
async fn server_burst(count: u8) -> (h2::server::Connection<DuplexStream, Bytes>, DuplexStream) {
    let (io, mut peer) = tokio::io::duplex(65536);
    let mut request = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
    request.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 0, 0]); // SETTINGS
    let block = b"\x83\x86\x84\x01\x09localhost"; // POST http://localhost/
    for i in 0..count {
        request.extend_from_slice(&[
            0,
            0,
            u8::try_from(block.len()).unwrap(),
            1,
            5,
            0,
            0,
            0,
            i * 2 + 1,
        ]);
        request.extend_from_slice(block);
    }
    peer.write_all(&request).await.unwrap();
    let conn = h2::server::handshake(io).await.unwrap();
    (conn, peer)
}

fn sent_headers(peer: &mut DuplexStream) -> Vec<u32> {
    use futures_util::FutureExt;

    // The entire response fits in the duplex buffer. All frames sent
    // by the connection so far are complete and immediately readable.
    let mut ids = Vec::new();
    while let Some(next) = frame(peer).now_or_never() {
        if next.kind == 1 {
            ids.push(next.id);
        }
    }
    ids
}

#[tokio::test]
async fn decoded_requests_share_a_flush_but_never_wait_for_new_input() {
    use futures_util::FutureExt;

    tokio::time::timeout(Duration::from_secs(5), async {
        let (mut conn, mut peer) = server_burst(6).await;
        let mut batches = Vec::new();
        for queued_first in [false, true, true, true, false, true] {
            let (_, mut respond, _) = std::future::poll_fn(|cx| {
                conn.poll_accept_with(cx, queued_first, h2::RecvStream::new)
            })
            .await
            .unwrap()
            .unwrap();
            respond
                .send_response(http::Response::new(()), true)
                .unwrap();
            batches.push(sent_headers(&mut peer));
        }
        // The first four responses shared a flush before call five.
        assert!(batches.iter().take(4).all(Vec::is_empty));
        assert_eq!(batches.get(4).unwrap(), &[1, 3, 5, 7]);
        assert!(batches.get(5).unwrap().is_empty());
        assert!(
            std::future::poll_fn(|cx| conn.poll_accept_with(cx, true, h2::RecvStream::new))
                .now_or_never()
                .is_none()
        );
        assert_eq!(sent_headers(&mut peer), [9, 11]);
    })
    .await
    .expect("queued requests stalled");
}

#[tokio::test]
async fn graceful_shutdown_services_the_socket_even_with_ready_requests() {
    tokio::time::timeout(Duration::from_secs(5), async {
        let (mut conn, mut peer) = server_burst(3).await;
        let (_, mut respond) = conn.accept().await.unwrap().unwrap();
        respond
            .send_response(http::Response::new(()), true)
            .unwrap();
        conn.graceful_shutdown();
        let (_, _respond) = conn.accept().await.unwrap().unwrap();
        assert_eq!(sent_headers(&mut peer), [1]);
    })
    .await
    .expect("shutdown stalled");
}

/// Counts socket writes made by a connection.
struct CountWrites {
    io: DuplexStream,
    writes: Arc<AtomicUsize>,
}

impl tokio::io::AsyncRead for CountWrites {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl tokio::io::AsyncWrite for CountWrites {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.writes
            .fetch_add(1, Ordering::Relaxed);
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

/// Wake `count` response tasks together on a one-worker runtime. Return the
/// number of socket writes their replies took.
fn writes_for_ready_replies(gather: bool, count: u8) -> usize {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let work = runtime.spawn(async move {
        let (io, mut peer) = tokio::io::duplex(65536);
        let mut request = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
        request.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 0, 0]);
        let block = b"\x83\x86\x84\x01\x09localhost";
        for i in 0..count {
            let len = u8::try_from(block.len()).unwrap();
            request.extend_from_slice(&[0, 0, len, 1, 5, 0, 0, 0, i * 2 + 1]);
            request.extend_from_slice(block);
        }
        peer.write_all(&request).await.unwrap();
        let writes = Arc::new(AtomicUsize::new(0));
        let io = CountWrites {
            io,
            writes: Arc::clone(&writes),
        };
        let mut conn: h2::server::Connection<_, Bytes> = h2::server::handshake(io).await.unwrap();
        if gather {
            conn.gather_output();
        }
        let go = Arc::new(tokio::sync::Notify::new());
        for _ in 0..count {
            let (_, mut respond) = conn.accept().await.unwrap().unwrap();
            let go = Arc::clone(&go);
            tokio::spawn(async move {
                go.notified().await;
                let mut body = respond
                    .send_response(http::Response::new(()), false)
                    .unwrap();
                body.send_data(Bytes::from_static(b"reply"), true).unwrap();
            });
        }
        let driver = tokio::spawn(async move { while conn.accept().await.is_some() {} });
        // Let the driver write its SETTINGS and every responder park.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let before = writes.load(Ordering::Relaxed);
        go.notify_waiters();
        let mut replies = 0;
        while replies < count {
            replies += u8::from(frame(&mut peer).await.kind == 0);
        }
        let used = writes.load(Ordering::Relaxed) - before;
        driver.abort();
        used
    });
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), work)
            .await
            .expect("gathered replies stalled")
            .unwrap()
    })
}

#[test]
fn ready_replies_share_a_write_on_a_busy_worker() {
    assert_eq!(writes_for_ready_replies(true, 12), 1);
    // The turn is what joins them.
    assert!(writes_for_ready_replies(false, 12) > 1);
}

#[test]
fn a_few_replies_do_not_wait_for_each_other() {
    assert!(writes_for_ready_replies(true, 8) > 1);
    assert_eq!(writes_for_ready_replies(true, 1), 1);
}

#[tokio::test]
async fn queued_data_counts_as_joined_output() {
    let (mut conn, _peer) = server_burst(2).await;
    let mut bodies = Vec::new();
    for _ in 0..2 {
        let (_, mut respond) = conn.accept().await.unwrap().unwrap();
        bodies.push(
            respond
                .send_response(http::Response::new(()), false)
                .unwrap(),
        );
    }
    let mark = conn.frames_queued();
    for body in &mut bodies {
        body.send_data(Bytes::from_static(b"reply"), false).unwrap();
    }
    assert_eq!(conn.frames_queued().wrapping_sub(mark), 2);
}
