use super::*;

async fn serve_tls_at(
    addr: SocketAddr,
    tls: ServerTls,
) -> Result<tokio::task::JoinHandle<()>, Status> {
    let mut last = Status::unavailable("bind");
    for _ in 0..100 {
        match TcpListener::bind(addr).await {
            Ok(listener) => return Ok(serve_tls_on(listener, tls)),
            Err(e) => {
                last = Status::unavailable(e.to_string());
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    Err(last)
}

async fn assert_dead_channel_redials(client: &GreeterClient) {
    // The first attempt can still land on the dying connection (`ready`
    // succeeded, then GOAWAY). Unary and server-streaming retry that redial
    // after request bytes; client-streaming and bidi retry before HEADERS.
    // This loop also covers a rebound listener that is not yet accepting.
    let streamed = until_ok("client-stream after", || {
        let (tx, call) = client.client_hello(Request::new(()));
        async move {
            tx.send(req("after")).await?;
            tx.close();
            call.await
        }
    })
    .await;
    assert_eq!(name_of(streamed.get_ref()), "after");
    let bidi = until_ok("bidi after", || {
        let (tx, call) = client.stream_hello(Request::new(()));
        async move {
            tx.send(req("after")).await?;
            tx.close();
            call.await
        }
    })
    .await;
    let mut inbound = bidi.into_inner();
    let first = inbound
        .message()
        .await
        .expect("bidi item")
        .expect("bidi first");
    assert_eq!(name_of(&first), "after");
    let after = until_ok("unary after", || {
        client.say_hello(Request::new(req("after")))
    })
    .await;
    assert_eq!(name_of(after.get_ref()), "after");
    echo_every_shape(client, None).await;
}

async fn assert_dead_channel_fails_fast(client: &GreeterClient) {
    tokio::time::timeout(Duration::from_secs(2), assert_gone_on_every_shape(client))
        .await
        .expect("reconnect to a closed port hung");
}

#[cfg(unix)]
async fn serve_unix_echo_unlink(path: std::path::PathBuf) -> tokio::task::JoinHandle<()> {
    let mut last = Status::unavailable("bind");
    for _ in 0..100 {
        let sock = path.clone();
        let handle = tokio::spawn(async move {
            GreeterServer::new(Echo).serve_unix_unlink(sock).await.ok();
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        if !handle.is_finished() {
            return handle;
        }
        last = Status::unavailable("unix unlink bind failed");
    }
    panic!("unix rebind: {last}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dead_channel_redials_the_same_address() {
    let (addr, client, guard) = spawn_greeter(Echo).await.expect("spawn");
    echo_every_shape(&client, None).await;
    drop(guard);
    let _guard = serve_at(addr, Echo, ServerConfig::default())
        .await
        .expect("rebind");
    assert_dead_channel_redials(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_a_dead_channel_redials_the_same_address() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let tls = tls.clone();
        async move {
            GreeterServer::new(Echo)
                .serve_tls_with_shutdown(listener, std::future::pending(), tls)
                .await
                .ok();
        }
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    echo_every_shape(&client, None).await;
    task.abort();
    let _rebind = serve_tls_at(addr, tls).await.expect("rebind");
    assert_dead_channel_redials(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_a_dead_channel_redials_the_same_address() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let tls = tls.clone();
        async move {
            GreeterServer::new(Echo)
                .serve_tls_with_shutdown(listener, std::future::pending(), tls)
                .await
                .ok();
        }
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    echo_every_shape(&client, None).await;
    task.abort();
    let _rebind = serve_tls_at(addr, tls).await.expect("rebind");
    assert_dead_channel_redials(&client).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_a_dead_channel_redials_the_same_path() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let client = GreeterClient::new(unix_channel(&path).await);
    echo_every_shape(&client, None).await;
    task.abort();
    let _rebind = serve_unix_echo_unlink(path).await;
    assert_dead_channel_redials(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dead_channel_fails_fast_when_nothing_is_listening() {
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_with_shutdown(listener, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    echo_every_shape(&client, None).await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("drain must finish")
        .expect("join");
    assert_dead_channel_fails_fast(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_a_dead_channel_fails_fast_when_nothing_is_listening() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(
                listener,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    echo_every_shape(&client, None).await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("drain must finish")
        .expect("join");
    assert_dead_channel_fails_fast(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_a_dead_channel_fails_fast_when_nothing_is_listening() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(
                listener,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    echo_every_shape(&client, None).await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("drain must finish")
        .expect("join");
    assert_dead_channel_fails_fast(&client).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_a_dead_channel_fails_fast_when_nothing_is_listening() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_unix_until_shutdown(sock, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    echo_every_shape(&client, None).await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("drain must finish")
        .expect("join");
    assert_dead_channel_fails_fast(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_lazy_fails_fast_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    assert_lazy_fails_fast(GreeterClient::new(
        Channel::connect_lazy(addr).expect("lazy"),
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_connect_lazy_fails_fast_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let client_tls = client_ca();
    assert_lazy_fails_fast(GreeterClient::new(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_connect_lazy_fails_fast_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let client_tls = client_mtls();
    assert_lazy_fails_fast(GreeterClient::new(
        Channel::connect_tls_lazy(addr, client_tls).expect("lazy"),
    ))
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy");
    let client = GreeterClient::new(channel);
    // Creating a Call does not start the RPC; first poll does. Drive all
    // four shapes long enough to prove they are retrying, then listen.
    wait_then_complete_every_shape(&client, true, async move {
        serve_on(reserved.listen(), Echo, ServerConfig::default())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy").wait_for_ready();
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, false, async move {
        serve_on(reserved.listen(), Echo, ServerConfig::default())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, true, async move {
        serve_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, false, async move {
        serve_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, true, async move {
        serve_tls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, false, async move {
        serve_tls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let client = GreeterClient::new(channel);
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_opt_out_every_shape(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    let client = GreeterClient::new(channel);
    let timeout = Duration::from_millis(80);
    let min = Duration::from_millis(50);
    let max = Duration::from_secs(2);
    assert_deadline_in(
        client.say_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    assert_deadline_in(
        client.server_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    let (tx, call) = client.client_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let client = GreeterClient::new(channel);
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_opt_out_every_shape(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    let client = GreeterClient::new(channel);
    let timeout = Duration::from_millis(80);
    let min = Duration::from_millis(50);
    let max = Duration::from_secs(2);
    assert_deadline_in(
        client.say_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    assert_deadline_in(
        client.server_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    let (tx, call) = client.client_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy").wait_for_ready();
    let client = GreeterClient::new(channel);
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_opt_out_every_shape(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy");
    let client = GreeterClient::new(channel);
    let timeout = Duration::from_millis(80);
    let min = Duration::from_millis(50);
    let max = Duration::from_secs(2);
    assert_deadline_in(
        client.say_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    assert_deadline_in(
        client.server_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    let (tx, call) = client.client_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_connected_after_eager_connect() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let channel = channel_with(addr, ChannelConfig::new()).await;
    assert!(channel.connected(), "eager connect holds a socket");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_idle_clears_connected() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let channel = channel_with(addr, client_idle_cfg()).await;
    assert!(channel.connected(), "dial is live");
    let client = GreeterClient::new(channel.clone());
    echo_every_shape(&client, None).await;
    assert!(channel.connected(), "rpcs reuse the dial");
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!channel.connected(), "idle must drop the socket");
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(&client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
    assert!(channel.connected(), "next RPC redials");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_from_io_age_clears_connected() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io_with(client_io, "localhost", client_age_cfg())
        .await
        .expect("from_io");
    assert!(channel.connected(), "from_io holds the duplex");
    let client = GreeterClient::new(channel.clone());
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("before age");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        !channel.connected(),
        "from_io age must drop the socket without redial"
    );
    server.abort();
}

fn interceptor_require_connected(want: bool) -> impl Fn(&mut Outgoing<'_>) -> Result<(), Status> {
    move |call| {
        if call.connected() != want {
            return Err(Status::internal(if call.connected() {
                "connected"
            } else {
                "not connected"
            }));
        }
        Ok(())
    }
}

fn interceptor_lazy_disconnected_wait_for_ready(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if call.connected() {
        return Err(Status::internal("lazy first RPC must not see a socket"));
    }
    if !call.wait_for_ready() {
        return Err(Status::internal(
            "wait-for-ready overlay must still be visible",
        ));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interceptor_sees_eager_channel_connected() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel_with(addr, ChannelConfig::new()).await)
        .intercept(interceptor_require_connected(true));
    echo_every_shape(&client, None).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interceptor_sees_lazy_disconnected_despite_wait_for_ready() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let channel = Channel::connect_lazy(addr).expect("lazy");
    assert!(!channel.connected(), "connect_lazy must not hold a socket");
    let first = GreeterClient::new(channel.clone().wait_for_ready())
        .intercept(interceptor_lazy_disconnected_wait_for_ready);
    first
        .say_hello(Request::new(req("ada")))
        .await
        .expect("lazy first RPC");
    assert!(channel.connected(), "first RPC must leave a live socket");
    let reuse = GreeterClient::new(channel).intercept(interceptor_require_connected(true));
    reuse
        .say_hello(Request::new(req("ada")))
        .await
        .expect("reuse");
    task.abort();
}

#[tokio::test]
async fn interceptor_sees_from_io_connected() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_require_connected(true));
    echo_every_shape(&client, None).await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn interceptor_sees_idle_clear_before_redial() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let channel = channel_with(addr, client_idle_cfg()).await;
    let client = GreeterClient::new(channel.clone());
    echo_every_shape(&client, None).await;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!channel.connected(), "idle must drop the socket");
    let redial =
        GreeterClient::new(channel.clone()).intercept(interceptor_require_connected(false));
    redial
        .say_hello(Request::new(req("ada")))
        .await
        .expect("redial");
    assert!(
        channel.connected(),
        "next RPC redials after the interceptor"
    );
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_socket_serves() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.remote_addr().is_some() || rpc.local_addr().is_some() {
                    return Err(Status::internal("unix has no std::net::SocketAddr"));
                }
                if rpc.peer_identity().is_some() {
                    return Err(Status::internal("unix has no TLS client certificate"));
                }
                let Some(cred) = rpc.peer_cred() else {
                    return Err(Status::internal("unix missing peer_cred"));
                };
                if cred.pid() != Some(std::process::id()) {
                    return Err(Status::internal(format!(
                        "unix pid {:?} want {}",
                        cred.pid(),
                        std::process::id()
                    )));
                }
                if rpc.scheme() != Some("http") {
                    return Err(Status::internal(format!("unix scheme {:?}", rpc.scheme())));
                }
                Ok(())
            })
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let channel = Channel::connect_unix(&path).await.expect("connect");
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

fn stamp_gone<T>(mut request: Request<T>) -> Request<T> {
    request.set_timeout(Duration::from_millis(200));
    request
}

fn assert_gone(err: &Status) {
    assert!(
        matches!(
            err.code(),
            Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled
        ),
        "{err}"
    );
}

async fn assert_gone_on_every_shape(client: &GreeterClient) {
    let err = client
        .say_hello(stamp_gone(Request::new(req("gone"))))
        .await
        .expect_err("unary");
    assert_gone(&err);
    let err = client
        .server_hello(stamp_gone(Request::new(req("gone"))))
        .await
        .expect_err("server-stream");
    assert_gone(&err);
    let (tx, call) = client.client_hello(stamp_gone(Request::new(())));
    let err = call.await.expect_err("client-stream");
    assert_gone(&err);
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_gone(Request::new(())));
    let err = call.await.expect_err("bidi");
    assert_gone(&err);
    drop(tx);
}
