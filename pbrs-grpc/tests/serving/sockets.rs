use super::*;

fn source_bind() -> SocketAddr {
    SocketAddr::new(proven_source_bind_ip(), 0)
}

/// macOS `lo0` has only `127.0.0.1`; `127.0.0.2` is `AddrNotAvailable`.
fn loopback_alias() -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2))
}

/// Kernel-chosen IPv4 toward a public address is a candidate, not a proof.
fn udp_route_ipv4() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(8, 8, 8, 8), 443)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

fn source_bind_candidates() -> impl Iterator<Item = IpAddr> {
    let alias = loopback_alias();
    let routed = udp_route_ipv4()
        .map(IpAddr::V4)
        .filter(move |ip| *ip != alias);
    std::iter::once(alias).chain(routed)
}

fn prove_source_bind(source: IpAddr) -> std::io::Result<bool> {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let dest = listener.local_addr()?;
    let socket = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )?;
    socket.bind(&socket2::SockAddr::from(SocketAddr::new(source, 0)))?;
    let (tx, rx) = std::sync::mpsc::channel();
    let _acceptor = std::thread::spawn(move || {
        let _ = tx.send(listener.accept());
    });
    socket.connect_timeout(&socket2::SockAddr::from(dest), Duration::from_secs(2))?;
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok((_, peer))) => Ok(peer.ip() == source),
        Ok(Err(err)) => Err(err),
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "accept timed out",
        )),
    }
}

fn proven_source_bind_ip() -> IpAddr {
    static IP: OnceLock<IpAddr> = OnceLock::new();
    *IP.get_or_init(|| {
        let mut last = None;
        for source in source_bind_candidates() {
            match prove_source_bind(source) {
                Ok(true) => return source,
                Ok(false) => last = Some(format!("{source}: peer IP mismatch")),
                Err(err) => last = Some(format!("{source}: {err}")),
            }
        }
        panic!("no candidate proves source bind ({last:?}); AddrNotAvailable is not success");
    })
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_send_compressed_gzips_every_shape() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .send_compressed()
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let channel = Channel::connect_unix(&path)
        .await
        .expect("connect")
        .send_compressed();
    gzip_every_shape(&GreeterClient::new(channel)).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_interceptor_rejects_with_typed_status() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(Channel::connect_unix(&path).await.expect("connect"));
    assert_greeter_blocked_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_client_interceptor_rejects_with_typed_status() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(Channel::connect_unix(&path).await.expect("connect"))
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_greeter_blocked_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_client_interceptor_sees_every_shape_context() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(require_stamped_context)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(Channel::connect_unix(&path).await.expect("connect"))
        .intercept(stamp_outgoing_context);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generated_handler_sees_unix_peer_cred() {
    struct SeesUnix;

    impl Greeter for SeesUnix {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            let msg = sees_unix(request)?;
            Ok(Response::new(common::reply(common::name_of_request(&msg))))
        }

        async fn client_hello(
            &self,
            request: Request<pbrs_grpc::Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            let _ = sees_unix(request)?;
            Ok(Response::new(common::reply("ada")))
        }

        async fn server_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
            let msg = sees_unix(request)?;
            Ok(echo_named_stream(common::name_of_request(&msg)))
        }

        async fn stream_hello(
            &self,
            request: Request<pbrs_grpc::Streaming<HelloRequest>>,
        ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
            let _ = sees_unix(request)?;
            Ok(echo_named_stream("ada".into()))
        }
    }

    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(SeesUnix)
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_unix_until_shutdown_serves_then_drains() {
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
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("unix drain hung")
        .expect("join");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_unix_unlink_until_shutdown_replaces_leftover_then_drains() {
    let (path, _guard) = unix_test_path();
    let leftover = tokio::net::UnixListener::bind(&path).expect("stale");
    drop(leftover);
    let sock = path.clone();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_unix_unlink_until_shutdown(sock, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("unix unlink drain hung")
        .expect("join");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_interceptor_sees_unix_localhost_authority() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.authority() != Some("localhost") {
                    return Err(Status::internal(format!(
                        "unix server authority {:?}",
                        rpc.authority()
                    )));
                }
                if rpc.scheme() != Some("http") {
                    return Err(Status::internal(format!(
                        "unix https_scheme must stay http, got {:?}",
                        rpc.scheme()
                    )));
                }
                Ok(())
            })
            .serve_unix_listener(listener)
            .await
            .ok();
    });
    let channel = Channel::connect_unix(&path)
        .await
        .expect("connect")
        .https_scheme();
    assert_eq!(channel.authority(), "localhost");
    assert_eq!(channel.scheme(), "http");
    let client = GreeterClient::new(channel);
    assert_eq!(client.authority(), "localhost");
    assert_eq!(client.scheme(), "http");
    assert!(
        client.grpc_user_agent().starts_with("pbrs-grpc/"),
        "{}",
        client.grpc_user_agent()
    );
    let client = client.intercept(|call: &mut Outgoing<'_>| {
        if call.authority() != "localhost" {
            return Err(Status::internal(format!(
                "authority {} want localhost",
                call.authority()
            )));
        }
        if call.scheme() != "http" {
            return Err(Status::internal(format!(
                "unix https_scheme must stay http, got {}",
                call.scheme()
            )));
        }
        Ok(())
    });
    echo_every_shape(&client, None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_lazy_fails_fast_when_nothing_is_listening() {
    let (path, _guard) = unix_test_path();
    assert_lazy_fails_fast(GreeterClient::new(
        Channel::connect_unix_lazy(&path).expect("lazy"),
    ))
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_wait_for_ready_completes_once_the_server_listens() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path).expect("lazy");
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, true, async {
        let sock = path.clone();
        tokio::spawn(async move {
            GreeterServer::new(Echo).serve_unix(sock).await.ok();
        })
    })
    .await;
}

