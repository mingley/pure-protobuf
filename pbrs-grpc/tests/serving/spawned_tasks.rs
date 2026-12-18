use super::*;

async fn drive_spawned_cancel<F: std::future::Future>(
    future: F,
    probe: &SpawnHangProbe,
    label: &str,
) -> F::Output {
    let deadline = Instant::now() + Duration::from_millis(800);
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|cx| {
        assert!(
            Instant::now() < deadline,
            "spawned cancellation stalled: {label}; child_pending={}, handler_drop={}",
            probe.child_pending.load(Ordering::Acquire),
            probe.dropped.load(Ordering::Acquire),
        );
        cx.waker().wake_by_ref();
        future.as_mut().poll(cx)
    })
    .await
}

async fn await_spawned_cancel_admission<T: std::fmt::Debug>(
    call: &mut Call<T>,
    probe: &SpawnHangProbe,
    started: &AtomicUsize,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
) {
    started.store(0, Ordering::Relaxed);
    finished.store(0, Ordering::Relaxed);
    child_done.store(0, Ordering::Relaxed);
    probe.child_pending.store(0, Ordering::Relaxed);
    probe.dropped.store(0, Ordering::Relaxed);
    drive_spawned_cancel(
        std::future::poll_fn(|cx| {
            let result = std::pin::Pin::new(&mut *call).poll(cx);
            assert!(
                result.is_pending(),
                "SpawnHang returned before cancel: {result:?}"
            );
            if started.load(Ordering::Relaxed) == 1
                && probe.child_pending.load(Ordering::Acquire) == 1
            {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        probe,
        "handler admission and cancellation-child Pending poll",
    )
    .await;
    assert_eq!(finished.load(Ordering::Relaxed), 0);
    assert_eq!(child_done.load(Ordering::Relaxed), 0);
    assert_eq!(probe.dropped.load(Ordering::Acquire), 0);
}

async fn await_spawned_cancel_drop(
    probe: &SpawnHangProbe,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
) {
    drive_spawned_cancel(
        std::future::poll_fn(|_| {
            if child_done.load(Ordering::Relaxed) == 1 && probe.dropped.load(Ordering::Acquire) == 1
            {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        probe,
        "spawned child cancellation and actual parent destruction",
    )
    .await;
    assert_eq!(finished.load(Ordering::Relaxed), 0, "handler completed");
    assert_eq!(probe.child_pending.load(Ordering::Acquire), 1);
    assert_eq!(child_done.load(Ordering::Relaxed), 1);
    assert_eq!(probe.dropped.load(Ordering::Acquire), 1);
}

struct SpawnOk {
    child_done: Arc<AtomicUsize>,
}

impl SpawnOk {
    fn spawn_child<T>(&self, request: &Request<T>) {
        let child_done = Arc::clone(&self.child_done);
        let cancelled = request.cancelled();
        drop(tokio::spawn(async move {
            cancelled.await;
            child_done.fetch_add(1, Ordering::Relaxed);
        }));
    }
}

impl pbrs_grpc::Greeter for SpawnOk {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.spawn_child(&request);
        Ok(Response::new(common::reply(common::name_of_request(
            request.get_ref(),
        ))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        self.spawn_child(&request);
        Ok(Response::new(common::reply("ok")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        self.spawn_child(&request);
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        self.spawn_child(&request);
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

async fn assert_spawned_cancel_dropped<T: std::fmt::Debug>(
    mut call: Call<T>,
    probe: &SpawnHangProbe,
    started: &AtomicUsize,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
) {
    await_spawned_cancel_admission(&mut call, probe, started, finished, child_done).await;
    call.handle().cancel();
    let err = drive_spawned_cancel(call, probe, "cancelled Call status")
        .await
        .expect_err("cancelled");
    assert_eq!(err.code(), Code::Cancelled, "{err}");
    await_spawned_cancel_drop(probe, finished, child_done).await;
}

async fn assert_spawned_cancel_on_every_shape(
    client: &GreeterClient,
    probe: &SpawnHangProbe,
    started: &AtomicUsize,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
) {
    assert_spawned_cancel_dropped(
        client.say_hello(Request::new(req("ada"))),
        probe,
        started,
        finished,
        child_done,
    )
    .await;
    assert_spawned_cancel_dropped(
        client.server_hello(Request::new(req("ada"))),
        probe,
        started,
        finished,
        child_done,
    )
    .await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_spawned_cancel_dropped(call, probe, started, finished, child_done).await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_spawned_cancel_dropped(call, probe, started, finished, child_done).await;
    drop(tx);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawned_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let (addr, listener) = bind().await;
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let call = client.say_hello(Request::new(req("ada")));
    assert_spawned_cancel_dropped(call, &child_probe, &started, &finished, &child_done).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawned_streaming_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let (addr, listener) = bind().await;
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, call) = client.client_hello(Request::new(()));
    assert_spawned_cancel_dropped(call, &child_probe, &started, &finished, &child_done).await;
    drop(tx);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawned_server_streaming_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let (addr, listener) = bind().await;
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let call = client.server_hello(Request::new(req("ada")));
    assert_spawned_cancel_dropped(call, &child_probe, &started, &finished, &child_done).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawned_bidi_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let (addr, listener) = bind().await;
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_spawned_cancel_dropped(call, &child_probe, &started, &finished, &child_done).await;
    drop(tx);
    task.abort();
}

async fn assert_controlled_spawned_cancel<T: std::fmt::Debug>(
    mut call: Call<T>,
    probe: &FixtureHandlerProbe,
    child_probe: &SpawnHangProbe,
    started: &AtomicUsize,
    finished: &AtomicUsize,
    child_done: &AtomicUsize,
) {
    let expected = probe.admitted.load(Ordering::Relaxed) + 1;
    await_spawned_cancel_admission(&mut call, child_probe, started, finished, child_done).await;
    assert_eq!(probe.admitted.load(Ordering::Relaxed), expected);
    tokio::time::advance(Duration::from_millis(40)).await;
    assert_fixture_pending(std::pin::Pin::new(&mut call)).await;
    assert_eq!(finished.load(Ordering::Relaxed), 0);
    call.handle().cancel();
    let err = drive_frozen_fixture(call, "cancel admitted TLS call")
        .await
        .expect_err("cancelled");
    assert_eq!(err.code(), Code::Cancelled, "{err}");
    await_spawned_cancel_drop(child_probe, finished, child_done).await;
    // A cancellation token alone does not prove the parent future was dropped.
    await_fixture_drop(probe, expected).await;
    assert_eq!(finished.load(Ordering::Relaxed), 0, "handler completed");
}

#[tokio::test(start_paused = true)]
async fn tls_spawned_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let probe = Arc::new(FixtureHandlerProbe::default());
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let service = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::clone(&child_probe),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(drive_frozen_fixture(tls_channel(addr), "TLS connect").await);
    assert_controlled_spawned_cancel(
        client.say_hello(Request::new(req("ada"))),
        &probe,
        &child_probe,
        &started,
        &finished,
        &child_done,
    )
    .await;
    assert_controlled_spawned_cancel(
        client.server_hello(Request::new(req("ada"))),
        &probe,
        &child_probe,
        &started,
        &finished,
        &child_done,
    )
    .await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_controlled_spawned_cancel(call, &probe, &child_probe, &started, &finished, &child_done)
        .await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_controlled_spawned_cancel(call, &probe, &child_probe, &started, &finished, &child_done)
        .await;
    drop(tx);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_spawned_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_spawned_cancel_on_every_shape(&client, &child_probe, &started, &finished, &child_done)
        .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_spawned_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_spawned_cancel_on_every_shape(&client, &child_probe, &started, &finished, &child_done)
        .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_spawned_work_stops_when_the_client_cancels() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let child_probe = SpawnHangProbe::pending();
    let (client_io, server_io) = duplex_pair();
    let hang = SpawnHang {
        probe: Arc::clone(&child_probe),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let server = tokio::spawn(async move {
        GreeterServer::new(hang)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_spawned_cancel_on_every_shape(&client, &child_probe, &started, &finished, &child_done)
        .await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_cancels_a_server_stream_before_headers() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let hang = SpawnHang {
        probe: Arc::new(SpawnHangProbe::default()),
        started: Arc::clone(&started),
        finished: Arc::clone(&finished),
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let mut request = Request::new(req("ada"));
    request.set_timeout(Duration::from_millis(80));
    let err = client.server_hello(request).await.expect_err("deadline");
    assert_eq!(err.code(), Code::DeadlineExceeded, "{err}");
    wait_flag(&child_done).await;
    assert_eq!(finished.load(Ordering::Relaxed), 0);
    assert!(started.load(Ordering::Relaxed) >= 1);
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn spawned_work_stops_when_the_deadline_fires() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(FixtureHandlerProbe::default());
    let (addr, listener) = bind().await;
    let hang = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::new(SpawnHangProbe::default()),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .intercept(interceptor_server_set_timeout)
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(drive_frozen_fixture(channel(addr), "TCP connect").await);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(20),
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn tls_spawned_work_stops_when_the_deadline_fires() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(FixtureHandlerProbe::default());
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let hang = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::new(SpawnHangProbe::default()),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .intercept(interceptor_server_set_timeout)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(drive_frozen_fixture(tls_channel(addr), "TLS connect").await);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(20),
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn mtls_spawned_work_stops_when_the_deadline_fires() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(FixtureHandlerProbe::default());
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let hang = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::new(SpawnHangProbe::default()),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .intercept(interceptor_server_set_timeout)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(
        drive_frozen_fixture(tls_channel_with(addr, client_tls), "mTLS connect").await,
    );
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(20),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn unix_spawned_work_stops_when_the_deadline_fires() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(FixtureHandlerProbe::default());
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let hang = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::new(SpawnHangProbe::default()),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .intercept(interceptor_server_set_timeout)
            .serve_unix(sock)
            .await
            .ok();
    });
    await_fixture_unix_listener(&path).await;
    let client =
        GreeterClient::new(drive_frozen_fixture(unix_channel(&path), "Unix connect").await);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(20),
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn from_io_spawned_work_stops_when_the_deadline_fires() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(FixtureHandlerProbe::default());
    let (client_io, server_io) = duplex_pair();
    let hang = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::new(SpawnHangProbe::default()),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let server = tokio::spawn(async move {
        GreeterServer::new(hang)
            .intercept(interceptor_server_set_timeout)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        drive_frozen_fixture(Channel::from_io(client_io, "localhost"), "from_io connect")
            .await
            .expect("from_io"),
    );
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(20),
    )
    .await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawned_work_stops_when_the_rpc_completes() {
    let child_done = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = SpawnOk {
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    wait_flag(&child_done).await;

    child_done.store(0, Ordering::Relaxed);
    let _ = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    wait_flag(&child_done).await;

    child_done.store(0, Ordering::Relaxed);
    let (tx, call) = client.client_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("client-stream");
    wait_flag(&child_done).await;

    child_done.store(0, Ordering::Relaxed);
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("bidi");
    wait_flag(&child_done).await;
    task.abort();
}

async fn assert_spawned_complete_on_every_shape(client: &GreeterClient, child_done: &AtomicUsize) {
    child_done.store(0, Ordering::Relaxed);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    wait_flag(child_done).await;

    child_done.store(0, Ordering::Relaxed);
    let _ = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    wait_flag(child_done).await;

    child_done.store(0, Ordering::Relaxed);
    let (tx, call) = client.client_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("client-stream");
    wait_flag(child_done).await;

    child_done.store(0, Ordering::Relaxed);
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.close();
    let _ = call.await.expect("bidi");
    wait_flag(child_done).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_spawned_work_stops_when_the_rpc_completes() {
    let child_done = Arc::new(AtomicUsize::new(0));
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let svc = SpawnOk {
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_spawned_complete_on_every_shape(&client, &child_done).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_spawned_work_stops_when_the_rpc_completes() {
    let child_done = Arc::new(AtomicUsize::new(0));
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let svc = SpawnOk {
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_spawned_complete_on_every_shape(&client, &child_done).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_spawned_work_stops_when_the_rpc_completes() {
    let child_done = Arc::new(AtomicUsize::new(0));
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let svc = SpawnOk {
        child_done: Arc::clone(&child_done),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_spawned_complete_on_every_shape(&client, &child_done).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_spawned_work_stops_when_the_rpc_completes() {
    let child_done = Arc::new(AtomicUsize::new(0));
    let (client_io, server_io) = duplex_pair();
    let svc = SpawnOk {
        child_done: Arc::clone(&child_done),
    };
    let server = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_spawned_complete_on_every_shape(&client, &child_done).await;
    server.abort();
}
