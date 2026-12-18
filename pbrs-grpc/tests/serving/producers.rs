use super::*;

#[derive(Default)]
pub(super) struct SpawnHangProbe {
    pub(super) child_pending: AtomicUsize,
    pub(super) dropped: AtomicUsize,
    pub(super) stay_pending: bool,
}

impl SpawnHangProbe {
    pub(super) fn pending() -> Arc<Self> {
        Arc::new(Self {
            stay_pending: true,
            ..Self::default()
        })
    }
}

pub(super) struct SpawnHangGuard<'a>(pub(super) &'a AtomicUsize);

impl Drop for SpawnHangGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

/// Spawns a child that waits on [`Request::cancelled`], then hangs.
pub(super) struct SpawnHang {
    pub(super) probe: Arc<SpawnHangProbe>,
    pub(super) started: Arc<AtomicUsize>,
    pub(super) finished: Arc<AtomicUsize>,
    pub(super) child_done: Arc<AtomicUsize>,
}

impl SpawnHang {
    pub(super) fn spawn_child<T>(&self, request: &Request<T>) {
        self.started.fetch_add(1, Ordering::Relaxed);
        let child_done = Arc::clone(&self.child_done);
        let probe = Arc::clone(&self.probe);
        let cancelled = request.cancelled();
        drop(tokio::spawn(async move {
            let mut cancelled = std::pin::pin!(cancelled);
            let mut registered = false;
            std::future::poll_fn(|cx| {
                let result = cancelled.as_mut().poll(cx);
                if result.is_pending() && !registered {
                    registered = true;
                    probe.child_pending.fetch_add(1, Ordering::Release);
                }
                result
            })
            .await;
            child_done.fetch_add(1, Ordering::Relaxed);
        }));
    }

    pub(super) fn start<T>(&self, request: &Request<T>) -> Result<(), Status> {
        if request.is_cancelled() {
            return Err(Status::internal("cancelled before the handler ran"));
        }
        self.spawn_child(request);
        Ok(())
    }

    pub(super) async fn hang_until_dropped(&self) -> Status {
        if self.probe.stay_pending {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        self.finished.fetch_add(1, Ordering::Relaxed);
        Status::internal("handler should have been dropped")
    }
}

impl pbrs_grpc::Greeter for SpawnHang {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let _guard = SpawnHangGuard(&self.probe.dropped);
        self.start(&request)?;
        Err(self.hang_until_dropped().await)
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _guard = SpawnHangGuard(&self.probe.dropped);
        self.start(&request)?;
        Err(self.hang_until_dropped().await)
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _guard = SpawnHangGuard(&self.probe.dropped);
        self.start(&request)?;
        Err(self.hang_until_dropped().await)
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _guard = SpawnHangGuard(&self.probe.dropped);
        self.start(&request)?;
        Err(self.hang_until_dropped().await)
    }
}

