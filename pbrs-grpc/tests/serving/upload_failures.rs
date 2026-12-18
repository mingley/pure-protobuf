use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_a_client_stream_after_a_message_is_that_status_not_internal() {
    let probe = Arc::new(SenderFailureProbe::default());
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: false,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    assert_client_stream_sender_fail(&client, &probe).await;
    drop(client);
    task.abort();
}

fn stream_abort_status() -> Status {
    let mut info = pbrs_grpc::pb::ErrorInfo::new();
    info.set_reason("STREAM_ABORTED");
    info.set_domain("example.com");
    Status::with_error_details(
        Code::NotFound,
        "gone",
        [pbrs_grpc::pb::Any::pack(&info).expect("pack")],
    )
    .expect("details")
}

fn assert_stream_abort(err: &Status) {
    assert_eq!(err.code(), Code::NotFound, "{err}");
    assert_eq!(err.message(), "gone");
    let info = err
        .error_details()
        .expect("details")
        .error_info
        .expect("ErrorInfo");
    assert_eq!(info.reason().to_str().unwrap_or(""), "STREAM_ABORTED");
}

/// Client-streaming: no request-side `grpc-status`; the Call gets `status`.
async fn assert_client_stream_sender_fail(client: &GreeterClient, probe: &SenderFailureProbe) {
    let expected = probe.admitted.load(Ordering::Acquire) + 1;
    let (tx, mut call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    await_sender_failure_admission(&mut call, probe, expected).await;
    tx.fail(stream_abort_status()).await;
    let result = drive_sender_failure(call, probe, "client failure status").await;
    assert_stream_abort(&result.expect_err("fail"));
    await_sender_failure_drop(probe, expected, false).await;
}

/// Bidi before headers: the Call gets `status`, not `UNAVAILABLE` from RST.
async fn assert_bidi_sender_fail_before_headers(
    client: &GreeterClient,
    probe: &SenderFailureProbe,
) {
    for _ in 0..24 {
        let expected = probe.admitted.load(Ordering::Acquire) + 1;
        let (tx, mut call) = client.stream_hello(Request::new(()));
        tx.send(req("ada")).await.expect("send");
        await_sender_failure_admission(&mut call, probe, expected).await;
        tx.fail(stream_abort_status()).await;
        let result = drive_sender_failure(call, probe, "bidi failure status").await;
        assert_stream_abort(&result.expect_err("fail"));
        await_sender_failure_drop(probe, expected, false).await;
    }
}

/// Bidi after headers: inbound Streaming sees CANCELLED, not `status`.
async fn assert_bidi_sender_fail_after_headers(client: &GreeterClient, probe: &SenderFailureProbe) {
    let expected = probe.admitted.load(Ordering::Acquire) + 1;
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    drive_sender_failure(
        std::future::poll_fn(|_| {
            if probe.child_pending.load(Ordering::Acquire) == expected {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        probe,
        "after-header cancellation-child admission",
    )
    .await;
    assert_eq!(probe.child_done.load(Ordering::Acquire), expected - 1);
    assert_eq!(probe.handler_dropped.load(Ordering::Acquire), expected);
    assert_eq!(probe.producer_dropped.load(Ordering::Acquire), expected - 1);
    tx.fail(stream_abort_status()).await;
    let err = stream.message().await.expect_err("reset after fail");
    assert_eq!(err.code(), Code::Cancelled, "{err}");
    assert_ne!(
        err.message(),
        "gone",
        "fail after headers must not surface the request status on Streaming: {err}"
    );
    await_sender_failure_drop(probe, expected, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_a_bidi_stream_before_headers_is_that_status_not_unavailable() {
    let probe = Arc::new(SenderFailureProbe::default());
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: false,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    // Preserve all24 before-header reset/status interleavings after admission.
    assert_bidi_sender_fail_before_headers(&client, &probe).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_a_bidi_stream_after_headers_is_cancelled_not_that_status() {
    let probe = Arc::new(SenderFailureProbe::default());
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: true,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    assert_bidi_sender_fail_after_headers(&client, &probe).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_failing_a_request_stream_is_that_status_or_cancelled() {
    let probe = Arc::new(SenderFailureProbe::default());
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: false,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_client_stream_sender_fail(&client, &probe).await;
    assert_bidi_sender_fail_before_headers(&client, &probe).await;
    drop(client);
    task.abort();

    let probe = Arc::new(SenderFailureProbe::default());
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: true,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_bidi_sender_fail_after_headers(&client, &probe).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_failing_a_request_stream_is_that_status_or_cancelled() {
    let probe = Arc::new(SenderFailureProbe::default());
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: false,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_client_stream_sender_fail(&client, &probe).await;
    assert_bidi_sender_fail_before_headers(&client, &probe).await;
    drop(client);
    task.abort();

    let probe = Arc::new(SenderFailureProbe::default());
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: true,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_bidi_sender_fail_after_headers(&client, &probe).await;
    drop(client);
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_failing_a_request_stream_is_that_status_or_cancelled() {
    let probe = Arc::new(SenderFailureProbe::default());
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: false,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_client_stream_sender_fail(&client, &probe).await;
    assert_bidi_sender_fail_before_headers(&client, &probe).await;
    drop(client);
    task.abort();

    let probe = Arc::new(SenderFailureProbe::default());
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: true,
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_bidi_sender_fail_after_headers(&client, &probe).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_failing_a_request_stream_is_that_status_or_cancelled() {
    let probe = Arc::new(SenderFailureProbe::default());
    let (client_io, server_io) = duplex_pair();
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: false,
    };
    let server = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_client_stream_sender_fail(&client, &probe).await;
    assert_bidi_sender_fail_before_headers(&client, &probe).await;
    drop(client);
    server.abort();

    let probe = Arc::new(SenderFailureProbe::default());
    let (client_io, server_io) = duplex_pair();
    let svc = SenderFailureService {
        probe: Arc::clone(&probe),
        echo_first: true,
    };
    let server = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_bidi_sender_fail_after_headers(&client, &probe).await;
    drop(client);
    server.abort();
}
