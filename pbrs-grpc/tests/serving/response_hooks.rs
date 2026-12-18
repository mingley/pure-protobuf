use super::*;

struct StampExt;

impl pbrs_grpc::Greeter for StampExt {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut resp = Response::new(common::reply(name_of_request(request.get_ref())));
        resp.extensions_mut().insert(7u8);
        resp.metadata_mut().insert("x-local", "1")?;
        Ok(resp)
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("stamp-ext"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("stamp-ext"))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("stamp-ext"))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_extensions_are_not_on_the_wire() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(StampExt).serve_listener(listener)).await;
    let client = GreeterClient::new(channel_with(addr, ChannelConfig::new()).await);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    assert_eq!(reply.metadata().get("x-local"), Some("1"));
    assert!(
        reply.extensions().get::<u8>().is_none(),
        "response extensions must not travel on the wire"
    );
    task.abort();
}

fn stamp_from_ext(parts: &mut ResponseParts) -> Result<(), Status> {
    if let Some(n) = parts.extensions().get::<u8>().copied() {
        parts.metadata_mut().insert("x-from-ext", n.to_string())?;
    }
    Ok(())
}

fn require_response_path(parts: &ResponseParts) -> Result<(), Status> {
    match (parts.path(), parts.service(), parts.method()) {
        (Some(_), Some(_), Some(_)) => Ok(()),
        _ => Err(Status::internal(format!(
            "response path {:?}/{:?}/{:?}",
            parts.path(),
            parts.service(),
            parts.method()
        ))),
    }
}

fn stamp_hook(parts: &mut ResponseParts) -> Result<(), Status> {
    require_response_path(parts)?;
    parts.metadata_mut().insert("x-hook", "1")?;
    parts.trailers_mut().insert("x-hook-end", "1")?;
    Ok(())
}

fn deny_after_ok(_: &mut ResponseParts) -> Result<(), Status> {
    Err(Status::permission_denied("hook"))
}

fn deny_after_ok_from_error_details(_: &mut ResponseParts) -> Result<(), Status> {
    let details = pbrs_grpc::pb::ErrorDetails {
        error_info: Some(pbrs_grpc::pb::ErrorInfo::with_reason(
            "HOOK_DENIED",
            "example.com",
        )),
        ..pbrs_grpc::pb::ErrorDetails::default()
    };
    Err(Status::from_error_details(Code::PermissionDenied, "hook", &details).expect("details"))
}

fn assert_hook_denied(err: &Status) {
    assert_eq!(err.code(), Code::PermissionDenied, "{err}");
    assert_eq!(err.message(), "hook");
    let info = err
        .rpc()
        .expect("google.rpc.Status")
        .details()
        .get(0)
        .expect("one Any")
        .unpack::<pbrs_grpc::pb::ErrorInfo>()
        .expect("ErrorInfo");
    assert_eq!(info.reason().to_str().unwrap_or(""), "HOOK_DENIED");
    assert_eq!(info.domain().to_str().unwrap_or(""), "example.com");
    let unpacked = err
        .error_details()
        .expect("ErrorDetails")
        .error_info
        .expect("ErrorInfo");
    assert_eq!(unpacked.reason().to_str().unwrap_or(""), "HOOK_DENIED");
    assert_eq!(unpacked.domain().to_str().unwrap_or(""), "example.com");
}

fn interceptor_stack_a(parts: &mut ResponseParts) -> Result<(), Status> {
    parts.metadata_mut().insert("x-stack", "a")?;
    Ok(())
}

fn interceptor_stack_b(parts: &mut ResponseParts) -> Result<(), Status> {
    let prev = parts.metadata().get("x-stack").unwrap_or("").to_owned();
    parts.metadata_mut().set("x-stack", format!("{prev}b"))?;
    Ok(())
}

struct CountedEcho {
    ran: Arc<AtomicUsize>,
}

impl pbrs_grpc::Greeter for CountedEcho {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.ran.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(common::reply(name_of_request(
            request.get_ref(),
        ))))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("counted-echo"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("counted-echo"))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("counted-echo"))
    }
}

struct FailHello;

impl pbrs_grpc::Greeter for FailHello {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::internal("nope"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("fail-hello"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("fail-hello"))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("fail-hello"))
    }
}

fn assert_response_path<T>(
    resp: &Response<T>,
    want_path: &str,
    want_service: &str,
    want_method: &str,
) {
    assert_eq!(resp.path(), Some(want_path), "response path");
    assert_eq!(resp.service(), Some(want_service), "response service");
    assert_eq!(resp.method(), Some(want_method), "response method");
}

