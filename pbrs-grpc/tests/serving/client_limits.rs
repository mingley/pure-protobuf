use super::*;

async fn assert_client_encode_cap_every_shape(client: &GreeterClient) {
    let oversize = req(&"x".repeat(64));
    let err = client
        .say_hello(Request::new(oversize.clone()))
        .await
        .expect_err("unary encode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    match client.server_hello(Request::new(oversize.clone())).await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(_) => panic!("server-stream client encode cap must fail before headers"),
    }
    let (tx, call) = client.client_hello(Request::new(()));
    let err = tx
        .send(oversize.clone())
        .await
        .expect_err("client-stream send");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(call);
    let (tx, call) = client.stream_hello(Request::new(()));
    let err = tx.send(oversize).await.expect_err("bidi send");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(call);
}

async fn assert_client_decode_cap_every_shape(client: &GreeterClient) {
    let oversize = req(&"x".repeat(64));
    let err = client
        .say_hello(Request::new(oversize.clone()))
        .await
        .expect_err("unary decode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    match client.server_hello(Request::new(oversize.clone())).await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream client decode cap must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(oversize.clone()).await.expect("send");
    tx.close();
    let err = call.await.expect_err("client-stream decode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(oversize).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi client decode cap must fail"),
        },
    }
}

async fn assert_client_message_caps(channel: Channel) {
    assert_client_encode_cap_every_shape(
        &GreeterClient::new(channel.clone()).max_encoding_message_size(16),
    )
    .await;
    assert_client_decode_cap_every_shape(
        &GreeterClient::new(channel).max_decoding_message_size(16),
    )
    .await;
}

