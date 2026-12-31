use super::*;

fn interceptor_see_accept_opt_out(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if call.accepts_compressed() {
        return Err(Status::internal("accepts_compressed overlay"));
    }
    Ok(())
}

fn interceptor_peer_must_not_advertise_gzip(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.accepts_gzip() {
        return Err(Status::internal("peer advertised gzip"));
    }
    if !rpc.accepts_compressed() {
        return Err(Status::internal("server overlay should still inflate"));
    }
    Ok(())
}

fn interceptor_require_accept_opt_out(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.accepts_compressed() {
        return Err(Status::internal("server overlay should refuse gzip"));
    }
    Ok(())
}

async fn assert_gzip_unimplemented_every_shape(client: &GreeterClient) {
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("unary gzip");
    assert_eq!(err.code(), Code::Unimplemented, "{err}");
    assert!(
        err.message().contains("this server accepts identity"),
        "{err}"
    );
    assert!(
        !err.message().contains("and gzip"),
        "opt-out must not advertise gzip: {err}"
    );
    assert_err_on_every_shape(client, Code::Unimplemented).await;
}

#[tokio::test]
async fn server_accept_compressed_false_refuses_gzip_every_shape() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .accept_compressed(false)
            .intercept(interceptor_require_accept_opt_out)
            .serve_listener(listener)
    })
    .await;
    let gzip = GreeterClient::new(channel(addr).await.send_compressed());
    assert_gzip_unimplemented_every_shape(&gzip).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_server_accept_compressed_false_refuses_gzip() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .accept_compressed(false)
            .intercept(interceptor_require_accept_opt_out)
            .serve_connection(server_io)
    });
    let gzip = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    );
    assert_gzip_unimplemented_every_shape(&gzip).await;
    server.abort();
}

