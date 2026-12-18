use super::*;

pub(super) const CA: &str = include_str!("../tls_data/ca.crt");

pub(super) const SERVER_CERT: &str = include_str!("../tls_data/server.crt");

pub(super) const SERVER_KEY: &str = include_str!("../tls_data/server.key");

pub(super) const CLIENT_CERT: &str = include_str!("../tls_data/client.crt");

pub(super) const CLIENT_KEY: &str = include_str!("../tls_data/client.key");

pub(super) fn server_identity() -> Identity {
    Identity::from_pem(SERVER_CERT, SERVER_KEY).expect("server identity")
}

pub(super) fn client_identity() -> Identity {
    Identity::from_pem(CLIENT_CERT, CLIENT_KEY).expect("client identity")
}

/// A service written without any generated code, mounted on the public API.
pub(super) struct Reverser {
    pub(super) seen: Arc<AtomicUsize>,
    /// When `Some`, every call must expose this leaf on `Rpc` and `Request`.
    pub(super) want_leaf: Option<Arc<[u8]>>,
}

impl Reverser {
    pub(super) fn new(seen: Arc<AtomicUsize>) -> Self {
        Self {
            seen,
            want_leaf: None,
        }
    }

    pub(super) fn mtls(seen: Arc<AtomicUsize>, leaf: impl Into<Arc<[u8]>>) -> Self {
        Self {
            seen,
            want_leaf: Some(leaf.into()),
        }
    }
}

pub(super) fn reversed_hello(name: &str) -> HelloReply {
    let mut reply = HelloReply::new();
    reply.set_message(name.chars().rev().collect::<String>());
    reply
}

pub(super) fn reversed_stream(name: String) -> Response<pbrs_grpc::Streaming<HelloReply>> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        tx.send(reversed_hello(&name)).await.ok();
    }));
    Response::new(stream)
}

pub(super) fn check_peer<T>(
    request: &Request<T>,
    peer: Option<SocketAddr>,
    local: Option<SocketAddr>,
    tls_id: Option<&PeerIdentity>,
    want_leaf: Option<&[u8]>,
) -> Result<(), Status> {
    let rpc_leaf = tls_id.and_then(PeerIdentity::leaf);
    let req_leaf = request.peer_identity().and_then(PeerIdentity::leaf);
    match (want_leaf, rpc_leaf, req_leaf) {
        (None, None, None) => {}
        (Some(want), Some(rpc_leaf), Some(req_leaf)) if rpc_leaf == want && req_leaf == want => {}
        _ => {
            return Err(Status::internal(
                "peer_identity did not match the transport",
            ));
        }
    }
    if let Some(cred) = request.peer_cred() {
        if peer.is_some()
            || local.is_some()
            || request.local_addr().is_some()
            || request.remote_addr().is_some()
        {
            return Err(Status::internal("unix has no std::net::SocketAddr"));
        }
        if cred.pid() != Some(std::process::id()) {
            return Err(Status::internal(format!(
                "unix pid {:?} want {}",
                cred.pid(),
                std::process::id()
            )));
        }
        return Ok(());
    }
    if peer.is_none() && local.is_none() {
        if request.local_addr().is_some() || request.remote_addr().is_some() {
            return Err(Status::internal("from_io must not invent TCP addrs"));
        }
        return Ok(());
    }
    if peer.is_none() {
        return Err(Status::internal("expected a peer address"));
    }
    if local.is_none() || request.local_addr() != local {
        return Err(Status::internal("expected a local address"));
    }
    Ok(())
}

impl Service for Reverser {
    const NAME: &'static str = "demo.Reverser";