async fn echo_hook_every_shape(client: &GreeterClient) {
    let resp = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(resp.get_ref()), "ada");
    assert_eq!(resp.metadata().get("x-hook"), Some("1"), "unary header");
    assert_eq!(
        resp.trailers().get("x-hook-end"),
        Some("1"),
        "unary trailer"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/SayHello",
        "helloworld.Greeter",
        "SayHello",
    );

    let resp = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert_eq!(
        resp.metadata().get("x-hook"),
        Some("1"),
        "server-stream header"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/ServerHello",
        "helloworld.Greeter",
        "ServerHello",
    );
    let mut stream = resp.into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(stream.message().await.expect("end").is_none());
    let trailers = stream.trailers().await.expect("trailers");
    assert_eq!(
        trailers.get("x-hook-end"),
        Some("1"),
        "server-stream trailer"
    );

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let resp = call.await.expect("client-stream");
    assert_eq!(name_of(resp.get_ref()), "ada");
    assert_eq!(
        resp.metadata().get("x-hook"),
        Some("1"),
        "client-stream header"
    );
    assert_eq!(
        resp.trailers().get("x-hook-end"),
        Some("1"),
        "client-stream trailer"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/ClientHello",
        "helloworld.Greeter",
        "ClientHello",
    );

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let resp = call.await.expect("bidi");
    assert_eq!(resp.metadata().get("x-hook"), Some("1"), "bidi header");
    assert_response_path(
        &resp,
        "/helloworld.Greeter/StreamHello",
        "helloworld.Greeter",
        "StreamHello",
    );
    let mut inbound = resp.into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(inbound.message().await.expect("end").is_none());
    let trailers = inbound.trailers().await.expect("bidi trailers");
    assert_eq!(trailers.get("x-hook-end"), Some("1"), "bidi trailer");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_interceptor_stamps_metadata_from_extensions() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(StampExt)
            .on_response(stamp_from_ext)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel_with(addr, ChannelConfig::new()).await);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    assert_eq!(reply.metadata().get("x-local"), Some("1"));
    assert_eq!(reply.metadata().get("x-from-ext"), Some("7"));
    assert!(
        reply.extensions().get::<u8>().is_none(),
        "response extensions must still not travel on the wire"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_interceptor_stamps_every_call_shape() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .on_response(stamp_hook)
            .serve_listener(listener)
    })
    .await;
    echo_hook_every_shape(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_interceptor_err_is_trailers_only_after_handler() {
    let ran = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let ran = Arc::clone(&ran);
        async move {
            GreeterServer::new(CountedEcho { ran })
                .on_response(deny_after_ok)
                .serve_listener(listener)
                .await
                .ok();
        }
    });
    let client = GreeterClient::new(channel(addr).await);
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("hook must replace the response");
    assert_eq!(err.code(), Code::PermissionDenied);
    assert_eq!(ran.load(Ordering::SeqCst), 1, "handler must have run");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_interceptor_err_from_error_details_is_trailers_only_after_handler() {
    let ran = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let ran = Arc::clone(&ran);
        async move {
            GreeterServer::new(CountedEcho { ran })
                .on_response(deny_after_ok_from_error_details)
                .serve_listener(listener)
                .await
                .ok();
        }
    });
    let client = GreeterClient::new(channel(addr).await);
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("hook must replace the response");
    assert_hook_denied(&err);
    assert_eq!(ran.load(Ordering::SeqCst), 1, "handler must have run");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handler_err_skips_the_response_interceptor() {
    let ran = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let ran = Arc::clone(&ran);
        async move {
            GreeterServer::new(FailHello)
                .on_response(move |parts: &mut ResponseParts| {
                    ran.fetch_add(1, Ordering::SeqCst);
                    stamp_hook(parts)
                })
                .serve_listener(listener)
                .await
                .ok();
        }
    });
    let client = GreeterClient::new(channel(addr).await);
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("handler Err");
    assert_eq!(err.code(), Code::Internal);
    assert_eq!(
        ran.load(Ordering::SeqCst),
        0,
        "handler Err must skip the response interceptor"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_interceptors_stack_first_registered_first() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .on_response(interceptor_stack_a)
            .on_response(interceptor_stack_b)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(reply.metadata().get("x-stack"), Some("ab"));
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn on_response_survives_add_service() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .on_response(stamp_hook)
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_listener(listener)
    })
    .await;
    let greeter = GreeterClient::new(channel(addr).await);
    let reply = greeter
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    assert_eq!(reply.metadata().get("x-hook"), Some("1"));
    let empty = TestServiceClient::new(channel(addr).await)
        .empty_call(Request::new(Empty::new()))
        .await
        .expect("empty");
    assert_eq!(empty.metadata().get("x-hook"), Some("1"));
    task.abort();
}

fn insert_local_ext(parts: &mut ResponseParts) -> Result<(), Status> {
    require_response_path(parts)?;
    assert_eq!(parts.metadata().get("x-hook"), Some("1"));
    parts.extensions_mut().insert(7u8);
    Ok(())
}

