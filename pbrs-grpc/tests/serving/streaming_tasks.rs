use super::*;

async fn assert_streaming_producer_is_not_cancelled_when_the_handler_returns(
    client: GreeterClient,
    go: tokio::sync::watch::Sender<bool>,
    cancelled: &AtomicUsize,
) {
    // Keep the client so this stays about cancellation, not connection lifetime.
    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("headers")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "0");
    assert_eq!(
        cancelled.load(Ordering::Relaxed),
        0,
        "Request::cancelled must wait until the stream drains"
    );
    go.send(true).expect("producer is waiting");
    let mut n = 1;
    while let Some(msg) = stream.message().await.expect("item") {
        assert_eq!(name_of(&msg), format!("{n}"));
        n += 1;
    }
    assert_eq!(n, 3, "producer must outlive handler return");
    wait_flag(cancelled).await;
    drop(client);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_streaming_producer_is_not_cancelled_when_the_handler_returns() {
    let (svc, go, cancelled) = spawn_stream_svc();
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(svc).serve_listener(listener)).await;
    assert_streaming_producer_is_not_cancelled_when_the_handler_returns(
        GreeterClient::new(channel(addr).await),
        go,
        &cancelled,
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_streaming_producer_is_not_cancelled_when_the_handler_returns() {
    let (svc, go, cancelled) = spawn_stream_svc();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(svc).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_streaming_producer_is_not_cancelled_when_the_handler_returns(
        GreeterClient::new(tls_channel(addr).await),
        go,
        &cancelled,
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_streaming_producer_is_not_cancelled_when_the_handler_returns() {
    let (svc, go, cancelled) = spawn_stream_svc();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(svc).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_streaming_producer_is_not_cancelled_when_the_handler_returns(
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
        go,
        &cancelled,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_streaming_producer_is_not_cancelled_when_the_handler_returns() {
    let (svc, go, cancelled) = spawn_stream_svc();
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(svc).serve_unix(sock));
    assert_streaming_producer_is_not_cancelled_when_the_handler_returns(
        GreeterClient::new(unix_channel(&path).await),
        go,
        &cancelled,
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_streaming_producer_is_not_cancelled_when_the_handler_returns() {
    let (svc, go, cancelled) = spawn_stream_svc();
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(svc).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_streaming_producer_is_not_cancelled_when_the_handler_returns(
        GreeterClient::new(channel),
        go,
        &cancelled,
    )
    .await;
    server.abort();
}

async fn assert_dropping_the_channel_does_not_kill_a_live_stream(
    client: GreeterClient,
    go: tokio::sync::watch::Sender<bool>,
) {
    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("headers")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "0");
    drop(client);
    go.send(true).expect("producer is waiting");
    let mut n = 1;
    while let Some(msg) = stream.message().await.expect("item") {
        assert_eq!(name_of(&msg), format!("{n}"));
        n += 1;
    }
    assert_eq!(n, 3, "stream must outlive dropping the client");
}

fn spawn_stream_svc() -> (
    SpawnStream,
    tokio::sync::watch::Sender<bool>,
    Arc<AtomicUsize>,
) {
    let cancelled = Arc::new(AtomicUsize::new(0));
    let (go, go_rx) = tokio::sync::watch::channel(false);
    (
        SpawnStream {
            cancelled: Arc::clone(&cancelled),
            go: go_rx,
        },
        go,
        cancelled,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_the_client_does_not_kill_a_live_stream() {
    let (svc, go, _) = spawn_stream_svc();
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(svc).serve_listener(listener)).await;
    assert_dropping_the_channel_does_not_kill_a_live_stream(
        GreeterClient::new(channel(addr).await),
        go,
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_dropping_the_client_does_not_kill_a_live_stream() {
    let (svc, go, _) = spawn_stream_svc();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(svc).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_dropping_the_channel_does_not_kill_a_live_stream(
        GreeterClient::new(tls_channel(addr).await),
        go,
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_dropping_the_client_does_not_kill_a_live_stream() {
    let (svc, go, _) = spawn_stream_svc();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(svc).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_dropping_the_channel_does_not_kill_a_live_stream(
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
        go,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_dropping_the_client_does_not_kill_a_live_stream() {
    let (svc, go, _) = spawn_stream_svc();
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(svc).serve_unix(sock));
    assert_dropping_the_channel_does_not_kill_a_live_stream(
        GreeterClient::new(unix_channel(&path).await),
        go,
    )
    .await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_dropping_the_client_does_not_kill_a_live_stream() {
    let (svc, go, _) = spawn_stream_svc();
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(svc).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_dropping_the_channel_does_not_kill_a_live_stream(GreeterClient::new(channel), go).await;
    server.abort();
}
