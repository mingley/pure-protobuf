use super::*;

#[tokio::test]
async fn a_client_interceptor_can_set_compress() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(GzipProbe).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).intercept(|call: &mut Outgoing<'_>| {
        call.set_compress(true);
        Ok(())
    });
    gzip_every_shape(&client).await;
    task.abort();
}

fn interceptor_set_compress(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.set_compress(true);
    Ok(())
}

#[tokio::test]
async fn a_tls_client_interceptor_can_set_compress() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(GzipProbe).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await).intercept(interceptor_set_compress);
    gzip_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_can_set_compress() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(GzipProbe).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_set_compress);
    gzip_every_shape(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_can_set_compress() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(GzipProbe).serve_unix(sock));
    let client = GreeterClient::new(unix_channel(&path).await).intercept(interceptor_set_compress);
    gzip_every_shape(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_can_set_compress() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(GzipProbe).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_set_compress);
    gzip_every_shape(&client).await;
    server.abort();
}

async fn assert_request_gzip_opt_out(ch: Channel) {
    let client = GreeterClient::new(ch);
    let mut request = Request::new(req("ada"));
    request.set_compress(false);
    let reply = client.say_hello(request).await.expect("opt out");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut stream_req = Request::new(());
    stream_req.set_compress(false);
    let (tx, call) = client.client_hello(stream_req);
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("opt-out stream");
    assert_eq!(name_of(reply.get_ref()), "gzip");

    let mut server_req = Request::new(req("ada"));
    server_req.set_compress(false);
    let mut stream = client
        .server_hello(server_req)
        .await
        .expect("opt-out server-stream")
        .into_inner();
    let reply = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "ada");

    let mut bidi_req = Request::new(());
    bidi_req.set_compress(false);
    let (tx, call) = client.stream_hello(bidi_req);
    assert!(!tx.compress(), "opt-out must stamp StreamSender");
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("opt-out bidi").into_inner();
    let reply = inbound.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "gzip");
}

#[tokio::test]
async fn a_request_can_opt_out_of_channel_send_compressed() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(SeesGzip).serve_listener(listener)).await;
    assert_request_gzip_opt_out(channel(addr).await.send_compressed()).await;
    task.abort();
}

#[tokio::test]
async fn a_tls_request_can_opt_out_of_channel_send_compressed() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_request_gzip_opt_out(tls_channel(addr).await.send_compressed()).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_request_can_opt_out_of_channel_send_compressed() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_request_gzip_opt_out(tls_channel_with(addr, client_tls).await.send_compressed()).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_request_can_opt_out_of_channel_send_compressed() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(SeesGzip).serve_unix(sock));
    assert_request_gzip_opt_out(unix_channel(&path).await.send_compressed()).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_request_can_opt_out_of_channel_send_compressed() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(SeesGzip).serve_connection(server_io));
    assert_request_gzip_opt_out(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_can_opt_out_of_channel_send_compressed() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(SeesGzip).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await.send_compressed())
        .intercept(interceptor_opt_out_compress);
    assert_sees_gzip_opt_out(&client).await;
    task.abort();
}

fn interceptor_opt_out_compress(call: &mut Outgoing<'_>) -> Result<(), Status> {
    call.set_compress(false);
    Ok(())
}

async fn assert_sees_gzip_opt_out(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("opt out");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("opt-out stream");
    assert_eq!(name_of(reply.get_ref()), "gzip");

    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("opt-out server-stream")
        .into_inner();
    let reply = stream.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
    assert!(
        !tx.compress(),
        "interceptor opt-out must stamp StreamSender"
    );
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("opt-out bidi").into_inner();
    let reply = inbound.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "gzip");
}

#[tokio::test]
async fn a_tls_client_interceptor_can_opt_out_of_channel_send_compressed() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await.send_compressed())
        .intercept(interceptor_opt_out_compress);
    assert_sees_gzip_opt_out(&client).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_can_opt_out_of_channel_send_compressed() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await.send_compressed())
        .intercept(interceptor_opt_out_compress);
    assert_sees_gzip_opt_out(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_can_opt_out_of_channel_send_compressed() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(SeesGzip).serve_unix(sock));
    let client = GreeterClient::new(unix_channel(&path).await.send_compressed())
        .intercept(interceptor_opt_out_compress);
    assert_sees_gzip_opt_out(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_can_opt_out_of_channel_send_compressed() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(SeesGzip).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io")
            .send_compressed(),
    )
    .intercept(interceptor_opt_out_compress);
    assert_sees_gzip_opt_out(&client).await;
    server.abort();
}

#[tokio::test]
async fn a_client_interceptor_can_gzip_request_streams() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(SeesGzip).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).intercept(interceptor_set_compress);
    gzip_request_streams(&client).await;
    task.abort();
}

async fn gzip_request_streams(client: &GreeterClient) {
    let (tx, call) = client.client_hello(Request::new(()));
    assert!(tx.compress(), "interceptor must stamp StreamSender");
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("gzip stream");
    assert_eq!(name_of(reply.get_ref()), "gzip");

    let (tx, call) = client.stream_hello(Request::new(()));
    assert!(tx.compress(), "interceptor must stamp bidi StreamSender");
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("gzip bidi").into_inner();
    let reply = inbound.message().await.expect("msg").expect("item");
    assert_eq!(name_of(&reply), "gzip");
}

#[tokio::test]
async fn a_tls_client_interceptor_can_gzip_request_streams() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client = GreeterClient::new(tls_channel(addr).await).intercept(interceptor_set_compress);
    gzip_request_streams(&client).await;
    task.abort();
}

#[tokio::test]
async fn an_mtls_client_interceptor_can_gzip_request_streams() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(SeesGzip).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await)
        .intercept(interceptor_set_compress);
    gzip_request_streams(&client).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn a_unix_client_interceptor_can_gzip_request_streams() {
    let (path, _guard, task) =
        start_unix(move |sock| GreeterServer::new(SeesGzip).serve_unix(sock));
    let client = GreeterClient::new(unix_channel(&path).await).intercept(interceptor_set_compress);
    gzip_request_streams(&client).await;
    task.abort();
}

#[tokio::test]
async fn a_from_io_client_interceptor_can_gzip_request_streams() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(SeesGzip).serve_connection(server_io));
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .intercept(interceptor_set_compress);
    gzip_request_streams(&client).await;
    server.abort();
}
