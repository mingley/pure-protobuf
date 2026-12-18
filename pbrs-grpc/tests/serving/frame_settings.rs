use super::*;

fn frame_size_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).max_frame_size(16 * 1024)
}

#[tokio::test]
async fn frame_size_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| frame_size_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_frame_size_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        frame_size_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_frame_size_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        frame_size_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_frame_size_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| frame_size_server().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_frame_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| frame_size_server().serve_connection(server_io));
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

fn frame_size_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().max_frame_size(16 * 1024))
}

fn frame_size_router() -> Router {
    Router::new()
        .max_frame_size(16 * 1024)
        .add_service(GreeterServer::new(Echo))
}

#[tokio::test]
async fn frame_size_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| frame_size_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| frame_size_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_frame_size_config_and_router_still_serve_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        frame_size_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        frame_size_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_frame_size_config_and_router_still_serve_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        frame_size_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
        frame_size_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_frame_size_config_and_router_still_serve_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| frame_size_config().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| frame_size_router().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_frame_size_config_and_router_still_serve_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| frame_size_config().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io config"),
        ),
        None,
    )
    .await;
    server.abort();
    let (client_io, server) =
        start_duplex(move |server_io| frame_size_router().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io(client_io, "localhost")
                .await
                .expect("from_io router"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn client_frame_settings() -> ChannelConfig {
    ChannelConfig::new().max_frame_size(16 * 1024)
}

#[tokio::test]
async fn client_frame_settings_still_serve_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_frame_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_client_frame_settings_still_serve_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_frame_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_frame_settings_still_serve_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_frame_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_frame_settings_still_serve_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| echo_uncapped().serve_unix(sock));
    echo_every_shape(
        &GreeterClient::new(unix_channel_with(&path, client_frame_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_frame_settings_still_serve_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_frame_settings())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn test_frame_size() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService).max_frame_size(16 * 1024)
}

#[tokio::test]
async fn test_service_frame_size_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| test_frame_size().serve_listener(listener)).await;
    echo_test_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_tls_frame_size_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_frame_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_mtls_frame_size_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_frame_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn test_service_unix_frame_size_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| test_frame_size().serve_unix(sock));
    echo_test_every_shape(&TestServiceClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn test_service_from_io_frame_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| test_frame_size().serve_connection(server_io));
    echo_test_every_shape(&TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

fn reverser_frame_size() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).max_frame_size(16 * 1024)
}

fn reverser_mtls_frame_size() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .max_frame_size(16 * 1024)
}

#[tokio::test]
async fn reverser_frame_size_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reverser_frame_size().serve_listener(listener)).await;
    echo_reverser_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_reverser_frame_size_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_frame_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_reverser_every_shape(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_reverser_frame_size_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_frame_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_reverser_every_shape(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_reverser_frame_size_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| reverser_frame_size().serve_unix(sock));
    echo_reverser_every_shape(&unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_reverser_frame_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| reverser_frame_size().serve_connection(server_io));
    echo_reverser_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn header_table_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).header_table_size(0)
}

fn header_table_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().header_table_size(0))
}

fn header_table_router() -> Router {
    Router::new()
        .header_table_size(0)
        .add_service(GreeterServer::new(Echo))
}

fn client_header_table() -> ChannelConfig {
    ChannelConfig::new().header_table_size(0)
}

#[tokio::test]
async fn header_table_size_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| header_table_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_header_table_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| header_table_server().serve_connection(server_io));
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
async fn header_table_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| header_table_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| header_table_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn client_header_table_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_header_table()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_header_table_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_header_table())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}

fn data_frame_budget_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).data_frame_budget(8 * 1024)
}

fn data_frame_budget_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().data_frame_budget(8 * 1024))
}

fn data_frame_budget_router() -> Router {
    Router::new()
        .data_frame_budget(8 * 1024)
        .add_service(GreeterServer::new(Echo))
}

fn client_data_frame_budget() -> ChannelConfig {
    ChannelConfig::new().data_frame_budget(8 * 1024)
}

#[tokio::test]
async fn data_frame_budget_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| data_frame_budget_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_data_frame_budget_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| data_frame_budget_server().serve_connection(server_io));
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
async fn data_frame_budget_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| data_frame_budget_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| data_frame_budget_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn client_data_frame_budget_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_data_frame_budget()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_data_frame_budget_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_data_frame_budget())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}