    async fn call(&self, rpc: Rpc) {
        let seen = Arc::clone(&self.seen);
        let want_leaf = self.want_leaf.clone();
        let peer = rpc.remote_addr();
        let local = rpc.local_addr();
        let tls_id = rpc.peer_identity().cloned();
        match rpc.method() {
            "Reverse" => {
                rpc.unary(move |request: Request<HelloRequest>| async move {
                    seen.fetch_add(1, Ordering::Relaxed);
                    check_peer(&request, peer, local, tls_id.as_ref(), want_leaf.as_deref())?;
                    Ok(Response::new(reversed_hello(&name_of_request(
                        request.get_ref(),
                    ))))
                })
                .await;
            }
            "Server" => {
                rpc.server_streaming(move |request: Request<HelloRequest>| async move {
                    seen.fetch_add(1, Ordering::Relaxed);
                    check_peer(&request, peer, local, tls_id.as_ref(), want_leaf.as_deref())?;
                    Ok(reversed_stream(name_of_request(request.get_ref())))
                })
                .await;
            }
            "Client" => {
                rpc.client_streaming(
                    move |request: Request<pbrs_grpc::Streaming<HelloRequest>>| async move {
                        seen.fetch_add(1, Ordering::Relaxed);
                        check_peer(&request, peer, local, tls_id.as_ref(), want_leaf.as_deref())?;
                        let mut inbound = request.into_inner();
                        let msg = inbound
                            .message()
                            .await?
                            .ok_or_else(|| Status::internal("empty stream"))?;
                        Ok(Response::new(reversed_hello(&name_of_request(&msg))))
                    },
                )
                .await;
            }
            "Bidi" => {
                rpc.bidi_streaming(
                    move |request: Request<pbrs_grpc::Streaming<HelloRequest>>| async move {
                        seen.fetch_add(1, Ordering::Relaxed);
                        check_peer(&request, peer, local, tls_id.as_ref(), want_leaf.as_deref())?;
                        let mut inbound = request.into_inner();
                        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
                        drop(tokio::spawn(async move {
                            loop {
                                match inbound.message().await {
                                    Ok(Some(msg)) => {
                                        if tx
                                            .send(reversed_hello(&name_of_request(&msg)))
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                    Ok(None) => break,
                                    Err(status) => {
                                        tx.fail(status).await;
                                        break;
                                    }
                                }
                            }
                        }));
                        Ok(Response::new(stream))
                    },
                )
                .await;
            }
            _ => rpc.unimplemented(),
        }
    }
}

pub(super) async fn bind() -> (SocketAddr, TcpListener) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    (addr, listener)
}

pub(super) async fn channel(addr: SocketAddr) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect(addr).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}");
}

pub(super) async fn channel_cfg(addr: SocketAddr, cfg: ChannelConfig) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_with(addr, cfg).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}");
}

pub(super) async fn tls_channel_with(addr: SocketAddr, tls: ClientTls) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_tls(addr, tls.clone()).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}");
}

pub(super) async fn tls_channel_cfg(
    addr: SocketAddr,
    tls: ClientTls,
    cfg: ChannelConfig,
) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_tls_with(addr, cfg, tls.clone()).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}");
}

pub(super) async fn tls_channel(addr: SocketAddr) -> Channel {
    tls_channel_with(addr, client_ca()).await
}

pub(super) fn serve_tls_on(listener: TcpListener, tls: ServerTls) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    })
}

pub(super) async fn assert_lazy_fails_fast(client: GreeterClient) {
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("fail-fast hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "fail-fast took {:?}",
        started.elapsed()
    );
}

pub(super) fn assert_handshake_timed_out(err: &Status, started: Instant) {
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    assert!(
        err.message().contains("timed out"),
        "expected timeout status, got {err}"
    );
    assert!(
        started.elapsed() >= Duration::from_millis(50),
        "timed out too fast: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "timed out too slow: {:?}",
        started.elapsed()
    );
}

pub(super) async fn channel_with(addr: SocketAddr, cfg: ChannelConfig) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_with(addr, cfg).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect: {last:?}");
}

pub(super) fn client_idle_cfg() -> ChannelConfig {
    ChannelConfig::new()
        .max_connection_idle(Duration::from_millis(80))
        .keep_alive_interval(Duration::from_millis(20))
}

pub(super) fn client_age_cfg() -> ChannelConfig {
    ChannelConfig::new()
        .max_connection_age(Duration::from_millis(500))
        .max_connection_age_grace(Duration::from_millis(50))
        .keep_alive_interval(Duration::from_millis(20))
}

#[cfg(unix)]
pub(super) struct UnixSockGuard(pub(super) std::path::PathBuf);

#[cfg(unix)]
impl Drop for UnixSockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(unix)]
pub(super) fn unix_test_path() -> (std::path::PathBuf, UnixSockGuard) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let mut path = std::env::temp_dir();
    path.push(format!(
        "pbrs-grpc-{}-{}.sock",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_file(&path);
    (path.clone(), UnixSockGuard(path))
}

#[cfg(unix)]
pub(super) async fn unix_channel(path: &std::path::Path) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_unix(path).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("connect unix {}: {last:?}", path.display());
}

#[cfg(unix)]
pub(super) async fn unix_channel_with(path: &std::path::Path, cfg: ChannelConfig) -> Channel {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_unix_with(path, cfg).await {
            Ok(channel) => return channel,
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("connect unix {}: {last:?}", path.display());
}

pub(super) fn refuse_connect_cfg() -> ChannelConfig {
    ChannelConfig::new().connect_timeout(Duration::from_millis(300))
}

pub(super) async fn assert_cap_refuses_then_echo(
    first: Channel,
    second: Result<Channel, Status>,
    reconnect: impl std::future::Future<Output = Channel>,
) {
    let err = second.expect_err("second connection should be refused");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(first);
    echo_every_shape(&GreeterClient::new(reconnect.await), None).await;
}

pub(super) fn duplex_pair() -> (tokio::io::DuplexStream, tokio::io::DuplexStream) {
    tokio::io::duplex(1024 * 1024)
}
