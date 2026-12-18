use super::*;

async fn assert_official_cases(client: &TestServiceClient, cases: &[&str]) {
    for case in cases {
        pbrs_grpc::run_case(client, case)
            .await
            .unwrap_or_else(|err| panic!("{case}: {err}"));
    }
}

const OFFICIAL_COMPRESSED_CASES: &[&str] = &[
    "client_compressed_unary",
    "server_compressed_unary",
    "client_compressed_streaming",
    "server_compressed_streaming",
];

const OFFICIAL_UNCOMPRESSED_CASES: &[&str] = &[
    "empty_unary",
    "large_unary",
    "client_streaming",
    "server_streaming",
    "ping_pong",
    "empty_stream",
    "cancel_after_begin",
    "cancel_after_first_response",
    "timeout_on_sleeping_server",
    "custom_metadata",
    "status_code_and_message",
    "special_status_message",
    "unimplemented_method",
    "unimplemented_service",
];

#[tokio::test]
async fn official_compressed_interop_cases_pass_against_the_kernel_server() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_official_cases(
        &TestServiceClient::new(channel(addr).await),
        OFFICIAL_COMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_official_compressed_interop_cases_pass_against_the_kernel_server() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_official_cases(
        &TestServiceClient::new(tls_channel(addr).await),
        OFFICIAL_COMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_official_compressed_interop_cases_pass_against_the_kernel_server() {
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
    assert_official_cases(
        &TestServiceClient::new(tls_channel_with(addr, client_tls).await),
        OFFICIAL_COMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_official_compressed_interop_cases_pass_against_the_kernel_server() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_official_cases(
        &TestServiceClient::new(unix_channel(&path).await),
        OFFICIAL_COMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_official_compressed_interop_cases_pass_against_the_kernel_server() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_official_cases(&TestServiceClient::new(channel), OFFICIAL_COMPRESSED_CASES).await;
    server.abort();
}

#[tokio::test]
async fn official_uncompressed_interop_cases_pass_against_the_kernel_server() {
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_listener(listener)
    })
    .await;
    assert_official_cases(
        &TestServiceClient::new(channel(addr).await),
        OFFICIAL_UNCOMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_official_uncompressed_interop_cases_pass_against_the_kernel_server() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        TestServiceServer::new(InteropTestService).serve_tls_with_shutdown(
            listener,
            std::future::pending(),
            tls,
        )
    })
    .await;
    assert_official_cases(
        &TestServiceClient::new(tls_channel(addr).await),
        OFFICIAL_UNCOMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_official_uncompressed_interop_cases_pass_against_the_kernel_server() {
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
    assert_official_cases(
        &TestServiceClient::new(tls_channel_with(addr, client_tls).await),
        OFFICIAL_UNCOMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_official_uncompressed_interop_cases_pass_against_the_kernel_server() {
    let (path, _guard, task) =
        start_unix(move |sock| TestServiceServer::new(InteropTestService).serve_unix(sock));
    assert_official_cases(
        &TestServiceClient::new(unix_channel(&path).await),
        OFFICIAL_UNCOMPRESSED_CASES,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_official_uncompressed_interop_cases_pass_against_the_kernel_server() {
    let (client_io, server) = start_duplex(move |server_io| {
        TestServiceServer::new(InteropTestService).serve_connection(server_io)
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_official_cases(
        &TestServiceClient::new(channel),
        OFFICIAL_UNCOMPRESSED_CASES,
    )
    .await;
    server.abort();
}
