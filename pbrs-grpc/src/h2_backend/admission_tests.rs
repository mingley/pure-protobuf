use crate::h2_backend as h2;
use bytes::Bytes;
use h2::client::SendRequest;
use http::Request;
use std::future::Future;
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