pub(super) async fn wait_flag(flag: &AtomicUsize) {
    for _ in 0..80 {
        if flag.load(Ordering::Relaxed) >= 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("spawned work never observed Request::cancelled");
}

pub(super) async fn assert_paused_deadline_dropped_spawned<T>(
    mut call: Call<T>,
    probe: &FixtureHandlerProbe,
    started: &AtomicUsize,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
    deadline: Duration,
) {
    started.store(0, Ordering::Relaxed);
    finished.store(0, Ordering::Relaxed);
    child_done.store(0, Ordering::Relaxed);
    let expected = probe.admitted.load(Ordering::Relaxed) + 1;
    await_fixture_admission(std::pin::Pin::new(&mut call), probe, expected).await;
    assert!(
        started.load(Ordering::Relaxed) >= 1,
        "handler and child must be admitted"
    );
    tokio::time::advance(deadline - Duration::from_millis(1)).await;
    await_fixture_repoll(probe, expected).await;
    assert_eq!(
        probe.dropped.load(Ordering::Relaxed),
        expected - 1,
        "handler dropped before configured deadline"
    );
    assert_eq!(
        finished.load(Ordering::Relaxed),
        0,
        "handler completed before deadline"
    );
    assert_fixture_pending(std::pin::Pin::new(&mut call)).await;
    tokio::time::advance(Duration::from_millis(2)).await;
    let err = drive_frozen_fixture(call, "controlled handler deadline")
        .await
        .err()
        .expect("expected deadline");
    assert_eq!(err.code(), Code::DeadlineExceeded, "{}", err.message());
    drive_frozen_fixture(
        std::future::poll_fn(|_| {
            if child_done.load(Ordering::Relaxed) >= 1 {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        "deadline cancellation of spawned child",
    )
    .await;
    await_fixture_drop(probe, expected).await;
    assert_eq!(
        finished.load(Ordering::Relaxed),
        0,
        "handler completed instead of dropping"
    );
}

pub(super) async fn assert_controlled_deadline_on_every_shape(
    client: &GreeterClient,
    probe: &FixtureHandlerProbe,
    started: &AtomicUsize,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
    deadline: Duration,
) {
    assert_paused_deadline_dropped_spawned(
        client.say_hello(Request::new(req("ada"))),
        probe,
        started,
        finished,
        child_done,
        deadline,
    )
    .await;
    assert_paused_deadline_dropped_spawned(
        client.server_hello(Request::new(req("ada"))),
        probe,
        started,
        finished,
        child_done,
        deadline,
    )
    .await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_paused_deadline_dropped_spawned(call, probe, started, finished, child_done, deadline)
        .await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_paused_deadline_dropped_spawned(call, probe, started, finished, child_done, deadline)
        .await;
    drop(tx);
}

pub(super) fn stamp_timeout<T>(mut request: Request<T>, timeout: Option<Duration>) -> Request<T> {
    if let Some(timeout) = timeout {
        request.set_timeout(timeout);
    }
    request
}

pub(super) fn stamp_wait_ready<T>(
    mut request: Request<T>,
    wait_on_request: bool,
    timeout: Option<Duration>,
) -> Request<T> {
    if wait_on_request {
        request.set_wait_for_ready(true);
    }
    stamp_timeout(request, timeout)
}

pub(super) async fn wait_half_close_drained<T: std::fmt::Debug>(
    call: &mut Call<T>,
    drained: &AtomicUsize,
) {
    tokio::select! {
        biased;
        result = call => panic!("call returned before drain: {result:?}"),
        () = async {
            for _ in 0..80 {
                if drained.load(Ordering::Relaxed) >= 1 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("handler never finished reading the half-closed stream");
        } => {}
    }
}

pub(super) fn interceptor_server_set_timeout(rpc: &mut Rpc) -> Result<(), Status> {
    rpc.set_timeout(Duration::from_millis(20));
    Ok(())
}

/// Watches [`Request::cancelled`] while a separate task produces the stream.
///
/// `go` stays false until the client has read the first message, so the
/// producer cannot drain (and fire cancel) before that assertion.
pub(super) struct SpawnStream {
    pub(super) cancelled: Arc<AtomicUsize>,
    pub(super) go: tokio::sync::watch::Receiver<bool>,
}

impl pbrs_grpc::Greeter for SpawnStream {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("spawn-stream"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("spawn-stream"))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        if request.is_cancelled() {
            return Err(Status::internal("cancelled before the handler ran"));
        }
        let fired = Arc::clone(&self.cancelled);
        let cancelled = request.cancelled();
        drop(tokio::spawn(async move {
            cancelled.await;
            fired.fetch_add(1, Ordering::Relaxed);
        }));
        let (tx, stream) = pbrs_grpc::Streaming::channel(8);
        let mut go = self.go.clone();
        drop(tokio::spawn(async move {
            let mut first = HelloReply::new();
            first.set_message("0");
            if tx.send(first).await.is_err() {
                return;
            }
            if go.wait_for(|open| *open).await.is_err() {
                return;
            }
            for i in 1..3 {
                let mut reply = HelloReply::new();
                reply.set_message(format!("{i}"));
                if tx.send(reply).await.is_err() {
                    break;
                }
            }
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("spawn-stream"))
    }
}

/// Sends one message, then waits until the client leaves.
///
/// Unlike [`SpawnStream`], this producer never sends again. Drain must abort
/// on RST so `cancelled` / `closed` fire without a later status change.
pub(super) struct WaitAfterFirst {
    pub(super) left: Arc<AtomicUsize>,
}

impl pbrs_grpc::Greeter for WaitAfterFirst {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("wait-after-first"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("wait-after-first"))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let left = Arc::clone(&self.left);
        let cancelled = request.cancelled();
        let (tx, stream) = pbrs_grpc::Streaming::channel(8);
        drop(tokio::spawn(async move {
            let mut first = HelloReply::new();
            first.set_message("0");
            if tx.send(first).await.is_err() {
                left.fetch_add(1, Ordering::Relaxed);
                return;
            }
            tokio::select! {
                biased;
                () = cancelled => {}
                () = tx.closed() => {}
            }
            left.fetch_add(1, Ordering::Relaxed);
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("wait-after-first"))
    }
}

/// Echoes one bidi message, then waits until the client leaves.
pub(super) struct BidiWaitAfterFirst {
    pub(super) left: Arc<AtomicUsize>,
}

impl pbrs_grpc::Greeter for BidiWaitAfterFirst {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("bidi-wait-after-first"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("bidi-wait-after-first"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("bidi-wait-after-first"))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let left = Arc::clone(&self.left);
        let cancelled = request.cancelled();
        let mut inbound = request.into_inner();
        let (tx, stream) = pbrs_grpc::Streaming::channel(8);
        drop(tokio::spawn(async move {
            match inbound.message().await {
                Ok(Some(msg)) => {
                    let mut reply = HelloReply::new();
                    reply.set_message(msg.name());
                    if tx.send(reply).await.is_err() {
                        left.fetch_add(1, Ordering::Relaxed);
                        return;
                    }
                }
                Ok(None) | Err(_) => {
                    left.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            }
            tokio::select! {
                biased;
                () = cancelled => {}
                () = tx.closed() => {}
            }
            left.fetch_add(1, Ordering::Relaxed);
        }));
        Ok(Response::new(stream))
    }
}

/// Drains the client stream, then waits until the client leaves.
pub(super) struct ClientStreamWaitAfterClose {
    pub(super) drained: Arc<AtomicUsize>,
    pub(super) left: Arc<AtomicUsize>,
}

impl pbrs_grpc::Greeter for ClientStreamWaitAfterClose {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("wait-after-close"))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let (mut stream, parts) = request.into_message_and_parts();
        while stream.message().await?.is_some() {}
        self.drained.fetch_add(1, Ordering::Relaxed);
        // Spawned work, not the handler body: RST drops a pending handler.
        let left = Arc::clone(&self.left);
        let cancelled = parts.cancelled();
        drop(tokio::spawn(async move {
            cancelled.await;
            left.fetch_add(1, Ordering::Relaxed);
        }));
        tokio::time::sleep(Duration::from_secs(5)).await;
        Err(Status::internal("handler should have been dropped"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("wait-after-close"))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("wait-after-close"))
    }
}

// A locally failed upload can finish before the server admits any request.
// These probes make cancellation assertions only after actual handler entry,
// request consumption, and a Pending poll of the spawned cancellation child.
#[derive(Default)]
pub(super) struct SenderFailureProbe {
    pub(super) admitted: AtomicUsize,
    pub(super) received: AtomicUsize,
    pub(super) child_pending: AtomicUsize,
    pub(super) child_done: AtomicUsize,
    pub(super) handler_dropped: AtomicUsize,
    pub(super) producer_dropped: AtomicUsize,
}

impl SenderFailureProbe {
    pub(super) fn counts(&self) -> [usize; 6] {
        [
            self.admitted.load(Ordering::Acquire),
            self.received.load(Ordering::Acquire),
            self.child_pending.load(Ordering::Acquire),
            self.child_done.load(Ordering::Acquire),
            self.handler_dropped.load(Ordering::Acquire),
            self.producer_dropped.load(Ordering::Acquire),
        ]
    }

    pub(super) fn spawn_child<T>(self: &Arc<Self>, request: &Request<T>) {
        let probe = Arc::clone(self);
        let cancelled = request.cancelled();
        drop(tokio::spawn(async move {
            let mut cancelled = std::pin::pin!(cancelled);
            let mut registered = false;
            std::future::poll_fn(|cx| {
                let result = cancelled.as_mut().poll(cx);
                if result.is_pending() && !registered {
                    registered = true;
                    probe.child_pending.fetch_add(1, Ordering::Release);
                }
                result
            })
            .await;
            probe.child_done.fetch_add(1, Ordering::Release);
        }));
    }
}

pub(super) struct SenderFailureGuard {
    pub(super) probe: Arc<SenderFailureProbe>,
    pub(super) producer: bool,
}

impl Drop for SenderFailureGuard {
    fn drop(&mut self) {
        let counter = if self.producer {
            &self.probe.producer_dropped
        } else {
            &self.probe.handler_dropped
        };
        counter.fetch_add(1, Ordering::Release);
    }
}

pub(super) struct SenderFailureService {
    pub(super) probe: Arc<SenderFailureProbe>,
    pub(super) echo_first: bool,
}

impl SenderFailureService {
    pub(super) fn enter<T>(&self, request: &Request<T>) -> SenderFailureGuard {
        self.probe.admitted.fetch_add(1, Ordering::Release);
        self.probe.spawn_child(request);
        SenderFailureGuard {
            probe: Arc::clone(&self.probe),
            producer: false,
        }
    }

    pub(super) async fn read_first(
        inbound: &mut Streaming<HelloRequest>,
        probe: &SenderFailureProbe,
    ) -> Result<HelloRequest, Status> {
        let first = inbound
            .message()
            .await?
            .ok_or_else(|| Status::internal("empty"))?;
        if first.name().to_str().unwrap_or("") != "ada" {
            return Err(Status::internal("unexpected name"));
        }
        probe.received.fetch_add(1, Ordering::Release);
        Ok(first)
    }
}

impl Greeter for SenderFailureService {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("sender-failure fixture"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("sender-failure fixture"))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _guard = self.enter(&request);
        let mut inbound = request.into_inner();
        Self::read_first(&mut inbound, &self.probe).await?;
        std::future::pending().await
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let _guard = self.enter(&request);
        if !self.echo_first {
            let mut inbound = request.into_inner();
            Self::read_first(&mut inbound, &self.probe).await?;
            return std::future::pending().await;
        }
        let cancelled = request.cancelled();
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        let probe = Arc::clone(&self.probe);
        let producer_guard = SenderFailureGuard {
            probe: Arc::clone(&probe),
            producer: true,
        };
        drop(tokio::spawn(async move {
            let _guard = producer_guard;
            let first = Self::read_first(&mut inbound, &probe)
                .await
                .expect("first request message");
            let mut reply = HelloReply::new();
            reply.set_message(first.name());
            tx.send(reply).await.expect("first response message");
            cancelled.await;
            drop(tx);
        }));
        Ok(Response::new(stream))
    }
}

pub(super) async fn drive_sender_failure<F: std::future::Future>(
    future: F,
    probe: &SenderFailureProbe,
    label: &str,
) -> F::Output {
    // Keep the existing wait_flag budget: 80 ten-millisecond intervals.
    let deadline = Instant::now() + Duration::from_millis(800);
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|cx| {
        assert!(
            Instant::now() < deadline,
            "sender failure stalled: {label}; [admitted, received, child_pending, child_done, handler_drop, producer_drop]={:?}",
            probe.counts(),
        );
        cx.waker().wake_by_ref();
        future.as_mut().poll(cx)
    })
    .await
}

pub(super) async fn await_sender_failure_admission<T>(
    call: &mut Call<T>,
    probe: &SenderFailureProbe,
    expected: usize,
) {
    drive_sender_failure(
        std::future::poll_fn(|cx| {
            assert!(
                std::pin::Pin::new(&mut *call).poll(cx).is_pending(),
                "call completed before request failure admission: {:?}",
                probe.counts(),
            );
            if probe.admitted.load(Ordering::Acquire) == expected
                && probe.received.load(Ordering::Acquire) == expected
                && probe.child_pending.load(Ordering::Acquire) == expected
            {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        probe,
        "handler and cancellation-child admission",
    )
    .await;
    assert_eq!(probe.child_done.load(Ordering::Acquire), expected - 1);
    assert_eq!(probe.handler_dropped.load(Ordering::Acquire), expected - 1);
}

pub(super) async fn await_sender_failure_drop(
    probe: &SenderFailureProbe,
    expected: usize,
    after_headers: bool,
) {
    drive_sender_failure(
        std::future::poll_fn(|_| {
            if probe.child_done.load(Ordering::Acquire) == expected
                && probe.handler_dropped.load(Ordering::Acquire) == expected
                && (!after_headers || probe.producer_dropped.load(Ordering::Acquire) == expected)
            {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        probe,
        "child cancellation and actual owner destruction",
    )
    .await;
    assert_eq!(
        probe.counts(),
        [
            expected,
            expected,
            expected,
            expected,
            expected,
            if after_headers { expected } else { 0 }
        ],
    );
}

pub(super) async fn assert_call_handle_cancels_bidi_before_headers(
    client: &GreeterClient,
    probe: &SenderFailureProbe,
) {
    let expected = probe.admitted.load(Ordering::Acquire) + 1;
    let (tx, mut call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    await_sender_failure_admission(&mut call, probe, expected).await;
    call.handle().cancel();
    let err = drive_sender_failure(call, probe, "explicit CallHandle cancellation")
        .await
        .expect_err("cancelled");
    assert_eq!(err.code(), Code::Cancelled, "{err}");
    await_sender_failure_drop(probe, expected, false).await;
    drop(tx);
}