#[tokio::test]
async fn extra_connections_are_refused_when_the_cap_is_hit() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_listener(listener)
    })
    .await;
    let first = channel(addr).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_with(addr, refuse_connect_cfg()).await,
        channel(addr),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_extra_connections_are_refused_when_the_cap_is_hit() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let first = tls_channel_with(addr, client_tls.clone()).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_tls_with(addr, refuse_connect_cfg(), client_tls.clone()).await,
        tls_channel_with(addr, client_tls),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_extra_connections_are_refused_when_the_cap_is_hit() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let first = tls_channel_with(addr, client_tls.clone()).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_tls_with(addr, refuse_connect_cfg(), client_tls.clone()).await,
        tls_channel_with(addr, client_tls),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_extra_connections_are_refused_when_the_cap_is_hit() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .max_concurrent_connections(1)
            .serve_unix(sock)
    });
    let first = unix_channel(&path).await;
    assert_cap_refuses_then_echo(
        first,
        Channel::connect_unix_with(&path, refuse_connect_cfg()).await,
        unix_channel(&path),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tcp_keepalive_still_serves() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .tcp_keepalive(Duration::from_secs(15))
            .serve_listener(listener)
    })
    .await;
    let cfg = ChannelConfig::new().tcp_keepalive(Duration::from_secs(15));
    let mut last = None;
    let connected = {
        let mut found = None;
        for _ in 0..80 {
            match Channel::connect_with(addr, cfg).await {
                Ok(channel) => {
                    found = Some(channel);
                    break;
                }
                Err(e) => {
                    last = Some(e);
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
        found.unwrap_or_else(|| panic!("connect with tcp keepalive: {last:?}"))
    };
    echo_every_shape(&GreeterClient::new(connected), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_tcp_keepalive_still_serves() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .tcp_keepalive(Duration::from_secs(15))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let channel = tls_channel_cfg(
        addr,
        client_tls,
        ChannelConfig::new().tcp_keepalive(Duration::from_secs(15)),
    )
    .await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_tcp_keepalive_still_serves() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .tcp_keepalive(Duration::from_secs(15))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let channel = tls_channel_cfg(
        addr,
        client_tls,
        ChannelConfig::new().tcp_keepalive(Duration::from_secs(15)),
    )
    .await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[tokio::test]
async fn local_address_is_the_peer_the_server_sees() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let flag = Arc::clone(&seen);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                let n = match rpc.remote_addr() {
                    Some(remote) if remote.ip() == source_bind().ip() => 1,
                    _ => 2,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_listener(listener)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        channel_cfg(addr, ChannelConfig::new().local_address(source_bind())).await,
    );
    echo_every_shape(&client, None).await;
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test]
async fn tls_local_address_is_the_peer_the_server_sees() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let flag = Arc::clone(&seen);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                let n = match rpc.remote_addr() {
                    Some(remote) if remote.ip() == source_bind().ip() => 1,
                    _ => 2,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_ca();
    let channel = tls_channel_cfg(
        addr,
        client_tls,
        ChannelConfig::new().local_address(source_bind()),
    )
    .await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    task.abort();
}

#[tokio::test]
async fn mtls_local_address_is_the_peer_the_server_sees() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let flag = Arc::clone(&seen);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                let n = match rpc.remote_addr() {
                    Some(remote) if remote.ip() == source_bind().ip() => 1,
                    _ => 2,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let channel = tls_channel_cfg(
        addr,
        client_tls,
        ChannelConfig::new().local_address(source_bind()),
    )
    .await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_local_address_is_skipped() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    let channel = unix_channel_with(&path, ChannelConfig::new().local_address(source_bind())).await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_local_address_is_skipped() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let channel = Channel::from_io_with(
        client_io,
        "localhost",
        ChannelConfig::new().local_address(source_bind()),
    )
    .await
    .expect("from_io");
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_keepalive_still_serves() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .keep_alive_interval(Duration::from_millis(50))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let channel = tls_channel_cfg(
        addr,
        client_tls,
        ChannelConfig::new().keep_alive_interval(Duration::from_millis(50)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_keepalive_still_serves() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .keep_alive_interval(Duration::from_millis(50))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let channel = tls_channel_cfg(
        addr,
        client_tls,
        ChannelConfig::new().keep_alive_interval(Duration::from_millis(50)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_keepalive_still_serves() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .keep_alive_interval(Duration::from_millis(50))
            .serve_unix(sock)
    });
    let channel = unix_channel_with(
        &path,
        ChannelConfig::new().keep_alive_interval(Duration::from_millis(50)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_keepalive_still_serves() {
    let (client_io, server_io) = duplex_pair();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .keep_alive_interval(Duration::from_millis(50))
            .serve_connection(server_io)
            .await
            .ok();
    });
    let channel = Channel::from_io_with(
        client_io,
        "localhost",
        ChannelConfig::new().keep_alive_interval(Duration::from_millis(50)),
    )
    .await
    .expect("from_io");
    tokio::time::sleep(Duration::from_millis(120)).await;
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[cfg(unix)]
fn sees_unix<T>(request: Request<T>) -> Result<T, Status> {
    if request.remote_addr().is_some() || request.local_addr().is_some() {
        return Err(Status::internal("unix has no std::net::SocketAddr"));
    }
    if request.peer_identity().is_some() {
        return Err(Status::internal("unix has no TLS client certificate"));
    }
    if request.scheme() != Some("http") {
        return Err(Status::internal(format!("scheme {:?}", request.scheme())));
    }
    if request.authority() != Some("localhost") {
        return Err(Status::internal(format!(
            "authority {:?}",
            request.authority()
        )));
    }
    let Some(cred) = request.peer_cred() else {
        return Err(Status::internal("missing peer_cred"));
    };
    if cred.pid() != Some(std::process::id()) {
        return Err(Status::internal(format!(
            "pid {:?} want {}",
            cred.pid(),
            std::process::id()
        )));
    }
    let (msg, parts) = request.into_message_and_parts();
    if parts.peer_cred() != Some(cred) {
        return Err(Status::internal("parts dropped peer_cred"));
    }
    Ok(msg)
}
