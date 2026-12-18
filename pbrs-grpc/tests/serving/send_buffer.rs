use super::*;

fn test_send_buffer() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService).max_send_buffer_size(16 * 1024)
}

#[tokio::test]
async fn test_service_send_buffer_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| test_send_buffer().serve_listener(listener)).await;
    echo_test_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_test_service_send_buffer_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_send_buffer().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_test_service_send_buffer_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_send_buffer().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_test_service_send_buffer_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| test_send_buffer().serve_unix(sock));
    echo_test_every_shape(&TestServiceClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_test_service_send_buffer_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| test_send_buffer().serve_connection(server_io));
    echo_test_every_shape(&TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

fn reverser_send_buffer() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0)))).max_send_buffer_size(16 * 1024)
}

fn reverser_mtls_send_buffer() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .max_send_buffer_size(16 * 1024)
}

#[tokio::test]
async fn reverser_send_buffer_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reverser_send_buffer().serve_listener(listener)).await;
    echo_reverser_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_reverser_send_buffer_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_send_buffer().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_reverser_every_shape(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_reverser_send_buffer_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_send_buffer().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_reverser_every_shape(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_reverser_send_buffer_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| reverser_send_buffer().serve_unix(sock));
    echo_reverser_every_shape(&unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_reverser_send_buffer_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| reverser_send_buffer().serve_connection(server_io));
    echo_reverser_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn test_window_size() -> TestServiceServer<InteropTestService> {
    TestServiceServer::new(InteropTestService)
        .initial_stream_window_size(64 * 1024)
        .initial_connection_window_size(128 * 1024)
}

#[tokio::test]
async fn test_service_window_size_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| test_window_size().serve_listener(listener)).await;
    echo_test_every_shape(&TestServiceClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_test_service_window_size_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_window_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_test_every_shape(&TestServiceClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn mtls_test_service_window_size_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        test_window_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_test_service_window_size_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| test_window_size().serve_unix(sock));
    echo_test_every_shape(&TestServiceClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test]
async fn from_io_test_service_window_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| test_window_size().serve_connection(server_io));
    echo_test_every_shape(&TestServiceClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

fn reverser_window_size() -> Server<Reverser> {
    Server::new(Reverser::new(Arc::new(AtomicUsize::new(0))))
        .initial_stream_window_size(64 * 1024)
        .initial_connection_window_size(128 * 1024)
}

fn reverser_mtls_window_size() -> Server<Reverser> {
    Server::new(Reverser::mtls(
        Arc::new(AtomicUsize::new(0)),
        client_identity().certificates().next().expect("leaf"),
    ))
    .initial_stream_window_size(64 * 1024)
    .initial_connection_window_size(128 * 1024)
}

#[tokio::test]
async fn reverser_window_size_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| reverser_window_size().serve_listener(listener)).await;
    echo_reverser_every_shape(&channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn tls_reverser_window_size_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_window_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_reverser_every_shape(&tls_channel(addr).await).await;
    task.abort();
}

#[tokio::test]
async fn mtls_reverser_window_size_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        reverser_mtls_window_size().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_reverser_every_shape(&tls_channel_with(addr, client_tls).await).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_reverser_window_size_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| reverser_window_size().serve_unix(sock));
    echo_reverser_every_shape(&unix_channel(&path).await).await;
    task.abort();
}

#[tokio::test]
async fn from_io_reverser_window_size_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| reverser_window_size().serve_connection(server_io));
    echo_reverser_every_shape(
        &Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    )
    .await;
    server.abort();
}

fn send_buffer_server() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).max_send_buffer_size(16 * 1024)
}

#[tokio::test]
async fn send_buffer_still_serves_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| send_buffer_server().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_send_buffer_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        send_buffer_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_send_buffer_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        send_buffer_server().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_send_buffer_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| send_buffer_server().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_send_buffer_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| send_buffer_server().serve_connection(server_io));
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

fn send_buffer_config() -> GreeterServer<Echo> {
    GreeterServer::new(Echo).config(ServerConfig::new().max_send_buffer_size(16 * 1024))
}

fn send_buffer_router() -> Router {
    Router::new()
        .max_send_buffer_size(16 * 1024)
        .add_service(GreeterServer::new(Echo))
}

#[tokio::test]
async fn send_buffer_config_and_router_still_serve_every_shape() {
    let (addr, task) =
        start_tcp(move |listener| send_buffer_config().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
    let (addr, task) =
        start_tcp(move |listener| send_buffer_router().serve_listener(listener)).await;
    echo_every_shape(&GreeterClient::new(channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn tls_send_buffer_config_and_router_still_serve_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        send_buffer_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        send_buffer_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    echo_every_shape(&GreeterClient::new(tls_channel(addr).await), None).await;
    task.abort();
}

#[tokio::test]
async fn mtls_send_buffer_config_and_router_still_serve_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        send_buffer_config().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
        send_buffer_router().serve_tls_with_shutdown(listener, std::future::pending(), tls)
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
async fn unix_send_buffer_config_and_router_still_serve_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| send_buffer_config().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
    let (path, _guard, task) = start_unix(move |sock| send_buffer_router().serve_unix(sock));
    echo_every_shape(&GreeterClient::new(unix_channel(&path).await), None).await;
    task.abort();
}

#[tokio::test]
async fn from_io_send_buffer_config_and_router_still_serve_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| send_buffer_config().serve_connection(server_io));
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
        start_duplex(move |server_io| send_buffer_router().serve_connection(server_io));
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

fn client_send_buffer() -> ChannelConfig {
    ChannelConfig::new().max_send_buffer_size(16 * 1024)
}

#[tokio::test]
async fn client_send_buffer_still_serves_every_shape() {
    let (addr, task) = start_tcp(move |listener| echo_uncapped().serve_listener(listener)).await;
    echo_every_shape(
        &GreeterClient::new(channel_cfg(addr, client_send_buffer()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn tls_client_send_buffer_still_serves_every_shape() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_ca();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_send_buffer()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn mtls_client_send_buffer_still_serves_every_shape() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        echo_uncapped().serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    echo_every_shape(
        &GreeterClient::new(tls_channel_cfg(addr, client_tls, client_send_buffer()).await),
        None,
    )
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_client_send_buffer_still_serves_every_shape() {
    let (path, _guard, task) = start_unix(move |sock| echo_uncapped().serve_unix(sock));
    echo_every_shape(
        &GreeterClient::new(unix_channel_with(&path, client_send_buffer()).await),
        None,
    )
    .await;
    task.abort();
}

#[tokio::test]
async fn from_io_client_send_buffer_still_serves_every_shape() {
    let (client_io, server) =
        start_duplex(move |server_io| echo_uncapped().serve_connection(server_io));
    echo_every_shape(
        &GreeterClient::new(
            Channel::from_io_with(client_io, "localhost", client_send_buffer())
                .await
                .expect("from_io"),
        ),
        None,
    )
    .await;
    server.abort();
}