#[tokio::test]
async fn channel_config_accept_compressed_false_omits_gzip() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(interceptor_peer_must_not_advertise_gzip)
            .send_compressed()
            .serve_listener(listener)
    })
    .await;
    let ch = channel_cfg(addr, ChannelConfig::new().accept_compressed(false)).await;
    assert!(!ch.accepts_compressed());
    let client = GreeterClient::new(ch).intercept(interceptor_see_accept_opt_out);
    assert!(!client.accepts_compressed());
    echo_every_shape(&client, None).await;
    assert_identity_encoding_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn server_config_accept_compressed_false_refuses_gzip() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(GreeterServer::new(Echo))
            .config(ServerConfig::new().accept_compressed(false))
            .intercept(interceptor_require_accept_opt_out)
            .serve_listener(listener)
    })
    .await;
    assert_gzip_unimplemented_every_shape(&GreeterClient::new(
        channel(addr).await.send_compressed(),
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn gzip_compression_level_still_gzips_every_shape() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .send_compressed()
            .gzip_compression_level(9)
            .serve_listener(listener)
    })
    .await;
    assert_server_gzip_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_gzip_compression_level_still_gzips_every_shape() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Echo)
            .send_compressed()
            .gzip_compression_level(9)
            .serve_connection(server_io)
    });
    assert_server_gzip_every_shape(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn server_config_gzip_compression_level_still_gzips_every_shape() {
    let (addr, task) = start_tcp(move |listener| {
        Server::new(GreeterServer::new(Echo))
            .config(
                ServerConfig::new()
                    .send_compressed(true)
                    .gzip_compression_level(9),
            )
            .serve_listener(listener)
    })
    .await;
    assert_server_gzip_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn channel_config_gzip_compression_level_still_gzips_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let ch = channel_cfg(
        addr,
        ChannelConfig::new()
            .send_compressed(true)
            .gzip_compression_level(9),
    )
    .await;
    assert_eq!(ch.gzip_level(), 9);
    gzip_every_shape(&GreeterClient::new(ch)).await;
    task.abort();
}

/// Records the `grpc-encoding` + Compressed-Flag of every request it sees.
type SeenLog = Vec<(Option<String>, bool)>;

struct EncodingRecorder {
    seen: Arc<Mutex<SeenLog>>,
}

impl EncodingRecorder {
    fn record<T>(&self, request: &Request<T>) {
        self.seen
            .lock()
            .expect("seen")
            .push((request.encoding().map(str::to_owned), request.compressed()));
    }
}

impl Greeter for EncodingRecorder {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.record(&request);
        Ok(Response::new(common::reply(name_of_request(
            request.get_ref(),
        ))))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        self.record(&request);
        let mut stream = request.into_inner();
        let mut names = Vec::new();
        while let Some(msg) = stream.message().await? {
            names.push(name_of_request(&msg));
        }
        Ok(Response::new(common::reply(names.join(","))))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        self.record(&request);
        let name = name_of_request(request.get_ref());
        let (tx, stream) = Streaming::channel(4);
        drop(tokio::spawn(async move {
            for part in name.split(',') {
                if tx.send(common::reply(part.to_string())).await.is_err() {
                    break;
                }
            }
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        self.record(&request);
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(4);
        drop(tokio::spawn(async move {
            while let Ok(Some(msg)) = inbound.message().await {
                if tx.send(common::reply(name_of_request(&msg))).await.is_err() {
                    break;
                }
            }
        }));
        Ok(Response::new(stream))
    }
}

#[tokio::test]
async fn deflate_codec_round_trips_both_directions_every_shape() {
    assert_codec_round_trips_both_directions_every_shape(
        ServerConfig::new()
            .send_compressed(true)
            .compression_codec(Codec::Deflate),
        ChannelConfig::new()
            .send_compressed(true)
            .compression_codec(Codec::Deflate),
        "deflate",
    )
    .await;
}

#[cfg(feature = "zstd")]
#[tokio::test]
async fn zstd_algorithm_round_trips_both_directions_every_shape() {
    use pbrs_grpc::CompressionAlgorithm;

    assert_codec_round_trips_both_directions_every_shape(
        ServerConfig::new()
            .send_compressed(true)
            .compression_algorithm(CompressionAlgorithm::Zstd),
        ChannelConfig::new()
            .send_compressed(true)
            .compression_algorithm(CompressionAlgorithm::Zstd),
        "zstd",
    )
    .await;
}

async fn assert_codec_round_trips_both_directions_every_shape(
    server_config: ServerConfig,
    channel_config: ChannelConfig,
    encoding: &'static str,
) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorder = EncodingRecorder { seen: seen.clone() };
    let (addr, task) = start_tcp(move |listener| {
        Server::new(GreeterServer::new(recorder))
            .config(server_config)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel_cfg(addr, channel_config).await);

    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert!(
        reply.compressed(),
        "compressed unary reply must set the flag"
    );
    assert_eq!(reply.encoding(), Some(encoding));
    assert_eq!(name_of(reply.get_ref()), "ada");

    let reply = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert_eq!(reply.encoding(), Some(encoding));
    let mut stream = reply.into_inner();
    let framed = stream.next_framed().await.expect("frame").expect("message");
    assert!(
        framed.compressed,
        "compressed stream frames must set the flag"
    );
    assert_eq!(name_of(&framed.message), "ada");

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert!(reply.compressed());
    assert_eq!(reply.encoding(), Some(encoding));
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("bidi");
    assert_eq!(reply.encoding(), Some(encoding));
    let mut inbound = reply.into_inner();
    let framed = inbound
        .next_framed()
        .await
        .expect("frame")
        .expect("message");
    assert!(framed.compressed);
    assert_eq!(name_of(&framed.message), "ada");

    // The client half: every request arrived with the configured coding. The unary
    // shapes also expose the first frame's Compressed-Flag; streaming
    // requests always report `false` there (each flag rides its `Framed`).
    let seen = seen.lock().expect("seen");
    assert_eq!(seen.len(), 4, "one recording per shape");
    for (observed, _) in seen.iter() {
        assert_eq!(*observed, Some(encoding.to_string()));
    }
    assert!(seen[0].1, "unary request must be flagged");
    assert!(seen[1].1, "server-streaming request must be flagged");
    task.abort();
}

#[tokio::test]
async fn gzip_compression_level_without_send_compressed_stays_identity() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .gzip_compression_level(9)
            .serve_listener(listener)
    })
    .await;
    assert_identity_encoding_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[test]
fn server_and_router_config_is_readable_and_cloneable() {
    let svc = GreeterServer::new(Echo).timeout(Duration::from_secs(3));
    assert_eq!(
        svc.server_config().rpc_timeout(),
        Some(Duration::from_secs(3))
    );
    assert_eq!(svc.rpc_timeout(), Some(Duration::from_secs(3)));
    assert!(!svc.compresses_outbound());
    assert_eq!(svc.gzip_level(), pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL);
    assert_eq!(svc.clone().gzip_compression_level(9).gzip_level(), 9);
    assert_eq!(svc.clone().gzip_compression_level(10).gzip_level(), 9);
    assert_eq!(
        svc.server_config().header_table(),
        pbrs_grpc::DEFAULT_HEADER_TABLE_SIZE
    );
    assert_eq!(
        svc.clone()
            .header_table_size(0)
            .server_config()
            .header_table(),
        0
    );
    assert_eq!(
        svc.server_config().data_budget(),
        pbrs_grpc::ServerConfig::new().data_budget()
    );
    assert_eq!(
        svc.clone()
            .data_frame_budget(512)
            .server_config()
            .data_budget(),
        512
    );
    assert_eq!(
        svc.server_config().concurrent_reset_streams(),
        pbrs_grpc::DEFAULT_MAX_CONCURRENT_RESET_STREAMS
    );
    assert_eq!(
        svc.clone()
            .max_concurrent_reset_streams(1)
            .server_config()
            .concurrent_reset_streams(),
        1
    );
    assert_eq!(
        svc.server_config().reset_stream_ttl(),
        pbrs_grpc::DEFAULT_RESET_STREAM_DURATION
    );
    assert_eq!(
        svc.clone()
            .reset_stream_duration(Duration::from_secs(10))
            .server_config()
            .reset_stream_ttl(),
        Duration::from_secs(10)
    );
    assert!(svc.accepts_compressed());
    assert!(svc.clone().send_compressed().compresses_outbound());
    assert!(!svc.clone().accept_compressed(false).accepts_compressed());
    let server = Server::new(svc.clone()).timeout(Duration::from_secs(9));
    assert_eq!(
        server.server_config().rpc_timeout(),
        Some(Duration::from_secs(9))
    );
    assert_eq!(server.rpc_timeout(), Some(Duration::from_secs(9)));
    assert!(server.accepts_compressed());
    assert_eq!(
        server.gzip_level(),
        pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL
    );
    assert_eq!(server.clone().gzip_compression_level(9).gzip_level(), 9);
    assert_eq!(
        server
            .clone()
            .header_table_size(2048)
            .server_config()
            .header_table(),
        2048
    );
    assert!(!server.clone().accept_compressed(false).accepts_compressed());
    assert_eq!(
        server.clone().server_config().rpc_timeout(),
        Some(Duration::from_secs(9))
    );
    let router = Router::new()
        .add_service(svc)
        .timeout(Duration::from_secs(2));
    assert_eq!(
        router.server_config().rpc_timeout(),
        Some(Duration::from_secs(2))
    );
    assert_eq!(router.rpc_timeout(), Some(Duration::from_secs(2)));
    assert!(!router.compresses_outbound());
    assert_eq!(
        router.gzip_level(),
        pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL
    );
    assert_eq!(router.clone().gzip_compression_level(9).gzip_level(), 9);
    assert_eq!(
        router
            .clone()
            .header_table_size(0)
            .server_config()
            .header_table(),
        0
    );
    assert!(router.accepts_compressed());
    assert!(router.clone().send_compressed().compresses_outbound());
    assert!(!router.clone().accept_compressed(false).accepts_compressed());
    assert_eq!(
        router.clone().server_config().rpc_timeout(),
        Some(Duration::from_secs(2))
    );
}
