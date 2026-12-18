use super::*;

#[tokio::test(start_paused = true)]
async fn a_client_interceptor_can_set_a_deadline() {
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
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });

    let client = GreeterClient::new(drive_frozen_fixture(channel(addr), "TCP connect").await)
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_timeout(Duration::from_millis(40));
            Ok(())
        });
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(40),
    )
    .await;
    task.abort();
}

fn interceptor_set_timeout(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.set_timeout(Duration::from_millis(40));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn a_tls_client_interceptor_can_set_a_deadline() {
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
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(drive_frozen_fixture(tls_channel(addr), "TLS connect").await)
        .intercept(interceptor_set_timeout);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(40),
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn an_mtls_client_interceptor_can_set_a_deadline() {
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
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(
        drive_frozen_fixture(tls_channel_with(addr, client_tls), "mTLS connect").await,
    )
    .intercept(interceptor_set_timeout);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(40),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn a_unix_client_interceptor_can_set_a_deadline() {
    let started = Arc::new(AtomicUsize::new(0));
    let finished = Arc::new(AtomicUsize::new(0));
    let child_done = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(FixtureHandlerProbe::default());
    let (path, _guard) = unix_test_path();
    let hang = ProbedFixtureGreeter {
        inner: SpawnHang {
            probe: Arc::new(SpawnHangProbe::default()),
            started: Arc::clone(&started),
            finished: Arc::clone(&finished),
            child_done: Arc::clone(&child_done),
        },
        probe: Arc::clone(&probe),
    };
    let sock = path.clone();
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_unix(sock).await.ok();
    });
    await_fixture_unix_listener(&path).await;
    let client =
        GreeterClient::new(drive_frozen_fixture(unix_channel(&path), "Unix connect").await)
            .intercept(interceptor_set_timeout);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(40),
    )
    .await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn a_from_io_client_interceptor_can_set_a_deadline() {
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
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        drive_frozen_fixture(Channel::from_io(client_io, "localhost"), "from_io connect")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_set_timeout);
    assert_controlled_deadline_on_every_shape(
        &client,
        &probe,
        &started,
        &finished,
        &child_done,
        Duration::from_millis(40),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_sees_a_deadline_instant() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;

    let timeout = Duration::from_secs(5);
    let client = GreeterClient::new(channel(addr).await)
        .timeout(timeout)
        .intercept(require_deadline_instant(timeout));
    echo_every_shape(&client, None).await;

    task.abort();
}

#[tokio::test]
async fn a_tls_client_interceptor_sees_a_deadline_instant() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let timeout = Duration::from_secs(5);
    let client = GreeterClient::new(tls_channel(addr).await)
        .timeout(timeout)
        .intercept(require_deadline_instant(timeout));
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_sees_a_deadline_instant() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let timeout = Duration::from_secs(5);
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .timeout(timeout)
        .intercept(require_deadline_instant(timeout));
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_sees_a_deadline_instant() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let timeout = Duration::from_secs(5);
    let client = GreeterClient::new(unix_channel(&path).await)
        .timeout(timeout)
        .intercept(require_deadline_instant(timeout));
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_sees_a_deadline_instant() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let timeout = Duration::from_secs(5);
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .timeout(timeout)
    .intercept(require_deadline_instant(timeout));
    echo_every_shape(&client, None).await;
    server.abort();
}

fn channel_timeout_cfg() -> ChannelConfig {
    ChannelConfig::new().timeout(Duration::from_millis(40))
}

async fn assert_channel_timeout_expires(ch: Channel) {
    assert_deadline_quickly_on_every_shape(
        &GreeterClient::new(ch).timeout(Duration::from_millis(40)),
        None,
        Duration::from_millis(150),
    )
    .await;
}

async fn assert_channel_config_timeout(ch: Channel) {
    assert_deadline_quickly_on_every_shape(
        &GreeterClient::new(ch),
        None,
        Duration::from_millis(150),
    )
    .await;
}

async fn assert_request_timeout_wins(ch: Channel) {
    slow_every_shape(
        &GreeterClient::new(ch).timeout(Duration::from_millis(40)),
        Some(Duration::from_secs(5)),
    )
    .await;
}