#[tokio::test]
async fn tls_client_message_caps_are_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_client_message_caps(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_message_caps_are_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_client_message_caps(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_message_caps_are_resource_exhausted() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_client_message_caps(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_message_caps_are_resource_exhausted() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_client_message_caps(channel).await;
    server.abort();
}

fn dial_encode_cap() -> ChannelConfig {
    ChannelConfig::new().max_encoding_message_size(16)
}

fn dial_decode_cap() -> ChannelConfig {
    ChannelConfig::new().max_decoding_message_size(16)
}

async fn assert_dial_message_caps(encode: Channel, decode: Channel) {
    assert_client_encode_cap_every_shape(&GreeterClient::new(encode)).await;
    assert_client_decode_cap_every_shape(&GreeterClient::new(decode)).await;
}

#[tokio::test]
async fn channel_config_message_caps_are_resource_exhausted() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    assert_dial_message_caps(
        channel_cfg(addr, dial_encode_cap()).await,
        channel_cfg(addr, dial_decode_cap()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_channel_config_message_caps_are_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    assert_dial_message_caps(
        tls_channel_cfg(addr, client_tls.clone(), dial_encode_cap()).await,
        tls_channel_cfg(addr, client_tls, dial_decode_cap()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_channel_config_message_caps_are_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_dial_message_caps(
        tls_channel_cfg(addr, client_tls.clone(), dial_encode_cap()).await,
        tls_channel_cfg(addr, client_tls, dial_decode_cap()).await,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_channel_config_message_caps_are_resource_exhausted() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_dial_message_caps(
        unix_channel_with(&path, dial_encode_cap()).await,
        unix_channel_with(&path, dial_decode_cap()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_channel_config_message_caps_are_resource_exhausted() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_connection(s1).await.ok();
    });
    let encode = Channel::from_io_with(c1, "localhost", dial_encode_cap())
        .await
        .expect("from_io encode");
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_connection(s2).await.ok();
    });
    let decode = Channel::from_io_with(c2, "localhost", dial_decode_cap())
        .await
        .expect("from_io decode");
    assert_dial_message_caps(encode, decode).await;
    server1.abort();
    server2.abort();
}

const GREETER_UNARY: &str = "/helloworld.Greeter/SayHello";

const GREETER_SERVER: &str = "/helloworld.Greeter/ServerHello";

const GREETER_CLIENT: &str = "/helloworld.Greeter/ClientHello";

const GREETER_BIDI: &str = "/helloworld.Greeter/StreamHello";

async fn assert_channel_encode_cap_every_shape(channel: &Channel) {
    let oversize = req(&"x".repeat(64));
    let err = channel
        .unary::<HelloRequest, HelloReply>(GREETER_UNARY, Request::new(oversize.clone()))
        .await
        .expect_err("unary encode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    match channel
        .server_streaming::<HelloRequest, HelloReply>(
            GREETER_SERVER,
            Request::new(oversize.clone()),
        )
        .await
    {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(_) => panic!("server-stream Channel encode cap must fail before headers"),
    }
    let (tx, call) =
        channel.client_streaming::<HelloRequest, HelloReply>(GREETER_CLIENT, Request::new(()));
    let err = tx
        .send(oversize.clone())
        .await
        .expect_err("client-stream send");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(call);
    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(GREETER_BIDI, Request::new(()));
    let err = tx.send(oversize).await.expect_err("bidi send");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(call);
}

async fn assert_channel_decode_cap_every_shape(channel: &Channel) {
    let oversize = req(&"x".repeat(64));
    let err = channel
        .unary::<HelloRequest, HelloReply>(GREETER_UNARY, Request::new(oversize.clone()))
        .await
        .expect_err("unary decode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    match channel
        .server_streaming::<HelloRequest, HelloReply>(
            GREETER_SERVER,
            Request::new(oversize.clone()),
        )
        .await
    {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream Channel decode cap must fail"),
        },
    }
    let (tx, call) =
        channel.client_streaming::<HelloRequest, HelloReply>(GREETER_CLIENT, Request::new(()));
    tx.send(oversize.clone()).await.expect("send");
    tx.close();
    let err = call.await.expect_err("client-stream decode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(GREETER_BIDI, Request::new(()));
    tx.send(oversize).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi Channel decode cap must fail"),
        },
    }
}

async fn assert_channel_call_message_caps(channel: Channel) {
    assert_channel_encode_cap_every_shape(&channel.clone().max_encoding_message_size(16)).await;
    assert_channel_decode_cap_every_shape(&channel.max_decoding_message_size(16)).await;
}

#[tokio::test]
async fn channel_call_message_caps_are_resource_exhausted() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    assert_channel_call_message_caps(channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_channel_call_message_caps_are_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_channel_call_message_caps(tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_channel_call_message_caps_are_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_channel_call_message_caps(tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_channel_call_message_caps_are_resource_exhausted() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_channel_call_message_caps(unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_channel_call_message_caps_are_resource_exhausted() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_channel_call_message_caps(channel).await;
    server.abort();
}

async fn assert_test_client_message_caps(client: TestServiceClient) {
    assert_test_client_encode_cap(&client.clone().max_encoding_message_size(16)).await;
    assert_test_client_decode_cap(&client.max_decoding_message_size(16)).await;
}

#[tokio::test]
async fn test_service_client_message_caps_are_resource_exhausted() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_test_client_message_caps(TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_client_message_caps_are_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_test_client_message_caps(TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_client_message_caps_are_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_test_client_message_caps(TestServiceClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_service_unix_client_message_caps_are_resource_exhausted() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_test_client_message_caps(TestServiceClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_client_message_caps_are_resource_exhausted() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_test_client_message_caps(TestServiceClient::new(channel)).await;
    server.abort();
}

async fn assert_combined_message_limits_caps(channel: Channel) {
    assert_client_encode_cap_every_shape(
        &GreeterClient::new(channel.clone()).message_limits(encode_message_limits()),
    )
    .await;
    assert_client_decode_cap_every_shape(
        &GreeterClient::new(channel).message_limits(decode_message_limits()),
    )
    .await;
}

#[tokio::test]
async fn message_limits_setter_is_resource_exhausted() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    assert_combined_message_limits_caps(channel(addr).await).await;
    assert_dial_message_caps(
        channel_cfg(addr, dial_encode_limits()).await,
        channel_cfg(addr, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_message_limits_setter_is_resource_exhausted() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    assert_combined_message_limits_caps(tls_channel(addr).await).await;
    assert_dial_message_caps(
        tls_channel_cfg(addr, client_tls.clone(), dial_encode_limits()).await,
        tls_channel_cfg(addr, client_tls, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_message_limits_setter_is_resource_exhausted() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_combined_message_limits_caps(tls_channel_with(addr, client_tls.clone()).await).await;
    assert_dial_message_caps(
        tls_channel_cfg(addr, client_tls.clone(), dial_encode_limits()).await,
        tls_channel_cfg(addr, client_tls, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_message_limits_setter_is_resource_exhausted() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_combined_message_limits_caps(unix_channel(&path).await).await;
    assert_dial_message_caps(
        unix_channel_with(&path, dial_encode_limits()).await,
        unix_channel_with(&path, dial_decode_limits()).await,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_message_limits_setter_is_resource_exhausted() {
    let (c1, s1) = duplex_pair();
    let server1 = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_connection(s1).await.ok();
    });
    let live = Channel::from_io(c1, "localhost")
        .await
        .expect("from_io live");
    let (c2, s2) = duplex_pair();
    let server2 = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_connection(s2).await.ok();
    });
    let encode = Channel::from_io_with(c2, "localhost", dial_encode_limits())
        .await
        .expect("from_io encode");
    let (c3, s3) = duplex_pair();
    let server3 = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_connection(s3).await.ok();
    });
    let decode = Channel::from_io_with(c3, "localhost", dial_decode_limits())
        .await
        .expect("from_io decode");
    assert_combined_message_limits_caps(live).await;
    assert_dial_message_caps(encode, decode).await;
    server1.abort();
    server2.abort();
    server3.abort();
}
