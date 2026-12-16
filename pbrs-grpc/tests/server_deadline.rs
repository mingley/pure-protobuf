//! Server-owned deadlines must include service waits before shape selection.
//!
//! The peer speaks registry h2 directly. It never interprets grpc-timeout or
//! sends a deadline cancellation, so only the native server can end these calls.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_types,
    reason = "bounded independent-peer regression witnesses"
)]

use bytes::Bytes;
use pbrs_grpc::{
    HelloReply, HelloRequest, Request, Response, Rpc, Server, Service, Status, Streaming,
};
use std::future::{Future, poll_fn};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;
use tokio::sync::watch;

struct Probe {
    entered: AtomicBool,
    dropped: AtomicUsize,
    handlers: AtomicUsize,
    deadlines: Mutex<Vec<Option<tokio::time::Instant>>>,
    gate: watch::Receiver<bool>,
}

struct Owner(Arc<Probe>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

struct Delayed {
    probe: Arc<Probe>,
}

impl Service for Delayed {
    const NAME: &'static str = "deadline.Probe";

    async fn call(&self, rpc: Rpc) {
        if rpc.method() == "Recovery" {
            rpc.unary(|_: Request<HelloRequest>| async {
                Ok::<_, Status>(Response::new(HelloReply::new()))
            })
            .await;
            return;
        }
        let _owner = Owner(Arc::clone(&self.probe));
        let mut gate = self.probe.gate.clone();
        self.probe.deadlines.lock().unwrap().push(rpc.deadline());
        if rpc.method() == "DelayedBidi" {
            let probe = Arc::clone(&self.probe);
            // Construction chooses the shape now; polling is deliberately held.
            let response =
                rpc.bidi_streaming(move |_: Request<Streaming<HelloRequest>>| async move {
                    probe.handlers.fetch_add(1, Ordering::SeqCst);
                    let (sender, stream) = Streaming::<HelloReply>::channel(1);
                    drop(sender);
                    Ok::<_, Status>(Response::new(stream))
                });
            self.probe.entered.store(true, Ordering::SeqCst);
            gate.wait_for(|open| *open).await.unwrap();
            response.await;
        } else {
            self.probe.entered.store(true, Ordering::SeqCst);
            gate.wait_for(|open| *open).await.unwrap();
            self.probe.deadlines.lock().unwrap().push(rpc.deadline());
            let probe = Arc::clone(&self.probe);
            rpc.unary(move |_: Request<HelloRequest>| async move {
                probe.handlers.fetch_add(1, Ordering::SeqCst);
                Ok::<_, Status>(Response::new(HelloReply::new()))
            })
            .await;
        }
    }
}

// A pending coordinator wakes itself instead of allowing Tokio's paused clock
// to advance automatically to the next timer. The wall clock is only a watchdog.
async fn drive<T>(future: impl Future<Output = T>) -> T {
    let started = std::time::Instant::now();
    tokio::pin!(future);
    poll_fn(|cx| {
        let result = future.as_mut().poll(cx);
        if result.is_pending() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "independent peer stalled"
            );
            cx.waker().wake_by_ref();
        }
        result
    })
    .await
}

async fn turn() {
    for _ in 0..128 {
        tokio::task::yield_now().await;
    }
}

struct Peer {
    send: h2::client::SendRequest<Bytes>,
    server: tokio::task::JoinHandle<()>,
    connection: tokio::task::JoinHandle<()>,
    probe: Arc<Probe>,
    gate: watch::Sender<bool>,
}

impl Peer {
    async fn new() -> Self {
        Self::configured(false, |server| server).await
    }

    async fn configured(
        routed: bool,
        configure: impl FnOnce(Server<Delayed>) -> Server<Delayed>,
    ) -> Self {
        let (gate, receiver) = watch::channel(false);
        let probe = Arc::new(Probe {
            entered: AtomicBool::new(false),
            dropped: AtomicUsize::new(0),
            handlers: AtomicUsize::new(0),
            deadlines: Mutex::new(Vec::new()),
            gate: receiver,
        });
        let (client_io, server_io) = tokio::io::duplex(4096);
        let service = Delayed {
            probe: Arc::clone(&probe),
        };
        let server = configure(Server::new(service).max_concurrent_rpcs(1));
        let server = tokio::spawn(async move {
            if routed {
                server
                    .into_router()
                    .serve_connection(server_io)
                    .await
                    .unwrap();
            } else {
                server.serve_connection(server_io).await.unwrap();
            }
        });
        let (send, connection) = drive(h2::client::handshake(client_io)).await.unwrap();
        let connection = tokio::spawn(async move {
            connection.await.unwrap();
        });
        Self {
            send,
            server,
            connection,
            probe,
            gate,
        }
    }

