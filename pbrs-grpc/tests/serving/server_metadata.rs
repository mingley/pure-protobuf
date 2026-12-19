use super::*;

struct ActorEcho;

fn actor_is_kernel<T>(request: Request<T>) -> Result<T, Status> {
    let actors: Vec<_> = request.metadata().get_all("x-actor").collect();
    if actors != ["kernel"] {
        return Err(Status::internal(format!("x-actor {actors:?}")));
    }
    if request.metadata().get_bin("x-actor-bin").as_deref() != Some(&[9u8][..]) {
        return Err(Status::internal(format!(
            "x-actor-bin {:?}",
            request.metadata().get_bin("x-actor-bin")
        )));
    }
    let (msg, parts) = request.into_message_and_parts();
    let actors: Vec<_> = parts.metadata().get_all("x-actor").collect();
    if actors != ["kernel"] {
        return Err(Status::internal(format!("parts x-actor {actors:?}")));
    }
    if parts.metadata().get_bin("x-actor-bin").as_deref() != Some(&[9u8][..]) {
        return Err(Status::internal(format!(
            "parts x-actor-bin {:?}",
            parts.metadata().get_bin("x-actor-bin")
        )));
    }
    Ok(msg)
}

fn kernel_stream() -> Response<pbrs_grpc::Streaming<HelloReply>> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        tx.send(common::reply("kernel")).await.ok();
    }));
    Response::new(stream)
}

impl pbrs_grpc::Greeter for ActorEcho {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let _msg = actor_is_kernel(request)?;
        Ok(Response::new(common::reply("kernel")))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _stream = actor_is_kernel(request)?;
        Ok(Response::new(common::reply("kernel")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _msg = actor_is_kernel(request)?;
        Ok(kernel_stream())
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _stream = actor_is_kernel(request)?;
        Ok(kernel_stream())
    }
}

fn interceptor_inject_actor(rpc: &mut Rpc) -> Result<(), Status> {
    rpc.metadata_mut().set("x-actor", "kernel")?;
    rpc.metadata_mut().set_bin("x-actor-bin", [9u8])?;
    Ok(())
}

fn smuggled_actor<T>(mut request: Request<T>) -> Request<T> {
    request
        .metadata_mut()
        .insert("x-actor", "smuggled")
        .expect("metadata");
    request
        .metadata_mut()
        .insert_bin("x-actor-bin", [1u8])
        .expect("bin");
    request
}

async fn assert_injected_actor(client: &GreeterClient) {
    let reply = client
        .say_hello(smuggled_actor(Request::new(req("ignored"))))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "kernel");
    let mut stream = client
        .server_hello(smuggled_actor(Request::new(req("ignored"))))
        .await
        .expect("server-stream")
        .into_inner();
    assert_eq!(
        name_of(&stream.message().await.expect("item").expect("first")),
        "kernel"
    );
    let (tx, call) = client.client_hello(smuggled_actor(Request::new(())));
    tx.send(req("ignored")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "kernel");
    let (tx, call) = client.stream_hello(smuggled_actor(Request::new(())));
    tx.send(req("ignored")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    assert_eq!(
        name_of(&inbound.message().await.expect("item").expect("first")),
        "kernel"
    );
}

struct SeesAuth;

fn auth_stripped<T>(request: Request<T>) -> Result<T, Status> {
    if request.metadata().get("authorization").is_some() {
        return Err(Status::internal("authorization leaked to handler"));
    }
    let (msg, parts) = request.into_message_and_parts();
    if parts.metadata().get("authorization").is_some() {
        return Err(Status::internal("authorization leaked to parts"));
    }
    Ok(msg)
}

impl pbrs_grpc::Greeter for SeesAuth {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = auth_stripped(request)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _stream = auth_stripped(request)?;
        Ok(Response::new(common::reply("ada")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let msg = auth_stripped(request)?;
        let name = common::name_of_request(&msg);
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(common::reply(name)).await.ok();
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _stream = auth_stripped(request)?;
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(common::reply("ada")).await.ok();
        }));
        Ok(Response::new(stream))
    }
}

fn interceptor_strip_authorization(rpc: &mut Rpc) -> Result<(), Status> {
    rpc.metadata_mut().remove("authorization");
    Ok(())
}

