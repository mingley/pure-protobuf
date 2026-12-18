use super::*;

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_wait_for_ready_times_out_when_nothing_is_listening() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path).expect("lazy");
    let client = GreeterClient::new(channel);
    let timeout = Duration::from_millis(80);
    let min = Duration::from_millis(50);
    let max = Duration::from_secs(2);
    assert_deadline_in(
        client.say_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    assert_deadline_in(
        client.server_hello(stamp_wait_deadline(Request::new(req("x")), timeout)),
        min,
        max,
    )
    .await;
    let (tx, call) = client.client_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::connect_lazy(addr)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_test_opt_out(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client = TestServiceClient::connect_lazy(addr).expect("lazy");
    assert_test_wait_deadline(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_tls_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_test_opt_out(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_tls_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls).expect("lazy");
    assert_test_wait_deadline(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_mtls_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_test_opt_out(&client))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_mtls_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let client = TestServiceClient::connect_tls_lazy(addr, client_tls).expect("lazy");
    assert_test_wait_deadline(&client).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_unix_request_can_opt_out_of_channel_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_test_opt_out(&client))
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
async fn test_unix_wait_for_ready_times_out_when_nothing_is_listening() {
    let (path, _guard) = unix_test_path();
    let client = TestServiceClient::connect_unix_lazy(&path).expect("lazy");
    assert_test_wait_deadline(&client).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy").wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_reverser_opt_out(&channel))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let channel = Channel::connect_lazy(addr).expect("lazy");
    assert_reverser_wait_deadline(&channel).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_tls_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_reverser_opt_out(&channel))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_tls_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_ca();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    assert_reverser_wait_deadline(&channel).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_mtls_request_can_opt_out_of_channel_wait_for_ready() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_reverser_opt_out(&channel))
        .await
        .expect("opt-out hung");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "opt-out fail-fast took {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_mtls_wait_for_ready_times_out_when_nothing_is_listening() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();

    let client_tls = client_mtls();
    let channel = Channel::connect_tls_lazy(addr, client_tls).expect("lazy");
    assert_reverser_wait_deadline(&channel).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverser_unix_request_can_opt_out_of_channel_wait_for_ready() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path)
        .expect("lazy")
        .wait_for_ready();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(2), assert_reverser_opt_out(&channel))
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
async fn reverser_unix_wait_for_ready_times_out_when_nothing_is_listening() {
    let (path, _guard) = unix_test_path();
    let channel = Channel::connect_unix_lazy(&path).expect("lazy");
    assert_reverser_wait_deadline(&channel).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_unix_fails_on_a_leftover_socket() {
    let (path, _guard) = unix_test_path();
    let leftover = tokio::net::UnixListener::bind(&path).expect("stale");
    drop(leftover);
    let err = GreeterServer::new(Echo)
        .serve_unix(&path)
        .await
        .expect_err("stale path should fail");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_unix_unlink_replaces_a_leftover_socket() {
    let (path, _guard) = unix_test_path();
    let leftover = tokio::net::UnixListener::bind(&path).expect("stale");
    drop(leftover);
    let sock = path.clone();
    let task = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_unix_unlink(sock).await.ok();
    });
    let mut last = None;
    let channel = {
        let mut found = None;
        for _ in 0..80 {
            match Channel::connect_unix(&path).await {
                Ok(channel) => {
                    found = Some(channel);
                    break;
                }
                Err(e) => {
                    last = Some(e);
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
        found.unwrap_or_else(|| panic!("connect after unlink: {last:?}"))
    };
    echo_every_shape(&GreeterClient::new(channel), None).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_unix_unlink_does_not_steal_a_live_socket() {
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let live = tokio::spawn(async move {
        GreeterServer::new(Echo).serve_unix(sock).await.ok();
    });
    let channel = {
        let mut last = None;
        let mut found = None;
        for _ in 0..80 {
            match Channel::connect_unix(&path).await {
                Ok(channel) => {
                    found = Some(channel);
                    break;
                }
                Err(e) => {
                    last = Some(e);
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
        found.unwrap_or_else(|| panic!("live listener never came up: {last:?}"))
    };
    let err = GreeterServer::new(Echo)
        .serve_unix_unlink(&path)
        .await
        .expect_err("must not steal a live socket");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    echo_every_shape(&GreeterClient::new(channel), None).await;
    live.abort();
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_unix_unlink_does_not_steal_when_the_backlog_is_full() {
    let (path, _guard) = unix_test_path();
    let sock =
        socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None).expect("socket");
    sock.bind(&socket2::SockAddr::unix(&path).expect("addr"))
        .expect("bind");
    sock.listen(1).expect("listen");
    let mut held = Vec::new();
    for _ in 0..8 {
        match tokio::time::timeout(
            Duration::from_millis(20),
            tokio::net::UnixStream::connect(&path),
        )
        .await
        {
            Ok(Ok(stream)) => held.push(stream),
            Ok(Err(_)) | Err(_) => break,
        }
    }
    let err = GreeterServer::new(Echo)
        .serve_unix_unlink(&path)
        .await
        .expect_err("full backlog is a live listener");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    assert!(path.exists(), "must not unlink a live inode");
    drop(held);
    drop(sock);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_connect_times_out_when_the_peer_never_speaks_http2() {
    let (path, _guard) = unix_test_path();
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let started = Instant::now();
    let err = Channel::connect_unix_with(
        &path,
        ChannelConfig::new().connect_timeout(Duration::from_millis(80)),
    )
    .await
    .expect_err("handshake should time out");
    assert_handshake_timed_out(&err, started);
    drop(listener);
}

async fn assert_test_opt_out(client: &TestServiceClient) {
    let err = client
        .empty_call(stamp_opt_out(Request::new(Empty::new())))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let err = client
        .streaming_output_call(stamp_opt_out(Request::new(
            StreamingOutputCallRequest::new(),
        )))
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let (tx, call) = client.streaming_input_call(stamp_opt_out(Request::new(())));
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(tx);
    let (tx, call) = client.full_duplex_call(stamp_opt_out(Request::new(())));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(tx);
}

async fn assert_test_wait_deadline(client: &TestServiceClient) {
    let timeout = Duration::from_millis(80);
    let min = Duration::from_millis(50);
    let max = Duration::from_secs(2);
    assert_deadline_in(
        client.empty_call(stamp_wait_deadline(Request::new(Empty::new()), timeout)),
        min,
        max,
    )
    .await;
    assert_deadline_in(
        client.streaming_output_call(stamp_wait_deadline(
            Request::new(StreamingOutputCallRequest::new()),
            timeout,
        )),
        min,
        max,
    )
    .await;
    let (tx, call) = client.streaming_input_call(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
    let (tx, call) = client.full_duplex_call(stamp_wait_deadline(Request::new(()), timeout));
    assert_deadline_in(call, min, max).await;
    drop(tx);
}

async fn assert_reverser_opt_out(channel: &Channel) {
    let err = channel
        .unary::<HelloRequest, HelloReply>(
            "/demo.Reverser/Reverse",
            stamp_opt_out(Request::new(req("nope"))),
        )
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let err = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            stamp_opt_out(Request::new(req("nope"))),
        )
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(
        "/demo.Reverser/Client",
        stamp_opt_out(Request::new(())),
    );
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(tx);
    let (tx, call) = channel
        .bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", stamp_opt_out(Request::new(())));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(tx);
}

async fn assert_reverser_wait_deadline(channel: &Channel) {
    let timeout = Duration::from_millis(80);
    let min = Duration::from_millis(50);
    let max = Duration::from_secs(2);
    assert_deadline_in(
        channel.unary::<HelloRequest, HelloReply>(
            "/demo.Reverser/Reverse",
            stamp_wait_deadline(Request::new(req("x")), timeout),
        ),
        min,
        max,
    )
    .await;
    assert_deadline_in(
        channel.server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            stamp_wait_deadline(Request::new(req("x")), timeout),
        ),
        min,
        max,
    )
    .await;
    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(
        "/demo.Reverser/Client",
        stamp_wait_deadline(Request::new(()), timeout),
    );
    assert_deadline_in(call, min, max).await;
    drop(tx);
    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(
        "/demo.Reverser/Bidi",
        stamp_wait_deadline(Request::new(()), timeout),
    );
    assert_deadline_in(call, min, max).await;
    drop(tx);
}
