use super::*;

fn assert_connect_refused_fast(err: &Status, started: Instant) {
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "refused connect took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_times_out_when_the_peer_never_speaks_http2() {
    let (addr, listener) = bind().await;
    let started = Instant::now();
    let err = Channel::connect_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_millis(80)),
    )
    .await
    .expect_err("handshake should time out");
    assert_handshake_timed_out(&err, started);
    drop(listener);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_connect_times_out_when_the_peer_never_speaks() {
    let (addr, listener) = bind().await;
    let started = Instant::now();
    let err = Channel::connect_tls_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_millis(80)),
        client_ca(),
    )
    .await
    .expect_err("handshake should time out");
    assert_handshake_timed_out(&err, started);
    drop(listener);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_connect_times_out_when_the_peer_never_speaks() {
    let (addr, listener) = bind().await;
    let started = Instant::now();
    let err = Channel::connect_tls_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_millis(80)),
        client_mtls(),
    )
    .await
    .expect_err("handshake should time out");
    assert_handshake_timed_out(&err, started);
    drop(listener);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connect_to_a_closed_port_fails_fast() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let started = Instant::now();
    let err = Channel::connect_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_secs(20)),
    )
    .await
    .expect_err("closed port");
    assert_connect_refused_fast(&err, started);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_connect_to_a_closed_port_fails_fast() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let started = Instant::now();
    let err = Channel::connect_tls_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_secs(20)),
        client_ca(),
    )
    .await
    .expect_err("closed port");
    assert_connect_refused_fast(&err, started);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_connect_to_a_closed_port_fails_fast() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let started = Instant::now();
    let err = Channel::connect_tls_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_secs(20)),
        client_mtls(),
    )
    .await
    .expect_err("closed port");
    assert_connect_refused_fast(&err, started);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_connect_to_a_missing_path_fails_fast() {
    let (path, _guard) = unix_test_path();
    let started = Instant::now();
    let err = Channel::connect_unix_with(
        &path,
        ChannelConfig::new().connect_timeout(Duration::from_secs(20)),
    )
    .await
    .expect_err("missing path");
    assert_connect_refused_fast(&err, started);
}

async fn assert_mute_does_not_stop<M>(client: GreeterClient, mute: M) {
    echo_every_shape(&client, None).await;
    drop(mute);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mute_tcp_peer_does_not_stop_the_server_serving() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .handshake_timeout(Duration::from_millis(80))
            .serve_listener(listener)
    })
    .await;
    let mute = tokio::net::TcpStream::connect(addr)
        .await
        .expect("mute connect");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_mute_does_not_stop(GreeterClient::new(channel(addr).await), mute).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mute_tls_peer_does_not_stop_the_server_serving() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .handshake_timeout(Duration::from_millis(80))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let mute = tokio::net::TcpStream::connect(addr)
        .await
        .expect("mute connect");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_mute_does_not_stop(GreeterClient::new(tls_channel(addr).await), mute).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mute_mtls_peer_does_not_stop_the_server_serving() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .handshake_timeout(Duration::from_millis(80))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let mute = tokio::net::TcpStream::connect(addr)
        .await
        .expect("mute connect");
    tokio::time::sleep(Duration::from_millis(150)).await;
    let client_tls = client_mtls();
    assert_mute_does_not_stop(
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
        mute,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mute_unix_peer_does_not_stop_the_server_serving() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .handshake_timeout(Duration::from_millis(80))
            .serve_unix(sock)
    });
    let mut last = None;
    let mute = {
        let mut found = None;
        for _ in 0..80 {
            match tokio::net::UnixStream::connect(&path).await {
                Ok(stream) => {
                    found = Some(stream);
                    break;
                }
                Err(e) => {
                    last = Some(e);
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
        found.unwrap_or_else(|| panic!("mute unix: {last:?}"))
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_mute_does_not_stop(GreeterClient::new(unix_channel(&path).await), mute).await;
    task.abort();
}