fn bearer_secret<T>(mut request: Request<T>) -> Request<T> {
    request
        .metadata_mut()
        .insert("authorization", "Bearer secret")
        .expect("metadata");
    request
}

async fn assert_stripped_authorization(client: &GreeterClient) {
    let reply = client
        .say_hello(bearer_secret(Request::new(req("ada"))))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let mut stream = client
        .server_hello(bearer_secret(Request::new(req("ada"))))
        .await
        .expect("server-stream")
        .into_inner();
    assert_eq!(
        name_of(&stream.message().await.expect("item").expect("first")),
        "ada"
    );
    let (tx, call) = client.client_hello(bearer_secret(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let (tx, call) = client.stream_hello(bearer_secret(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    assert_eq!(
        name_of(&inbound.message().await.expect("item").expect("first")),
        "ada"
    );
}

struct SeesHops;

fn hops_ok<T>(request: Request<T>) -> Result<T, Status> {
    fn check(md: &pbrs_grpc::Metadata, where_: &str) -> Result<(), Status> {
        if md.get("y-drop").is_some() {
            return Err(Status::internal(format!("y-drop leaked to {where_}")));
        }
        if md.get("x-keep") != Some("v") {
            return Err(Status::internal(format!(
                "{where_} x-keep {:?}",
                md.get("x-keep")
            )));
        }
        if md.get_bin("x-trace-bin").as_deref() != Some(&[1u8][..]) {
            return Err(Status::internal(format!("{where_} x-trace-bin missing")));
        }
        Ok(())
    }
    check(request.metadata(), "handler")?;
    let (msg, parts) = request.into_message_and_parts();
    check(parts.metadata(), "parts")?;
    Ok(msg)
}

impl pbrs_grpc::Greeter for SeesHops {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = hops_ok(request)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _stream = hops_ok(request)?;
        Ok(Response::new(common::reply("ada")))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let msg = hops_ok(request)?;
        let name = common::name_of_request(&msg);
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(common::reply(name)).await.ok();
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let _stream = hops_ok(request)?;
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(common::reply("ada")).await.ok();
        }));
        Ok(Response::new(stream))
    }
}

fn interceptor_retain_x_metadata(rpc: &mut Rpc) -> Result<(), Status> {
    rpc.metadata_mut().retain(|k| k.starts_with("x-"));
    Ok(())
}

fn hop_metadata<T>(mut request: Request<T>) -> Request<T> {
    request.metadata_mut().insert("x-keep", "v").expect("keep");
    request
        .metadata_mut()
        .insert("y-drop", "secret")
        .expect("drop");
    request
        .metadata_mut()
        .insert_bin("x-trace-bin", [1u8])
        .expect("bin");
    request
}

async fn assert_retained_x_metadata(client: &GreeterClient) {
    let reply = client
        .say_hello(hop_metadata(Request::new(req("ada"))))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let mut stream = client
        .server_hello(hop_metadata(Request::new(req("ada"))))
        .await
        .expect("server-stream")
        .into_inner();
    assert_eq!(
        name_of(&stream.message().await.expect("item").expect("first")),
        "ada"
    );
    let (tx, call) = client.client_hello(hop_metadata(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");
    let (tx, call) = client.stream_hello(hop_metadata(Request::new(())));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    assert_eq!(
        name_of(&inbound.message().await.expect("item").expect("first")),
        "ada"
    );
}

#[tokio::test]
async fn a_server_interceptor_injects_metadata_the_handler_sees() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(ActorEcho)
            .intercept(interceptor_inject_actor)
            .serve_listener(listener)
    })
    .await;
    assert_injected_actor(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_interceptor_injects_metadata_the_handler_sees() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(ActorEcho)
            .intercept(interceptor_inject_actor)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_injected_actor(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_interceptor_injects_metadata_the_handler_sees() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(ActorEcho)
            .intercept(interceptor_inject_actor)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_injected_actor(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_interceptor_injects_metadata_the_handler_sees() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(ActorEcho)
            .intercept(interceptor_inject_actor)
            .serve_unix(sock)
    });
    assert_injected_actor(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_interceptor_injects_metadata_the_handler_sees() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(ActorEcho)
            .intercept(interceptor_inject_actor)
            .serve_connection(server_io)
    });
    assert_injected_actor(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn a_server_interceptor_strips_metadata_before_the_handler() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesAuth)
            .intercept(interceptor_strip_authorization)
            .serve_listener(listener)
    })
    .await;
    assert_stripped_authorization(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_interceptor_strips_metadata_before_the_handler() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesAuth)
            .intercept(interceptor_strip_authorization)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_stripped_authorization(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_interceptor_strips_metadata_before_the_handler() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesAuth)
            .intercept(interceptor_strip_authorization)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_stripped_authorization(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_interceptor_strips_metadata_before_the_handler() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesAuth)
            .intercept(interceptor_strip_authorization)
            .serve_unix(sock)
    });
    assert_stripped_authorization(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_interceptor_strips_metadata_before_the_handler() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(SeesAuth)
            .intercept(interceptor_strip_authorization)
            .serve_connection(server_io)
    });
    assert_stripped_authorization(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test]