    async fn request(&mut self, method: &str, timed: bool) -> h2::client::ResponseFuture {
        let mut request = http::Request::builder()
            .method("POST")
            .uri(format!("http://local/deadline.Probe/{method}"))
            .header("content-type", "application/grpc")
            .header("te", "trailers");
        if timed {
            request = request.header("grpc-timeout", "20m");
        }
        let request = request.body(()).unwrap();
        self.send = drive(self.send.clone().ready()).await.unwrap();
        let (response, mut body) = self.send.send_request(request, false).unwrap();
        body.send_data(Bytes::from_static(&[0, 0, 0, 0, 0]), true)
            .unwrap();
        response
    }

    async fn entered(&self) {
        drive(poll_fn(|_| {
            if self.probe.entered.load(Ordering::SeqCst) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }))
        .await;
    }

    async fn recovery(&mut self) {
        let response = self.request("Recovery", false).await;
        assert_eq!(
            status(response).await.0,
            "0",
            "deadline must release the sole RPC permit"
        );
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        // Cleanup must never require releasing the service gate in production.
        // Closing it here only prevents a failed regression from leaking tasks.
        self.gate.send_replace(true);
        self.connection.abort();
        self.server.abort();
    }
}

async fn status(response: h2::client::ResponseFuture) -> (String, usize) {
    let response = drive(response)
        .await
        .expect("valid HTTP/2 response, not a reset");
    let initial = response.headers().get("grpc-status").cloned();
    let mut body = response.into_body();
    let mut bytes = 0;
    while let Some(data) = drive(body.data()).await {
        let data = data.expect("deadline trailers must not reset a live peer");
        bytes += data.len();
        body.flow_control().release_capacity(data.len()).unwrap();
    }
    let trailers = drive(body.trailers()).await.unwrap();
    let code = initial
        .or_else(|| trailers.and_then(|map| map.get("grpc-status").cloned()))
        .unwrap();
    (code.to_str().unwrap().to_owned(), bytes)
}

#[tokio::test(start_paused = true)]
async fn pre_shape_service_wait_expires_without_releasing_gate() {
    let mut peer = Peer::new().await;
    let response = peer.request("Hold", true).await;
    peer.entered().await;
    tokio::time::advance(Duration::from_millis(21)).await;
    turn().await;
    assert_eq!(
        peer.probe.dropped.load(Ordering::SeqCst),
        1,
        "expired pre-shape service owner must be destroyed"
    );
    assert_eq!(peer.probe.handlers.load(Ordering::SeqCst), 0);
    assert_eq!(status(response).await, ("4".to_owned(), 0));
    peer.recovery().await;
}

#[tokio::test(start_paused = true)]
async fn elapsed_service_wait_does_not_renew_reported_deadline_or_enter_handler() {
    let mut peer = Peer::new().await;
    let response = peer.request("Hold", true).await;
    peer.entered().await;
    let accepted = peer
        .probe
        .deadlines
        .lock()
        .unwrap()
        .first()
        .copied()
        .expect("observed service admission deadline");
    tokio::time::advance(Duration::from_millis(21)).await;
    peer.gate.send_replace(true);
    turn().await;
    let deadlines = peer.probe.deadlines.lock().unwrap().clone();
    // The full outer owner may cancel before the second getter is reached.
    assert!(
        deadlines.iter().all(|at| *at == accepted),
        "Rpc::deadline must remain fixed after waiting"
    );
    assert_eq!(
        peer.probe.handlers.load(Ordering::SeqCst),
        0,
        "expired handler must never be polled"
    );
    assert_eq!(status(response).await, ("4".to_owned(), 0));
    peer.recovery().await;
}

