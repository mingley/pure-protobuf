use super::*;

fn test_pending_reset() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService).max_pending_accept_reset_streams(1)
}

#[tokio::test]
async fn test_service_pending_reset_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| test_pending_reset().serve_listener(listener)).await;
    echo_test_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_test_service_pending_reset_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_pending_reset().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_test_service_pending_reset_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_pending_reset().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_test_every_shape(&TestServiceClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_test_service_pending_reset_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| test_pending_reset().serve_unix(sock));
    echo_test_every_shape(&TestServiceClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_test_service_pending_reset_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| test_pending_reset().serve_connection(server_io));
    echo_test_every_shape(&TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

fn reverser_pending_reset() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).max_pending_accept_reset_streams(1)
}

fn reverser_mtls_pending_reset() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .max_pending_accept_reset_streams(1)
}

#[tokio::test]
async fn reverser_pending_reset_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reverser_pending_reset().serve_listener(listener)).await;
    echo_reverser_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_reverser_pending_reset_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_pending_reset().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_reverser_every_shape(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_reverser_pending_reset_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_pending_reset().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_reverser_every_shape(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_reverser_pending_reset_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| reverser_pending_reset().serve_unix(sock));
    echo_reverser_every_shape(&unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_reverser_pending_reset_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| reverser_pending_reset().serve_connection(server_io));
    echo_reverser_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn client_pending_reset() -> ChannelConfig {
    ChannelConfig::new().max_pending_accept_reset_streams(1)
}

#[tokio::test]
async fn client_pending_reset_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_pending_reset()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_client_pending_reset_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_pending_reset()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_pending_reset_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_pending_reset()).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_pending_reset_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| echo_uncapped().serve_unix(sock));
    echo_every_shape(
        &GreeterClient::new(unix_channel_with(&path, client_pending_reset()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_pending_reset_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_pending_reset())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn pending_reset_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).max_pending_accept_reset_streams(1)
}

fn pending_reset_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().max_pending_accept_reset_streams(1))
}

fn pending_reset_router() -> Router {
    Router::new()
        .max_pending_accept_reset_streams(1)
        .add_service(GreeterServer::new(Echo))
}

#[tokio::test]
async fn pending_reset_cap_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| pending_reset_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_pending_reset_cap_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        pending_reset_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_pending_reset_cap_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        pending_reset_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_with(addr, client_tls).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_pending_reset_cap_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| pending_reset_server().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_pending_reset_cap_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| pending_reset_server().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn pending_reset_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| pending_reset_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| pending_reset_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_pending_reset_config_and_router_still_serve_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        pending_reset_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        pending_reset_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_pending_reset_config_and_router_still_serve_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        pending_reset_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_with(addr, client_tls).await),
        None,
    )
    .await;
    task.abort();
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        pending_reset_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_with(addr, client_tls).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_pending_reset_config_and_router_still_serve_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| pending_reset_config().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| pending_reset_router().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_pending_reset_config_and_router_still_serve_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| pending_reset_config().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();

    let (client_io, server) =
        start_duplex(move |server_io| pending_reset_router().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn local_error_reset_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).max_local_error_reset_streams(1)
}

fn local_error_reset_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().max_local_error_reset_streams(1))
}

fn local_error_reset_router() -> Router {
    Router::new()
        .max_local_error_reset_streams(1)
        .add_service(GreeterServer::new(Echo))
}

fn client_local_error_reset() -> ChannelConfig {
    ChannelConfig::new().max_local_error_reset_streams(1)
}

#[tokio::test]
async fn local_error_reset_cap_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| local_error_reset_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_local_error_reset_cap_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| local_error_reset_server().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn local_error_reset_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| local_error_reset_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| local_error_reset_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn client_local_error_reset_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_local_error_reset()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_local_error_reset_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_local_error_reset())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn reset_stream_memory_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).max_concurrent_reset_streams(1)
}

fn reset_stream_memory_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().max_concurrent_reset_streams(1))
}

fn reset_stream_memory_router() -> Router {
    Router::new()
        .max_concurrent_reset_streams(1)
        .add_service(GreeterServer::new(Echo))
}

fn client_reset_stream_memory() -> ChannelConfig {
    ChannelConfig::new().max_concurrent_reset_streams(1)
}

#[tokio::test]
async fn reset_stream_memory_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reset_stream_memory_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_reset_stream_memory_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| reset_stream_memory_server().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn reset_stream_memory_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reset_stream_memory_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| reset_stream_memory_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn client_reset_stream_memory_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_reset_stream_memory()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_reset_stream_memory_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_reset_stream_memory())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn reset_stream_duration_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).reset_stream_duration(Duration::from_secs(10))
}

fn reset_stream_duration_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo)
        .config(ServerConfig::new().reset_stream_duration(Duration::from_secs(10)))
}

fn reset_stream_duration_router() -> Router {
    Router::new()
        .reset_stream_duration(Duration::from_secs(10))
        .add_service(GreeterServer::new(Echo))
}

fn client_reset_stream_duration() -> ChannelConfig {
    ChannelConfig::new().reset_stream_duration(Duration::from_secs(10))
}

#[tokio::test]
async fn reset_stream_duration_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reset_stream_duration_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_reset_stream_duration_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| reset_stream_duration_server().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

#[tokio::test]
async fn reset_stream_duration_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reset_stream_duration_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| reset_stream_duration_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn client_reset_stream_duration_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_reset_stream_duration()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_reset_stream_duration_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_reset_stream_duration())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}
