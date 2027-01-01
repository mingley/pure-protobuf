use super::*;

#[tokio::test]
async fn config_flows_from_the_generated_server_to_the_router() {
    let (addr, task) =
        start_tcp(move |listener| greeter_plus_test_with_decode_cap().serve_listener(listener))
            .await;
    assert_add_service_decode_cap(
        &GreeterClient::new(channel(addr).await),
        &TestServiceClient::new(channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_config_flows_from_the_generated_server_to_the_router() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_plus_test_with_decode_cap().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_add_service_decode_cap(
        &GreeterClient::new(tls_channel(addr).await),
        &TestServiceClient::new(tls_channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_config_flows_from_the_generated_server_to_the_router() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_plus_test_with_decode_cap().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_add_service_decode_cap(
        &GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        &TestServiceClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_config_flows_from_the_generated_server_to_the_router() {
    let (path, _guard, task) =
        start_unix(move |sock| greeter_plus_test_with_decode_cap().serve_unix(sock));
    assert_add_service_decode_cap(
        &GreeterClient::new(unix_channel(&path).await),
        &TestServiceClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_config_flows_from_the_generated_server_to_the_router() {
    let (client_io, server) = start_duplex(move |server_io| {
        greeter_plus_test_with_decode_cap().serve_connection(server_io)
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_add_service_decode_cap(&GreeterClient::new(ch.clone()), &TestServiceClient::new(ch))
        .await;
    server.abort();
}

#[tokio::test]
async fn encode_config_flows_from_the_generated_server_to_the_router() {
    let (addr, task) =
        start_tcp(move |listener| greeter_plus_test_with_encode_cap().serve_listener(listener))
            .await;
    assert_add_service_encode_cap(
        &GreeterClient::new(channel(addr).await),
        &TestServiceClient::new(channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_encode_config_flows_from_the_generated_server_to_the_router() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_plus_test_with_encode_cap().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_add_service_encode_cap(
        &GreeterClient::new(tls_channel(addr).await),
        &TestServiceClient::new(tls_channel(addr).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_encode_config_flows_from_the_generated_server_to_the_router() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        greeter_plus_test_with_encode_cap().serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    let client_tls = client_mtls();
    assert_add_service_encode_cap(
        &GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        &TestServiceClient::new(tls_channel_with(addr, client_tls).await),
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_encode_config_flows_from_the_generated_server_to_the_router() {
    let (path, _guard, task) =
        start_unix(move |sock| greeter_plus_test_with_encode_cap().serve_unix(sock));
    assert_add_service_encode_cap(
        &GreeterClient::new(unix_channel(&path).await),
        &TestServiceClient::new(unix_channel(&path).await),
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_encode_config_flows_from_the_generated_server_to_the_router() {
    let (client_io, server) = start_duplex(move |server_io| {
        greeter_plus_test_with_encode_cap().serve_connection(server_io)
    });
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_add_service_encode_cap(&GreeterClient::new(ch.clone()), &TestServiceClient::new(ch))
        .await;
    server.abort();
}

#[test]
fn http2_tuning_knobs_are_fluent_on_server_and_router() {
    let server = GreeterServer::new(Echo)
        .initial_stream_window_size(3 * 1024 * 1024)
        .max_frame_size(65_536);
    let dbg = format!("{server:?}");
    assert!(dbg.contains("3145728"), "{dbg}");
    assert!(dbg.contains("65536"), "{dbg}");

    let router = Router::new()
        .add_service(GreeterServer::new(Echo))
        .initial_connection_window_size(7 * 1024 * 1024)
        .max_header_list_size(4096)
        .max_send_buffer_size(123_456)
        .max_pending_accept_reset_streams(3)
        .max_local_error_reset_streams(7)
        .max_concurrent_reset_streams(5)
        .reset_stream_duration(Duration::from_secs(10))
        .header_table_size(2048)
        .data_frame_budget(512);
    let dbg = format!("{router:?}");
    assert!(dbg.contains("7340032"), "{dbg}");
    assert!(dbg.contains("4096"), "{dbg}");
    assert!(dbg.contains("123456"), "{dbg}");
    assert!(
        dbg.contains("max_pending_accept_reset_streams: Some(3)"),
        "{dbg}"
    );
    assert!(dbg.contains("max_local_error_reset_streams: 7"), "{dbg}");
    assert!(dbg.contains("max_concurrent_reset_streams: 5"), "{dbg}");
    assert!(dbg.contains("reset_stream_duration: 10s"), "{dbg}");
    assert!(dbg.contains("header_table_size: 2048"), "{dbg}");
    assert!(dbg.contains("data_frame_budget: Some(512)"), "{dbg}");
}

fn greeter_plus_test_with_decode_cap() -> Router {
    GreeterServer::new(Echo)
        .max_decoding_message_size(16)
        .add_service(TestServiceServer::new(InteropTestService))
}

async fn assert_add_service_decode_cap(greeter: &GreeterClient, test: &TestServiceClient) {
    echo_every_shape(greeter, None).await;
    echo_test_every_shape(test).await;
    assert_greeter_oversize_every_shape(greeter).await;
    assert_test_oversize_every_shape(test).await;
}

fn greeter_plus_test_with_encode_cap() -> Router {
    GreeterServer::new(Echo)
        .max_encoding_message_size(16)
        .add_service(TestServiceServer::new(InteropTestService))
}

async fn assert_add_service_encode_cap(greeter: &GreeterClient, test: &TestServiceClient) {
    echo_every_shape(greeter, None).await;
    echo_test_every_shape(test).await;
    assert_greeter_oversize_every_shape(greeter).await;
    assert_test_oversize_encode_every_shape(test).await;
}

async fn assert_test_oversize_every_shape(client: &TestServiceClient) {
    // EmptyCall is smaller than the 16-byte cap; UnaryCall is the payload-bearing unary.
    let mut unary = SimpleRequest::new();
    unary.set_payload(fat_test_payload());
    let err = client
        .unary_call(Request::new(unary))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");

    let mut out = StreamingOutputCallRequest::new();
    out.set_payload(fat_test_payload());
    match client.streaming_output_call(Request::new(out)).await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream over the server cap must fail"),
        },
    }

    let mut input = StreamingInputCallRequest::new();
    input.set_payload(fat_test_payload());
    let (tx, call) = client.streaming_input_call(Request::new(()));
    tx.send(input).await.expect("send");
    tx.close();
    let err = call.await.expect_err("client-stream over the server cap");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");

    let mut bidi = StreamingOutputCallRequest::new();
    bidi.set_payload(fat_test_payload());
    let (tx, call) = client.full_duplex_call(Request::new(()));
    tx.send(bidi).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi over the server cap must fail"),
        },
    }
}
