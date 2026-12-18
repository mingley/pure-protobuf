use super::*;

async fn assert_in_flight_finishes(
    client: GreeterClient,
    shutdown_tx: tokio::sync::oneshot::Sender<()>,
    served: tokio::task::JoinHandle<()>,
) {
    let flight = start_slow_in_flight(&client).await;
    shutdown_tx.send(()).expect("signal");
    finish_slow_in_flight(flight).await;
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("drain must finish")
        .expect("join");
}

async fn assert_drain_closes_listener(
    client: GreeterClient,
    shutdown_tx: tokio::sync::oneshot::Sender<()>,
    served: tokio::task::JoinHandle<()>,
    refused: impl std::future::Future<Output = bool>,
) {
    echo_every_shape(&client, None).await;
    drop(client);
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("drain must finish")
        .expect("join");
    assert!(refused.await, "the listener must be closed after drain");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graceful_shutdown_finishes_in_flight_rpcs() {
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Slow)
            .serve_with_shutdown(listener, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    assert_in_flight_finishes(GreeterClient::new(channel(addr).await), shutdown_tx, served).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_graceful_shutdown_finishes_in_flight_rpcs() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Slow)
            .serve_tls_with_shutdown(
                listener,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    assert_in_flight_finishes(
        GreeterClient::new(tls_channel(addr).await),
        shutdown_tx,
        served,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_graceful_shutdown_finishes_in_flight_rpcs() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Slow)
            .serve_tls_with_shutdown(
                listener,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_in_flight_finishes(
        GreeterClient::new(tls_channel_with(addr, client_tls).await),
        shutdown_tx,
        served,
    )
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_graceful_shutdown_finishes_in_flight_rpcs() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Slow)
            .serve_unix_until_shutdown(sock, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    assert_in_flight_finishes(
        GreeterClient::new(unix_channel(&path).await),
        shutdown_tx,
        served,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graceful_shutdown_stops_accepting_new_connections() {
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_with_shutdown(listener, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    assert_drain_closes_listener(
        GreeterClient::new(channel(addr).await),
        shutdown_tx,
        served,
        async {
            match Channel::connect(addr).await {
                Err(_) => true,
                Ok(channel) => GreeterClient::new(channel)
                    .say_hello(Request::new(req("late")))
                    .await
                    .is_err(),
            }
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_graceful_shutdown_stops_accepting_new_connections() {
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(
                listener,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    let client_tls = client_ca();
    assert_drain_closes_listener(
        GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        shutdown_tx,
        served,
        async {
            match Channel::connect_tls(addr, client_tls).await {
                Err(_) => true,
                Ok(channel) => GreeterClient::new(channel)
                    .say_hello(Request::new(req("late")))
                    .await
                    .is_err(),
            }
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_graceful_shutdown_stops_accepting_new_connections() {
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(
                listener,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    let client_tls = client_mtls();
    assert_drain_closes_listener(
        GreeterClient::new(tls_channel_with(addr, client_tls.clone()).await),
        shutdown_tx,
        served,
        async {
            match Channel::connect_tls(addr, client_tls).await {
                Err(_) => true,
                Ok(channel) => GreeterClient::new(channel)
                    .say_hello(Request::new(req("late")))
                    .await
                    .is_err(),
            }
        },
    )
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_graceful_shutdown_stops_accepting_new_connections() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_unix_until_shutdown(sock, async {
                shutdown_rx.await.ok();
            })
            .await
            .ok();
    });
    assert_drain_closes_listener(
        GreeterClient::new(unix_channel(&path).await),
        shutdown_tx,
        served,
        async {
            match Channel::connect_unix(&path).await {
                Err(_) => true,
                Ok(channel) => GreeterClient::new(channel)
                    .say_hello(Request::new(req("late")))
                    .await
                    .is_err(),
            }
        },
    )
    .await;
}