async fn echo_client_hook_every_shape(client: &GreeterClient) {
    let resp = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(resp.get_ref()), "ada");
    assert_eq!(resp.metadata().get("x-hook"), Some("1"), "unary header");
    assert_eq!(
        resp.trailers().get("x-hook-end"),
        Some("1"),
        "unary trailer"
    );
    assert_eq!(
        resp.extensions().get::<u8>().copied(),
        Some(7),
        "unary local ext"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/SayHello",
        "helloworld.Greeter",
        "SayHello",
    );

    let resp = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert_eq!(
        resp.metadata().get("x-hook"),
        Some("1"),
        "server-stream header"
    );
    assert_eq!(
        resp.extensions().get::<u8>().copied(),
        Some(7),
        "server-stream local ext"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/ServerHello",
        "helloworld.Greeter",
        "ServerHello",
    );
    let mut stream = resp.into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(stream.message().await.expect("end").is_none());
    let trailers = stream.trailers().await.expect("trailers");
    assert_eq!(
        trailers.get("x-hook-end"),
        Some("1"),
        "server-stream trailer"
    );

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let resp = call.await.expect("client-stream");
    assert_eq!(name_of(resp.get_ref()), "ada");
    assert_eq!(
        resp.metadata().get("x-hook"),
        Some("1"),
        "client-stream header"
    );
    assert_eq!(
        resp.trailers().get("x-hook-end"),
        Some("1"),
        "client-stream trailer"
    );
    assert_eq!(
        resp.extensions().get::<u8>().copied(),
        Some(7),
        "client-stream local ext"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/ClientHello",
        "helloworld.Greeter",
        "ClientHello",
    );

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let resp = call.await.expect("bidi");
    assert_eq!(resp.metadata().get("x-hook"), Some("1"), "bidi header");
    assert_eq!(
        resp.extensions().get::<u8>().copied(),
        Some(7),
        "bidi local ext"
    );
    assert_response_path(
        &resp,
        "/helloworld.Greeter/StreamHello",
        "helloworld.Greeter",
        "StreamHello",
    );
    let mut inbound = resp.into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(inbound.message().await.expect("end").is_none());
    let trailers = inbound.trailers().await.expect("bidi trailers");
    assert_eq!(trailers.get("x-hook-end"), Some("1"), "bidi trailer");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_on_response_inserts_local_extension_after_receive() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .on_response(stamp_hook)
            .serve_listener(listener)
    })
    .await;
    let client = GreeterClient::new(channel(addr).await).on_response(insert_local_ext);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");
    assert_eq!(reply.metadata().get("x-hook"), Some("1"));
    assert_eq!(
        reply.extensions().get::<u8>().copied(),
        Some(7),
        "client on_response must insert local extensions the peer cannot"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_on_response_every_greeter_shape() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .on_response(stamp_hook)
            .serve_listener(listener)
    })
    .await;
    echo_client_hook_every_shape(
        &GreeterClient::new(channel(addr).await).on_response(insert_local_ext),
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_on_response_err_after_peer_ok() {
    let ran = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let ran = Arc::clone(&ran);
        async move {
            GreeterServer::new(CountedEcho { ran })
                .serve_listener(listener)
                .await
                .ok();
        }
    });
    let client = GreeterClient::new(channel(addr).await).on_response(deny_after_ok);
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("hook must fail the Call after peer OK");
    assert_eq!(err.code(), Code::PermissionDenied);
    assert_eq!(ran.load(Ordering::SeqCst), 1, "handler must have run");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_on_response_err_from_error_details_after_peer_ok() {
    let ran = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let ran = Arc::clone(&ran);
        async move {
            GreeterServer::new(CountedEcho { ran })
                .serve_listener(listener)
                .await
                .ok();
        }
    });
    let client =
        GreeterClient::new(channel(addr).await).on_response(deny_after_ok_from_error_details);
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("hook must fail the Call after peer OK");
    assert_hook_denied(&err);
    assert_eq!(ran.load(Ordering::SeqCst), 1, "handler must have run");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_on_response_skips_non_ok() {
    let ran = Arc::new(AtomicUsize::new(0));
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(FailHello).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).on_response({
        let ran = Arc::clone(&ran);
        move |_: &mut ResponseParts| {
            ran.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("handler Err");
    assert_eq!(err.code(), Code::Internal);
    assert_eq!(
        ran.load(Ordering::SeqCst),
        0,
        "non-OK peer status must skip the client response interceptor"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_on_response_stack_is_first_registered_first() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await)
        .on_response(interceptor_stack_a)
        .on_response(interceptor_stack_b);
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(reply.metadata().get("x-stack"), Some("ab"));
    task.abort();
}

async fn echo_reverser_hook_every_shape(ch: &Channel) {
    let resp = ch
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect("unary");
    assert_eq!(name_of(resp.get_ref()), "desserts");
    assert_eq!(resp.metadata().get("x-hook"), Some("1"), "unary header");
    assert_eq!(
        resp.trailers().get("x-hook-end"),
        Some("1"),
        "unary trailer"
    );
    assert_response_path(&resp, "/demo.Reverser/Reverse", "demo.Reverser", "Reverse");

    let resp = ch
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("stressed")),
        )
        .await
        .expect("server-stream");
    assert_eq!(
        resp.metadata().get("x-hook"),
        Some("1"),
        "server-stream header"
    );
    assert_response_path(&resp, "/demo.Reverser/Server", "demo.Reverser", "Server");
    let mut stream = resp.into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
    assert!(stream.message().await.expect("end").is_none());
    let trailers = stream.trailers().await.expect("trailers");
    assert_eq!(
        trailers.get("x-hook-end"),
        Some("1"),
        "server-stream trailer"
    );

    let (tx, call) =
        ch.client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let resp = call.await.expect("client-stream");
    assert_eq!(name_of(resp.get_ref()), "desserts");
    assert_eq!(
        resp.metadata().get("x-hook"),
        Some("1"),
        "client-stream header"
    );
    assert_eq!(
        resp.trailers().get("x-hook-end"),
        Some("1"),
        "client-stream trailer"
    );
    assert_response_path(&resp, "/demo.Reverser/Client", "demo.Reverser", "Client");

    let (tx, call) = ch.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let resp = call.await.expect("bidi");
    assert_eq!(resp.metadata().get("x-hook"), Some("1"), "bidi header");
    assert_response_path(&resp, "/demo.Reverser/Bidi", "demo.Reverser", "Bidi");
    let mut inbound = resp.into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
    assert!(inbound.message().await.expect("end").is_none());
    let trailers = inbound.trailers().await.expect("bidi trailers");
    assert_eq!(trailers.get("x-hook-end"), Some("1"), "bidi trailer");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_ext_on_response_stamps_every_reverser_shape() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn(async move {
        Server::new(Reverser::new(seen).on_response(stamp_hook))
            .serve_listener(listener)
            .await
            .ok();
    });
    echo_reverser_hook_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_ext_on_response_err_after_handler() {
    let seen = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let task = tokio::spawn({
        let seen = Arc::clone(&seen);
        async move {
            Server::new(Reverser::new(seen).on_response(deny_after_ok))
                .serve_listener(listener)
                .await
                .ok();
        }
    });
    let err = channel(addr)
        .await
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect_err("hook must replace the response");
    assert_eq!(err.code(), Code::PermissionDenied);
    assert_eq!(seen.load(Ordering::SeqCst), 1, "handler must have run");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_ext_on_response_does_not_cover_other_mounts() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn(async move {
        Router::new()
            .add_service(Reverser::new(seen).on_response(stamp_hook))
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_listener(listener)
            .await
            .ok();
    });
    let ch = channel(addr).await;
    let reverse = ch
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect("reverse");
    assert_eq!(name_of(reverse.get_ref()), "desserts");
    assert_eq!(reverse.metadata().get("x-hook"), Some("1"));
    let empty = TestServiceClient::new(ch)
        .empty_call(Request::new(Empty::new()))
        .await
        .expect("empty");
    assert!(
        empty.metadata().get("x-hook").is_none(),
        "per-service on_response must not cover other mounts"
    );
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_ext_on_response_stack_is_first_registered_first() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn(async move {
        Server::new(
            Reverser::new(seen)
                .on_response(interceptor_stack_a)
                .on_response(interceptor_stack_b),
        )
        .serve_listener(listener)
        .await
        .ok();
    });
    let reply = channel(addr)
        .await
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect("unary");
    assert_eq!(reply.metadata().get("x-stack"), Some("ab"));
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_on_response_runs_before_service_ext_on_response() {
    let (addr, listener) = bind().await;
    let seen = Arc::new(AtomicUsize::new(0));
    let task = tokio::spawn(async move {
        Server::new(Reverser::new(seen).on_response(interceptor_stack_b))
            .on_response(interceptor_stack_a)
            .serve_listener(listener)
            .await
            .ok();
    });
    let reply = channel(addr)
        .await
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect("unary");
    assert_eq!(
        reply.metadata().get("x-stack"),
        Some("ab"),
        "Server on_response must run before the per-service hook"
    );
    task.abort();
}

#[tokio::test]
async fn a_lazy_channel_is_not_connected() {
    let channel = Channel::connect_lazy("127.0.0.1:1").expect("lazy");
    assert!(!channel.connected(), "connect_lazy must not hold a socket");
}