#[tokio::test(start_paused = true)]
async fn delayed_bidi_shape_first_poll_does_not_start_another_timeout() {
    let mut peer = Peer::new().await;
    let response = peer.request("DelayedBidi", true).await;
    peer.entered().await;
    tokio::time::advance(Duration::from_millis(21)).await;
    peer.gate.send_replace(true);
    turn().await;
    assert_eq!(
        peer.probe.handlers.load(Ordering::SeqCst),
        0,
        "constructed bidi future cannot renew expiry at first poll"
    );
    assert_eq!(status(response).await, ("4".to_owned(), 0));
    peer.recovery().await;
}

#[tokio::test(start_paused = true)]
async fn cloned_metadata_tightens_a_stock_request() {
    check_cloned_timeout(false).await;
}

#[tokio::test(start_paused = true)]
async fn cloned_metadata_tightens_a_routed_stock_request() {
    check_cloned_timeout(true).await;
}

async fn check_cloned_timeout(routed: bool) {
    for edit in [true, false] {
        let saved = Mutex::new(None);
        let mut peer = Peer::configured(routed, |server| {
            server
                .timeout(Duration::from_secs(1))
                .intercept(move |rpc: &mut Rpc| {
                    if rpc.peer_timeout().is_some() {
                        *saved.lock().unwrap() = Some(rpc.metadata().clone());
                    } else if rpc.method() == "Hold" {
                        *rpc.metadata_mut() = saved.lock().unwrap().take().unwrap();
                        if edit {
                            rpc.metadata_mut().insert("x-control", "yes")?;
                        }
                        assert_eq!(rpc.peer_timeout(), None);
                    }
                    Ok(())
                })
        })
        .await;

        // Save received metadata carrying a 20 ms timeout. The second
        // request has ordinary gRPC headers and no timeout of its own.
        assert_eq!(status(peer.request("Recovery", true).await).await.0, "0");
        tokio::time::advance(Duration::from_millis(5)).await;
        let accepted = tokio::time::Instant::now();
        let response = peer.request("Hold", false).await;
        peer.entered().await;
        assert_eq!(
            peer.probe.deadlines.lock().unwrap().as_slice(),
            &[Some(accepted + Duration::from_millis(20))],
            "routed={routed} extra_header_edit={edit}"
        );
        tokio::time::advance(Duration::from_millis(21)).await;
        turn().await;
        assert_eq!(peer.probe.dropped.load(Ordering::SeqCst), 1);
        assert_eq!(status(response).await, ("4".to_owned(), 0));
        peer.recovery().await;
    }
}

#[tokio::test(start_paused = true)]
async fn binary_log_overrun_skips_single_service_interceptor() {
    check_binary_log_overrun(false).await;
}

#[tokio::test(start_paused = true)]
async fn binary_log_overrun_skips_router_interceptor() {
    check_binary_log_overrun(true).await;
}

async fn check_binary_log_overrun(routed: bool) {
    use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, LogRecord, Sink};

    #[derive(Debug, Default)]
    struct ExpireOnHeader(Mutex<Vec<EventType>>);

    impl Sink for ExpireOnHeader {
        fn emit(&self, record: &LogRecord) {
            self.0.lock().unwrap().push(record.entry.event);
            if record.entry.event == EventType::ClientHeader {
                // The sink runs synchronously. Advance the paused clock during
                // this callback without yielding to the service deadline task.
                let before = tokio::time::Instant::now();
                let elapsed = Duration::from_millis(21);
                let mut advance = std::pin::pin!(tokio::time::advance(elapsed));
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                let _advanced = advance.as_mut().poll(&mut cx);
                assert_eq!(tokio::time::Instant::now(), before + elapsed);
            }
        }
    }

    let sink = Arc::new(ExpireOnHeader::default());
    let filter = BinaryLogFilter::parse("deadline.Probe/Hold").unwrap();
    let logger = BinaryLogger::new(filter, sink.clone());
    let intercepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&intercepted);
    let mut peer = Peer::configured(routed, |server| {
        server.binary_logger(logger).intercept(move |_: &mut Rpc| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    })
    .await;

    let response = peer.request("Hold", true).await;
    assert_eq!(status(response).await, ("4".to_owned(), 0));
    assert_eq!(
        *sink.0.lock().unwrap(),
        [EventType::ClientHeader, EventType::ServerTrailer]
    );
    assert!(!peer.probe.entered.load(Ordering::SeqCst));
    assert_eq!(intercepted.load(Ordering::SeqCst), 0);
    peer.recovery().await;
    assert_eq!(intercepted.load(Ordering::SeqCst), 1);
}