#[tokio::test]
async fn a_channel_timeout_expires_when_the_request_omits_one() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    assert_channel_timeout_expires(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_channel_timeout_expires_when_the_request_omits_one() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_channel_timeout_expires(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_channel_timeout_expires_when_the_request_omits_one() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_channel_timeout_expires(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_channel_timeout_expires_when_the_request_omits_one() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Slow).serve_unix(sock));
    assert_channel_timeout_expires(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_channel_timeout_expires_when_the_request_omits_one() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Slow).serve_connection(server_io));
    assert_channel_timeout_expires(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_channel_config_timeout_is_the_default_rpc_deadline() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    assert_channel_config_timeout(channel_cfg(addr, channel_timeout_cfg()).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_channel_config_timeout_is_the_default_rpc_deadline() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    assert_channel_config_timeout(tls_channel_cfg(addr, client_tls, channel_timeout_cfg()).await)
        .await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_channel_config_timeout_is_the_default_rpc_deadline() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_channel_config_timeout(tls_channel_cfg(addr, client_tls, channel_timeout_cfg()).await)
        .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_channel_config_timeout_is_the_default_rpc_deadline() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Slow).serve_unix(sock));
    assert_channel_config_timeout(unix_channel_with(&path, channel_timeout_cfg()).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_channel_config_timeout_is_the_default_rpc_deadline() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Slow).serve_connection(server_io));
    assert_channel_config_timeout(
        Channel::from_io_with(client_io, "localhost", channel_timeout_cfg())
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_request_timeout_wins_over_the_channel_default() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    assert_request_timeout_wins(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_request_timeout_wins_over_the_channel_default() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_request_timeout_wins(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_request_timeout_wins_over_the_channel_default() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_request_timeout_wins(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_request_timeout_wins_over_the_channel_default() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Slow).serve_unix(sock));
    assert_request_timeout_wins(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_request_timeout_wins_over_the_channel_default() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Slow).serve_connection(server_io));
    assert_request_timeout_wins(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_can_clear_the_channel_timeout() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    let client = clear_timeout_client(channel(addr).await);
    slow_every_shape(&client, None).await;
    task.abort();
}

fn interceptor_clear_timeout(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.clear_timeout();
    Ok(())
}

fn clear_timeout_client(channel: Channel) -> GreeterClient {
    GreeterClient::new(channel)
        .timeout(Duration::from_millis(40))
        .intercept(interceptor_clear_timeout)
}

#[tokio::test]
async fn a_tls_client_interceptor_can_clear_the_channel_timeout() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = clear_timeout_client(tls_channel(addr).await);
    slow_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_can_clear_the_channel_timeout() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = clear_timeout_client(tls_channel_with(addr, client_tls).await);
    slow_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_can_clear_the_channel_timeout() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Slow).serve_unix(sock));
    let client = clear_timeout_client(unix_channel(&path).await);
    slow_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_can_clear_the_channel_timeout() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Slow).serve_connection(server_io));
    let client = clear_timeout_client(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    slow_every_shape(&client, None).await;
    server.abort();
}

fn require_deadline_instant(timeout: Duration) -> impl Fn(&mut Outgoing<'_>) -> Result<(), Status> {
    move |call: &mut Outgoing<'_>| {
        if call.timeout() != Some(timeout) {
            return Err(Status::internal("channel overlay should fill timeout"));
        }
        let Some(deadline) = call.deadline() else {
            return Err(Status::internal("missing deadline Instant"));
        };
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left > timeout {
            return Err(Status::internal("deadline Instant later than timeout"));
        }
        if call.wait_for_ready_is_set() {
            return Err(Status::internal("wait-for-ready should be unset"));
        }
        Ok(())
    }
}

async fn slow_every_shape(client: &GreeterClient, timeout: Option<Duration>) {
    let reply = client
        .say_hello(stamp_timeout(Request::new(req("ada")), timeout))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut stream = client
        .server_hello(stamp_timeout(Request::new(req("ada")), timeout))
        .await
        .expect("server-stream")
        .into_inner();
    assert!(stream.message().await.expect("end").is_none());

    let (tx, call) = client.client_hello(stamp_timeout(Request::new(()), timeout));
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ok");

    let (tx, call) = client.stream_hello(stamp_timeout(Request::new(()), timeout));
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    assert!(inbound.message().await.expect("end").is_none());
}
