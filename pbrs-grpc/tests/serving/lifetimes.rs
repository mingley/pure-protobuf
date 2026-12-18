use super::*;

async fn assert_age_goaway_redials(client: GreeterClient) {
    echo_every_shape(&client, None).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(&client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
}

async fn assert_idle_goaway_redials(client: GreeterClient) {
    echo_every_shape(&client, None).await;
    // Keepalive PINGs must not reset idle. Wait well past the idle cap.
    tokio::time::sleep(Duration::from_millis(250)).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(&client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_connection_age_goaway_then_the_channel_redials() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_listener(listener)
    })
    .await;
    assert_age_goaway_redials(GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_max_connection_age_goaway_then_the_channel_redials() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_age_goaway_redials(GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_max_connection_age_goaway_then_the_channel_redials() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_age_goaway_redials(GreeterClient::new(tls_channel_with(addr, client_tls).await)).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_max_connection_age_goaway_then_the_channel_redials() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_unix(sock)
    });
    assert_age_goaway_redials(GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_connection_idle_goaway_then_the_channel_redials() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_connection_age_grace(Duration::from_secs(2))
            .max_connection_idle(Duration::from_millis(80))
            .keep_alive_interval(Duration::from_millis(20))
            .serve_listener(listener)
    })
    .await;
    assert_idle_goaway_redials(GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_max_connection_idle_goaway_then_the_channel_redials() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_connection_age_grace(Duration::from_secs(2))
            .max_connection_idle(Duration::from_millis(80))
            .keep_alive_interval(Duration::from_millis(20))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_idle_goaway_redials(GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_max_connection_idle_goaway_then_the_channel_redials() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .max_connection_age_grace(Duration::from_secs(2))
            .max_connection_idle(Duration::from_millis(80))
            .keep_alive_interval(Duration::from_millis(20))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_idle_goaway_redials(GreeterClient::new(tls_channel_with(addr, client_tls).await)).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_max_connection_idle_goaway_then_the_channel_redials() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Echo)
            .max_connection_age_grace(Duration::from_secs(2))
            .max_connection_idle(Duration::from_millis(80))
            .keep_alive_interval(Duration::from_millis(20))
            .serve_unix(sock)
    });
    assert_idle_goaway_redials(GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

async fn assert_age_lets_in_flight_finish(client: GreeterClient) {
    finish_slow_in_flight(start_slow_in_flight(&client).await).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_connection_age_lets_in_flight_rpcs_finish() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_listener(listener)
    })
    .await;
    assert_age_lets_in_flight_finish(GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_max_connection_age_lets_in_flight_rpcs_finish() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_age_lets_in_flight_finish(GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_max_connection_age_lets_in_flight_rpcs_finish() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_age_lets_in_flight_finish(GreeterClient::new(tls_channel_with(addr, client_tls).await))
        .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_max_connection_age_lets_in_flight_rpcs_finish() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Slow)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_unix(sock)
    });
    assert_age_lets_in_flight_finish(GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_max_connection_age_lets_in_flight_rpcs_finish() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Slow)
            .max_connection_age(Duration::from_millis(80))
            .max_connection_age_grace(Duration::from_secs(2))
            .serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_age_lets_in_flight_finish(GreeterClient::new(channel)).await;
    server.abort();
}