async fn a_server_interceptor_retains_a_subset_of_metadata() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesHops)
            .intercept(interceptor_retain_x_metadata)
            .serve_listener(listener)
    })
    .await;
    assert_retained_x_metadata(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_server_interceptor_retains_a_subset_of_metadata() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesHops)
            .intercept(interceptor_retain_x_metadata)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_retained_x_metadata(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_server_interceptor_retains_a_subset_of_metadata() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesHops)
            .intercept(interceptor_retain_x_metadata)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_retained_x_metadata(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_server_interceptor_retains_a_subset_of_metadata() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(SeesHops)
            .intercept(interceptor_retain_x_metadata)
            .serve_unix(sock)
    });
    assert_retained_x_metadata(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_server_interceptor_retains_a_subset_of_metadata() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(SeesHops)
            .intercept(interceptor_retain_x_metadata)
            .serve_connection(server_io)
    });
    assert_retained_x_metadata(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_interceptor_can_tighten_the_deadline() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .intercept(interceptor_server_set_timeout)
            .serve_listener(listener)
    })
    .await;

    let client = GreeterClient::new(channel(addr).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_secs(5)),
        Duration::from_millis(500),
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tls_server_interceptor_can_tighten_the_deadline() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .intercept(interceptor_server_set_timeout)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_secs(5)),
        Duration::from_millis(500),
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_mtls_server_interceptor_can_tighten_the_deadline() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .intercept(interceptor_server_set_timeout)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_secs(5)),
        Duration::from_millis(500),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_unix_server_interceptor_can_tighten_the_deadline() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .intercept(interceptor_server_set_timeout)
            .serve_unix(sock)
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_secs(5)),
        Duration::from_millis(500),
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_from_io_server_interceptor_can_tighten_the_deadline() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Slow)
            .intercept(interceptor_set_timeout_5s)
            .intercept(interceptor_server_set_timeout)
            .serve_connection(server_io)
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_deadline_quickly_on_every_shape(
        &client,
        Some(Duration::from_secs(5)),
        Duration::from_millis(500),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn concurrent_calls_keep_metadata_with_their_own_stream() {
    struct HeaderEcho;

    impl Greeter for HeaderEcho {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            let label = request.metadata().get("x-label").unwrap_or("plain");
            tokio::task::yield_now().await;
            Ok(Response::new(common::reply(label)))
        }
    }

    let (io, server) = start_duplex(|io| GreeterServer::new(HeaderEcho).serve_connection(io));
    let client = GreeterClient::new(Channel::from_io(io, "localhost").await.expect("from_io"));
    async fn call(client: &GreeterClient, label: Option<&str>) {
        let mut request = Request::new(req(""));
        if let Some(label) = label {
            request
                .metadata_mut()
                .insert("x-label", label)
                .expect("metadata");
        }
        let response = client.say_hello(request).await.expect("unary");
        assert_eq!(name_of(response.get_ref()), label.unwrap_or("plain"));
    }

    // Warm the header table, then interleave repeated and distinct blocks.
    for _ in 0..8 {
        tokio::join!(
            call(&client, None),
            call(&client, Some("one")),
            call(&client, None),
            call(&client, Some("two")),
        );
    }
    server.abort();
}
