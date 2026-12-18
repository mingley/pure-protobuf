use super::*;

fn window_size_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo)
        .initial_stream_window_size(64 * 1024)
        .initial_connection_window_size(128 * 1024)
}

#[tokio::test]
async fn window_size_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| window_size_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_window_size_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        window_size_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_window_size_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        window_size_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_window_size_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| window_size_server().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_window_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| window_size_server().serve_connection(server_io));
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

fn window_size_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(
        ServerConfig::new()
            .initial_stream_window_size(64 * 1024)
            .initial_connection_window_size(128 * 1024),
    )
}

fn window_size_router() -> Router {
    Router::new()
        .initial_stream_window_size(64 * 1024)
        .initial_connection_window_size(128 * 1024)
        .add_service(GreeterServer::new(Echo))
}

#[tokio::test]
async fn window_size_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| window_size_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| window_size_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_window_size_config_and_router_still_serve_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        window_size_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        window_size_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_window_size_config_and_router_still_serve_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        window_size_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
        window_size_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_window_size_config_and_router_still_serve_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| window_size_config().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| window_size_router().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_window_size_config_and_router_still_serve_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| window_size_config().serve_connection(server_io));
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
        start_duplex(move |server_io| window_size_router().serve_connection(server_io));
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

fn client_window_settings() -> ChannelConfig {
    ChannelConfig::new()
        .initial_stream_window_size(64 * 1024)
        .initial_connection_window_size(128 * 1024)
}

#[tokio::test]
async fn client_window_settings_still_serve_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_window_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_client_window_settings_still_serve_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_window_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_window_settings_still_serve_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_window_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_window_settings_still_serve_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| echo_uncapped().serve_unix(sock));
    echo_every_shape(
        &GreeterClient::new(unix_channel_with(&path, client_window_settings()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_window_settings_still_serve_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_window_settings())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}