async fn assert_idle_lets_in_flight_finish(client: GreeterClient) {
    finish_slow_in_flight(start_slow_in_flight(&client).await).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_connection_idle_lets_in_flight_rpcs_finish() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_connection_idle(Duration::from_millis(50))
            .max_connection_age_grace(Duration::from_millis(1))
            .serve_listener(listener)
    })
    .await;
    assert_idle_lets_in_flight_finish(GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_max_connection_idle_lets_in_flight_rpcs_finish() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_connection_idle(Duration::from_millis(50))
            .max_connection_age_grace(Duration::from_millis(1))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_idle_lets_in_flight_finish(GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_max_connection_idle_lets_in_flight_rpcs_finish() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_connection_idle(Duration::from_millis(50))
            .max_connection_age_grace(Duration::from_millis(1))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_idle_lets_in_flight_finish(GreeterClient::new(tls_channel_with(addr, client_tls).await))
        .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_max_connection_idle_lets_in_flight_rpcs_finish() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Slow)
            .max_connection_idle(Duration::from_millis(50))
            .max_connection_age_grace(Duration::from_millis(1))
            .serve_unix(sock)
    });
    assert_idle_lets_in_flight_finish(GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_max_connection_idle_lets_in_flight_rpcs_finish() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Slow)
            .max_connection_idle(Duration::from_millis(50))
            .max_connection_age_grace(Duration::from_millis(1))
            .serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_idle_lets_in_flight_finish(GreeterClient::new(channel)).await;
    server.abort();
}

struct CountingIncoming {
    listener: TcpListener,
    n: Arc<AtomicUsize>,
}

impl Incoming for CountingIncoming {
    type Io = tokio::net::TcpStream;

    async fn accept(&mut self) -> pbrs_grpc::IncomingAccept<Self::Io> {
        match self.listener.accept().await {
            Ok((io, addr)) => {
                self.n.fetch_add(1, Ordering::Relaxed);
                Some(Ok((io, Some(addr))))
            }
            Err(e) => Some(Err(Status::unavailable(e.to_string()))),
        }
    }
}

fn stamp_idle_peer(
    peers: Arc<Mutex<HashSet<SocketAddr>>>,
) -> impl Fn(&mut Rpc) -> Result<(), Status> {
    move |rpc: &mut Rpc| {
        let Some(addr) = rpc.remote_addr() else {
            return Err(Status::internal("idle probe missing remote_addr"));
        };
        peers.lock().expect("peers").insert(addr);
        Ok(())
    }
}

async fn assert_client_idle_closes(client: &GreeterClient, accepts: &AtomicUsize) {
    assert_eq!(accepts.load(Ordering::Relaxed), 1, "dial is one accept");
    echo_every_shape(client, None).await;
    assert_eq!(accepts.load(Ordering::Relaxed), 1, "rpcs reuse the dial");
    tokio::time::sleep(Duration::from_millis(250)).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
    assert_eq!(
        accepts.load(Ordering::Relaxed),
        2,
        "idle must tear down the socket so the next RPC dials again"
    );
}

async fn assert_client_idle_closes_peers(
    client: &GreeterClient,
    peers: &Mutex<HashSet<SocketAddr>>,
) {
    echo_every_shape(client, None).await;
    assert_eq!(peers.lock().expect("peers").len(), 1, "dial is one peer");
    tokio::time::sleep(Duration::from_millis(250)).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
    assert_eq!(
        peers.lock().expect("peers").len(),
        2,
        "idle must tear down the socket so the next RPC dials again"
    );
}

async fn assert_client_idle_in_flight(client: GreeterClient) {
    finish_slow_in_flight(start_slow_in_flight(&client).await).await;
}

#[cfg(unix)]
struct CountingUnixIncoming {
    listener: tokio::net::UnixListener,
    n: Arc<AtomicUsize>,
}

#[cfg(unix)]
impl Incoming for CountingUnixIncoming {
    type Io = tokio::net::UnixStream;

