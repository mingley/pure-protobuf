use super::*;

const TRAILER_BIN: &str = "x-grpc-test-echo-trailing-bin";

const HEADER_ASCII: &str = "x-grpc-test-echo-initial";

struct TrailerEcho;

fn stamp_ok_trailers<T>(resp: &mut Response<T>) {
    resp.metadata_mut()
        .insert(HEADER_ASCII, "ok")
        .expect("ascii");
    resp.trailers_mut()
        .insert_bin(TRAILER_BIN, [0x00, 0x01])
        .expect("bin");
}

fn named_reply(name: String) -> HelloReply {
    let mut reply = HelloReply::new();
    reply.set_message(name);
    reply
}

fn trailer_stream(name: String) -> Response<pbrs_grpc::Streaming<HelloReply>> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(4);
    drop(tokio::spawn(async move {
        tx.send(named_reply(name)).await.ok();
    }));
    let mut resp = Response::new(stream);
    stamp_ok_trailers(&mut resp);
    resp
}

impl Greeter for TrailerEcho {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request
            .into_inner()
            .name()
            .to_str()
            .unwrap_or("")
            .to_string();
        let mut resp = Response::new(named_reply(name));
        stamp_ok_trailers(&mut resp);
        Ok(resp)
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut resp = Response::new(named_reply("ada".into()));
        stamp_ok_trailers(&mut resp);
        Ok(resp)
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let name = request
            .into_inner()
            .name()
            .to_str()
            .unwrap_or("")
            .to_string();
        Ok(trailer_stream(name))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Ok(trailer_stream("ada".into()))
    }
}

struct TrailerFail;

impl Greeter for TrailerFail {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("trailers"))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("trailers"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.fail(Status::not_found("gone")).await;
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.fail(Status::not_found("gone")).await;
        }));
        Ok(Response::new(stream))
    }
}

fn assert_ok_headers_and_bin_trailers<T>(resp: &Response<T>, shape: &str) {
    assert_eq!(
        resp.metadata().get(HEADER_ASCII),
        Some("ok"),
        "{shape} initial header"
    );
    assert!(
        resp.metadata().get_bin(TRAILER_BIN).is_none(),
        "{shape} -bin trailer must not appear as headers"
    );
}

async fn assert_ok_path_custom_bin_trailers(client: &GreeterClient) {
    let resp = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_ok_headers_and_bin_trailers(&resp, "unary");
    assert_eq!(
        resp.trailers().get_bin(TRAILER_BIN).as_deref(),
        Some([0x00, 0x01].as_slice()),
        "unary trailers"
    );

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let resp = call.await.expect("client-stream");
    assert_ok_headers_and_bin_trailers(&resp, "client-stream");
    assert_eq!(
        resp.trailers().get_bin(TRAILER_BIN).as_deref(),
        Some([0x00, 0x01].as_slice()),
        "client-stream trailers"
    );

    let resp = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert_ok_headers_and_bin_trailers(&resp, "server-stream");
    let mut stream = resp.into_inner();
    // Do not drain first: trailers() must wait for EOS itself.
    let trailers = stream.trailers().await.expect("wait");
    assert_eq!(
        trailers.get_bin(TRAILER_BIN).as_deref(),
        Some([0x00, 0x01].as_slice()),
        "server-stream trailers without drain"
    );

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let resp = call.await.expect("bidi");
    assert_ok_headers_and_bin_trailers(&resp, "bidi");
    let mut inbound = resp.into_inner();
    let trailers = inbound.trailers().await.expect("bidi wait");
    assert_eq!(
        trailers.get_bin(TRAILER_BIN).as_deref(),
        Some([0x00, 0x01].as_slice()),
        "bidi trailers without drain"
    );

    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream drain")
        .into_inner();
    let msg = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&msg), "ada");
    assert!(stream.message().await.expect("end").is_none());
    let trailers = stream.trailers().await.expect("after drain");
    assert_eq!(
        trailers.get_bin(TRAILER_BIN).as_deref(),
        Some([0x00, 0x01].as_slice()),
        "server-stream trailers after drain"
    );

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi drain").into_inner();
    let msg = inbound.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&msg), "ada");
    assert!(inbound.message().await.expect("end").is_none());
    let trailers = inbound.trailers().await.expect("bidi after drain");
    assert_eq!(
        trailers.get_bin(TRAILER_BIN).as_deref(),
        Some([0x00, 0x01].as_slice()),
        "bidi trailers after drain"
    );
}

async fn assert_streaming_trailers_surface_a_trailing_status(client: &GreeterClient) {
    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("headers")
        .into_inner();
    let err = stream.trailers().await.expect_err("status");
    assert_eq!(err.code(), Code::NotFound, "{err}");

    let (tx, call) = client.stream_hello(Request::new(()));
    drop(tx);
    let mut inbound = call.await.expect("bidi headers").into_inner();
    let err = inbound.trailers().await.expect_err("bidi status");
    assert_eq!(err.code(), Code::NotFound, "{err}");
}

#[tokio::test]
async fn tls_ok_path_custom_bin_trailers_not_headers() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TrailerEcho).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_ok_path_custom_bin_trailers(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_ok_path_custom_bin_trailers_not_headers() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TrailerEcho).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_ok_path_custom_bin_trailers(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_ok_path_custom_bin_trailers_not_headers() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(TrailerEcho).serve_unix(sock));
    assert_ok_path_custom_bin_trailers(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_ok_path_custom_bin_trailers_not_headers() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(TrailerEcho).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_ok_path_custom_bin_trailers(&GreeterClient::new(channel)).await;
    server.abort();
}

#[tokio::test]
async fn tls_streaming_trailers_surface_a_trailing_status() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TrailerFail).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_streaming_trailers_surface_a_trailing_status(&GreeterClient::new(
        tls_channel(addr).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_streaming_trailers_surface_a_trailing_status() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(TrailerFail).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_streaming_trailers_surface_a_trailing_status(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_streaming_trailers_surface_a_trailing_status() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(TrailerFail).serve_unix(sock));
    assert_streaming_trailers_surface_a_trailing_status(&GreeterClient::new(
        unix_channel(&path).await,
    ))
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_streaming_trailers_surface_a_trailing_status() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(TrailerFail).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_streaming_trailers_surface_a_trailing_status(&GreeterClient::new(channel)).await;
    server.abort();
}
