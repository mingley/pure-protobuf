use super::*;

fn serve_test_on(listener: TcpListener) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_listener(listener)
            .await
            .ok();
    })
}

fn serve_test_tls_on(listener: TcpListener, tls: ServerTls) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        TestServiceServer::new(InteropTestService)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    })
}

fn serve_reverser_on(listener: TcpListener) -> tokio::task::JoinHandle<()> {
    let service = Reverser::new(Arc::new(AtomicUsize::new(0)));
    tokio::spawn(async move {
        Server::new(service).serve_listener(listener).await.ok();
    })
}

fn serve_reverser_tls_on(listener: TcpListener, tls: ServerTls) -> tokio::task::JoinHandle<()> {
    let service = Reverser::new(Arc::new(AtomicUsize::new(0)));
    tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    })
}

fn serve_reverser_mtls_on(listener: TcpListener, tls: ServerTls) -> tokio::task::JoinHandle<()> {
    let identity = client_identity();
    let leaf = identity.certificates().next().expect("leaf");
    let service = Reverser::mtls(Arc::new(AtomicUsize::new(0)), leaf);
    tokio::spawn(async move {
        Server::new(service)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy");
    let client = GreeterClient::new(channel).intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(true);
        Ok(())
    });
    wait_then_complete_every_shape(&client, false, async move {
        serve_on(reserved.listen(), Echo, ServerConfig::default())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tls_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    let client = GreeterClient::new(channel).intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(true);
        Ok(())
    });
    wait_then_complete_every_shape(&client, false, async move {
        serve_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_mtls_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    let client = GreeterClient::new(channel).intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(true);
        Ok(())
    });
    wait_then_complete_every_shape(&client, false, async move {
        serve_tls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_unix_client_interceptor_can_set_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path).expect("lazy");
    let client = GreeterClient::new(channel).intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(true);
        Ok(())
    });
    wait_then_complete_every_shape(&client, false, async {
        let sock = path.clone();
        tokio::spawn(async move {
            GreeterServer::new(Echo).serve_unix(sock).await.ok();
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = GreeterClient::new(Channel::connect_lazy(addr).expect("lazy").wait_for_ready())
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tls_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = GreeterClient::new(
        Channel::connect_tls_lazy(addr, client_tls)
            .expect("lazy")
            .wait_for_ready(),
    )
    .intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(false);
        Ok(())
    });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_mtls_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = GreeterClient::new(
        Channel::connect_tls_lazy(addr, client_tls)
            .expect("lazy")
            .wait_for_ready(),
    )
    .intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(false);
        Ok(())
    });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_unix_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let client = GreeterClient::new(
        Channel::connect_unix_lazy(&path)
            .expect("lazy")
            .wait_for_ready(),
    )
    .intercept(|call: &mut Outgoing<'_>| {
        call.set_wait_for_ready(false);
        Ok(())
    });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_channel_wait_for_ready_completes_once_the_server_listens() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready();
    let client = GreeterClient::new(channel);
    wait_then_complete_every_shape(&client, false, async {
        let sock = path.clone();
        tokio::spawn(async move {
            GreeterServer::new(Echo).serve_unix(sock).await.ok();
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::connect_lazy(addr).expect("lazy");
    wait_then_complete_test(
        &client,
        true,
        async move { serve_test_on(reserved.listen()) },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::connect_lazy(addr)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_test(
        &client,
        false,
        async move { serve_test_on(reserved.listen()) },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_tls_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls).expect("lazy");
    wait_then_complete_test(&client, true, async move {
        serve_test_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_tls_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_test(&client, false, async move {
        serve_test_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_mtls_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls).expect("lazy");
    wait_then_complete_test(&client, true, async move {
        serve_test_tls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_mtls_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_test(&client, false, async move {
        serve_test_tls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_unix_wait_for_ready_completes_once_the_server_listens() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::connect_unix_lazy(&path).expect("lazy");
    wait_then_complete_test(&client, true, async {
        let sock = path.clone();
        tokio::spawn(async move {
            TestServiceServer::new(InteropTestService)
                .serve_unix(sock)
                .await
                .ok();
        })
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_unix_channel_wait_for_ready_completes_once_the_server_listens() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_test(&client, false, async {
        let sock = path.clone();
        tokio::spawn(async move {
            TestServiceServer::new(InteropTestService)
                .serve_unix(sock)
                .await
                .ok();
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::connect_lazy(addr)
        .expect("lazy")
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(true);
            Ok(())
        });
    wait_then_complete_test(
        &client,
        false,
        async move { serve_test_on(reserved.listen()) },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_tls_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(true);
            Ok(())
        });
    wait_then_complete_test(&client, false, async move {
        serve_test_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_mtls_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(true);
            Ok(())
        });
    wait_then_complete_test(&client, false, async move {
        serve_test_tls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_unix_client_interceptor_can_set_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::connect_unix_lazy(&path)
        .expect("lazy")
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(true);
            Ok(())
        });
    wait_then_complete_test(&client, false, async {
        let sock = path.clone();
        tokio::spawn(async move {
            TestServiceServer::new(InteropTestService)
                .serve_unix(sock)
                .await
                .ok();
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::connect_lazy(addr)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_test_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_tls_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_test_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_mtls_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_test_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_unix_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_err_on_test_every_shape(&client, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy");
    wait_then_complete_reverser(&channel, true, async move {
        serve_reverser_on(reserved.listen())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy").wait_for_ready();
    wait_then_complete_reverser(&channel, false, async move {
        serve_reverser_on(reserved.listen())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_tls_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    wait_then_complete_reverser(&channel, true, async move {
        serve_reverser_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_tls_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_reverser(&channel, false, async move {
        serve_reverser_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_mtls_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    wait_then_complete_reverser(&channel, true, async move {
        serve_reverser_mtls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_mtls_channel_wait_for_ready_completes_once_the_server_listens() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_reverser(&channel, false, async move {
        serve_reverser_mtls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_unix_wait_for_ready_completes_once_the_server_listens() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path).expect("lazy");
    wait_then_complete_reverser(&channel, true, async {
        let sock = path.clone();
        tokio::spawn(async move {
            Server::new(Reverser::new(Arc::new(AtomicUsize::new(0))))
                .serve_unix(sock)
                .await
                .ok();
        })
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_unix_channel_wait_for_ready_completes_once_the_server_listens() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready();
    wait_then_complete_reverser(&channel, false, async {
        let sock = path.clone();
        tokio::spawn(async move {
            Server::new(Reverser::new(Arc::new(AtomicUsize::new(0))))
                .serve_unix(sock)
                .await
                .ok();
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel =
        Channel::connect_lazy(addr)
            .expect("lazy")
            .intercept(|call: &mut Outgoing<'_>| {
                call.set_wait_for_ready(true);
                Ok(())
            });
    wait_then_complete_reverser(&channel, false, async move {
        serve_reverser_on(reserved.listen())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_tls_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(true);
            Ok(())
        });
    wait_then_complete_reverser(&channel, false, async move {
        serve_reverser_tls_on(reserved.listen(), tls_identity())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_mtls_client_interceptor_can_set_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(true);
            Ok(())
        });
    wait_then_complete_reverser(&channel, false, async move {
        serve_reverser_mtls_on(reserved.listen(), mtls_identity())
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_unix_client_interceptor_can_set_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let channel =
        Channel::connect_unix_lazy(&path)
            .expect("lazy")
            .intercept(|call: &mut Outgoing<'_>| {
                call.set_wait_for_ready(true);
                Ok(())
            });
    wait_then_complete_reverser(&channel, false, async {
        let sock = path.clone();
        tokio::spawn(async move {
            Server::new(Reverser::new(Arc::new(AtomicUsize::new(0))))
                .serve_unix(sock)
                .await
                .ok();
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_reverser_err_every_shape(&channel, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_tls_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_reverser_err_every_shape(&channel, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_mtls_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_reverser_err_every_shape(&channel, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reverser_unix_client_interceptor_can_opt_out_of_channel_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready()
        .intercept(|call: &mut Outgoing<'_>| {
            call.set_wait_for_ready(false);
            Ok(())
        });
    let started = Instant::now();
    tokio::time::timeout(
        Duration::from_secs(2),
        assert_reverser_err_every_shape(&channel, Code::Unavailable),
    )
    .await
    .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_request_can_opt_out_of_channel_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready();
    let client = GreeterClient::new(channel);
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_opt_out_every_shape(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

async fn wait_then_complete_reverser(
    channel: &Channel,
    wait_on_request: bool,
    start: impl std::future::Future,
) {
    let timeout = Some(Duration::from_secs(5));
    let mut unary = channel.unary::<HelloRequest, HelloReply>(
        "/demo.Reverser/Reverse",
        stamp_wait_ready(Request::new(req("stressed")), wait_on_request, timeout),
    );
    let mut server_stream = channel.server_streaming::<HelloRequest, HelloReply>(
        "/demo.Reverser/Server",
        stamp_wait_ready(Request::new(req("stressed")), wait_on_request, timeout),
    );
    let (tx_c, mut client_stream) = channel.client_streaming::<HelloRequest, HelloReply>(
        "/demo.Reverser/Client",
        stamp_wait_ready(Request::new(()), wait_on_request, timeout),
    );
    let (tx_b, mut bidi) = channel.bidi::<HelloRequest, HelloReply>(
        "/demo.Reverser/Bidi",
        stamp_wait_ready(Request::new(()), wait_on_request, timeout),
    );

    tokio::select! {
        biased;
        result = &mut unary => panic!("unary finished before the server listened: {result:?}"),
        result = &mut server_stream => panic!("server-stream finished before the server listened: {result:?}"),
        result = &mut client_stream => panic!("client-stream finished before the server listened: {result:?}"),
        result = &mut bidi => panic!("bidi finished before the server listened: {result:?}"),
        () = tokio::time::sleep(Duration::from_millis(80)) => {}
    }

    let _guard = start.await;

    let reply = tokio::time::timeout(Duration::from_secs(2), unary)
        .await
        .expect("unary hung after listen")
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "desserts");

    let mut stream = tokio::time::timeout(Duration::from_secs(2), server_stream)
        .await
        .expect("server-stream hung after listen")
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");

    tx_c.send(req("stressed")).await.expect("send");
    tx_c.close();
    let reply = tokio::time::timeout(Duration::from_secs(2), client_stream)
        .await
        .expect("client-stream hung after listen")
        .expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "desserts");

    tx_b.send(req("stressed")).await.expect("send");
    tx_b.close();
    let mut inbound = tokio::time::timeout(Duration::from_secs(2), bidi)
        .await
        .expect("bidi hung after listen")
        .expect("bidi")
        .into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
}

async fn wait_then_complete_test(
    client: &TestServiceClient,
    wait_on_request: bool,
    start: impl std::future::Future,
) {
    let timeout = Some(Duration::from_secs(5));
    let mut unary = client.empty_call(stamp_wait_ready(
        Request::new(Empty::new()),
        wait_on_request,
        timeout,
    ));
    let mut server_stream = client.streaming_output_call(stamp_wait_ready(
        Request::new(StreamingOutputCallRequest::new()),
        wait_on_request,
        timeout,
    ));
    let (tx_c, mut client_stream) =
        client.streaming_input_call(stamp_wait_ready(Request::new(()), wait_on_request, timeout));
    let (tx_b, mut bidi) =
        client.full_duplex_call(stamp_wait_ready(Request::new(()), wait_on_request, timeout));

    tokio::select! {
        biased;
        result = &mut unary => panic!("unary finished before the server listened: {result:?}"),
        result = &mut server_stream => panic!("server-stream finished before the server listened: {result:?}"),
        result = &mut client_stream => panic!("client-stream finished before the server listened: {result:?}"),
        result = &mut bidi => panic!("bidi finished before the server listened: {result:?}"),
        () = tokio::time::sleep(Duration::from_millis(80)) => {}
    }

    let _guard = start.await;

    tokio::time::timeout(Duration::from_secs(2), unary)
        .await
        .expect("unary hung after listen")
        .expect("unary");

    let mut stream = tokio::time::timeout(Duration::from_secs(2), server_stream)
        .await
        .expect("server-stream hung after listen")
        .expect("server-stream")
        .into_inner();
    assert!(
        stream.message().await.expect("end").is_none(),
        "empty StreamingOutputCall plan must end"
    );

    tx_c.close();
    tokio::time::timeout(Duration::from_secs(2), client_stream)
        .await
        .expect("client-stream hung after listen")
        .expect("client-stream");

    tx_b.close();
    let mut inbound = tokio::time::timeout(Duration::from_secs(2), bidi)
        .await
        .expect("bidi hung after listen")
        .expect("bidi")
        .into_inner();
    assert!(
        inbound.message().await.expect("end").is_none(),
        "empty FullDuplexCall must end"
    );
}