    async fn accept(&mut self) -> pbrs_grpc::IncomingAccept<Self::Io> {
        match self.listener.accept().await {
            Ok((io, _)) => {
                self.n.fetch_add(1, Ordering::Relaxed);
                Some(Ok((io, None)))
            }
            Err(e) => Some(Err(Status::unavailable(e.to_string()))),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_max_connection_idle_closes_the_socket() {
    let accepts = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let n = Arc::clone(&accepts);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_with_incoming(CountingIncoming { listener, n })
            .await
            .ok();
    });
    let client = GreeterClient::new(channel_with(addr, client_idle_cfg()).await);
    assert_client_idle_closes(&client, &accepts).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_client_max_connection_idle_closes_the_socket() {
    let peers = Arc::new(Mutex::new(HashSet::new()));
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::clone(&peers);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(stamp_idle_peer(seen))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_ca();
    let client = GreeterClient::new(tls_channel_cfg(addr, client_tls, client_idle_cfg()).await);
    assert_client_idle_closes_peers(&client, &peers).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_client_max_connection_idle_closes_the_socket() {
    let peers = Arc::new(Mutex::new(HashSet::new()));
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::clone(&peers);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(stamp_idle_peer(seen))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_cfg(addr, client_tls, client_idle_cfg()).await);
    assert_client_idle_closes_peers(&client, &peers).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_client_max_connection_idle_closes_the_socket() {
    let accepts = Arc::new(AtomicUsize::new(0));
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let n = Arc::clone(&accepts);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_with_incoming(CountingUnixIncoming { listener, n })
            .await
            .ok();
    });
    let client = GreeterClient::new(unix_channel_with(&path, client_idle_cfg()).await);
    assert_client_idle_closes(&client, &accepts).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_max_connection_idle_lets_in_flight_rpcs_finish() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_in_flight(GreeterClient::new(channel_with(addr, cfg).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_client_max_connection_idle_lets_in_flight_rpcs_finish() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_in_flight(GreeterClient::new(
        tls_channel_cfg(addr, client_tls, cfg).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_client_max_connection_idle_lets_in_flight_rpcs_finish() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_in_flight(GreeterClient::new(
        tls_channel_cfg(addr, client_tls, cfg).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_client_max_connection_idle_lets_in_flight_rpcs_finish() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Slow).serve_unix(sock));
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_in_flight(GreeterClient::new(unix_channel_with(&path, cfg).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_max_connection_idle_lets_in_flight_rpcs_finish() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Slow).serve_connection(server_io));
    let channel = Channel::from_io_with(
        client_io,
        "localhost",
        ChannelConfig::new().max_connection_idle(Duration::from_millis(50)),
    )
    .await
    .expect("from_io");
    assert_client_idle_in_flight(GreeterClient::new(channel)).await;
    server.abort();
}

struct DelayedStream;

impl pbrs_grpc::Greeter for DelayedStream {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("delayed-stream"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("delayed-stream"))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let name = request
            .get_ref()
            .name()
            .to_str()
            .unwrap_or_default()
            .to_owned();
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let mut reply = HelloReply::new();
            reply.set_message(name);
            tx.send(reply).await.ok();
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("delayed-stream"))
    }
}

async fn assert_client_idle_holds_server_stream(client: GreeterClient) {
    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("headers")
        .into_inner();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let reply = tokio::time::timeout(Duration::from_secs(5), stream.message())
        .await
        .expect("stream hung")
        .expect("stream status")
        .expect("one message");
    assert_eq!(name_of(&reply), "ada");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_idle_holds_a_server_stream() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(DelayedStream).serve_listener(listener)).await;
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_holds_server_stream(GreeterClient::new(channel_with(addr, cfg).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_client_idle_holds_a_server_stream() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(DelayedStream).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_ca();
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_holds_server_stream(GreeterClient::new(
        tls_channel_cfg(addr, client_tls, cfg).await,
    ))
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_client_idle_holds_a_server_stream() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(DelayedStream).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_holds_server_stream(GreeterClient::new(
        tls_channel_cfg(addr, client_tls, cfg).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_client_idle_holds_a_server_stream() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(DelayedStream).serve_unix(sock));
    let cfg = ChannelConfig::new().max_connection_idle(Duration::from_millis(50));
    assert_client_idle_holds_server_stream(GreeterClient::new(unix_channel_with(&path, cfg).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_idle_holds_a_server_stream() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(DelayedStream).serve_connection(server_io)
    });
    let channel = Channel::from_io_with(
        client_io,
        "localhost",
        ChannelConfig::new().max_connection_idle(Duration::from_millis(50)),
    )
    .await
    .expect("from_io");
    assert_client_idle_holds_server_stream(GreeterClient::new(channel)).await;
    server.abort();
}

async fn assert_client_age_closes(client: &GreeterClient, accepts: &AtomicUsize) {
    assert_eq!(accepts.load(Ordering::Relaxed), 1, "dial is one accept");
    tokio::time::sleep(Duration::from_millis(800)).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
    assert_eq!(
        accepts.load(Ordering::Relaxed),
        2,
        "age must tear down the socket so the next RPC dials again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_max_connection_age_closes_the_socket() {
    let accepts = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let n = Arc::clone(&accepts);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_with_incoming(CountingIncoming { listener, n })
            .await
            .ok();
    });
    let client = GreeterClient::new(channel_with(addr, client_age_cfg()).await);
    assert_client_age_closes(&client, &accepts).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tls_client_max_connection_age_closes_the_socket() {
    let peers = Arc::new(Mutex::new(HashSet::new()));
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let seen = Arc::clone(&peers);
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(stamp_idle_peer(seen))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_ca();
    let client = GreeterClient::new(tls_channel_cfg(addr, client_tls, client_age_cfg()).await);
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("stamp");
    assert_eq!(peers.lock().expect("peers").len(), 1, "dial is one peer");
    tokio::time::sleep(Duration::from_millis(800)).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        echo_every_shape(&client, Some(Duration::from_secs(5))),
    )
    .await
    .expect("redial hung");
    assert_eq!(
        peers.lock().expect("peers").len(),
        2,
        "age must tear down the socket so the next RPC dials again"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_from_io_client_max_connection_age_cannot_redial() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io_with(client_io, "localhost", client_age_cfg())
            .await
            .expect("from_io"),
    );
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("before age");
    tokio::time::sleep(Duration::from_millis(800)).await;
    let err = tokio::time::timeout(
        Duration::from_secs(5),
        client.say_hello(Request::new(req("ada"))),
    )
    .await
    .expect("from_io age hung")
    .expect_err("from_io cannot redial after age");
    assert_eq!(err.code(), Code::Unavailable);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_max_connection_age_lets_in_flight_rpcs_finish() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    let cfg = ChannelConfig::new()
        .max_connection_age(Duration::from_millis(80))
        .max_connection_age_grace(Duration::from_secs(2));
    assert_client_idle_in_flight(GreeterClient::new(channel_with(addr, cfg).await)).await;
    task.abort();
}

#[tokio::test(start_paused = true)]
async fn client_max_connection_age_resets_a_delayed_stream() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(DelayedStream).serve_listener(listener)).await;
    let cfg = ChannelConfig::new()
        .max_connection_age(Duration::from_millis(80))
        .max_connection_age_grace(Duration::from_millis(1));
    // Age begins at handshake: freeze time through connection and headers.
    let channel = drive_frozen_fixture(channel_with(addr, cfg), "age connect").await;
    let client = GreeterClient::new(channel.clone());
    let mut stream = drive_frozen_fixture(
        client.server_hello(Request::new(req("ada"))),
        "headers before connection age",
    )
    .await
    .expect("headers")
    .into_inner();
    tokio::time::advance(Duration::from_millis(60)).await;
    {
        let mut next = std::pin::pin!(stream.message());
        assert_fixture_pending(next.as_mut()).await;
    }
    // Cross the 80ms +/-10% age, then witness retirement. The grace
    // starts when the age task processes that event, rather than retroactively
    // when its timer became ready.
    tokio::time::advance(Duration::from_millis(40)).await;
    drive_frozen_fixture(
        std::future::poll_fn(|_| {
            if channel.connected() {
                std::task::Poll::Pending
            } else {
                std::task::Poll::Ready(())
            }
        }),
        "connection retirement at age",
    )
    .await;
    // The current-thread age task has registered its unchanged 1ms grace.
    // Advance that grace, staying below the producer's unchanged 200ms delay.
    tokio::time::advance(Duration::from_millis(1)).await;
    let err = drive_frozen_fixture(stream.message(), "connection-age reset")
        .await
        .expect_err("age must reset a delayed stream that idle would hold");
    assert_ne!(err.code(), Code::Ok);
    task.abort();
}
