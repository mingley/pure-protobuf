use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_server_stream_cancels_a_waiting_producer() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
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
        left.load(Ordering::Relaxed),
        0,
        "producer must wait for the client to leave"
    );
    drop(stream);
    wait_flag(&left).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_handle_cancels_a_live_server_stream_after_headers() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let call = client.server_hello(Request::new(req("ada")));
    let handle = call.handle();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "0");
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "producer must wait until cancel"
    );
    handle.cancel();
    wait_flag(&left).await;
    drop(stream);
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_cancels_a_live_server_stream_after_headers() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let mut request = Request::new(req("ada"));
    request.set_timeout(Duration::from_millis(80));
    let mut stream = client
        .server_hello(request)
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
        left.load(Ordering::Relaxed),
        0,
        "producer must wait until the deadline"
    );
    wait_flag(&left).await;
    drop(stream);
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_bidi_stream_cancels_a_waiting_producer() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "producer must wait for the client to leave"
    );
    drop(stream);
    wait_flag(&left).await;
    drop(tx);
    drop(client);
    task.abort();
}

async fn assert_drop_server_stream_cancels_producer(client: &GreeterClient, left: &AtomicUsize) {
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
        left.load(Ordering::Relaxed),
        0,
        "producer must wait for the client to leave"
    );
    drop(stream);
    wait_flag(left).await;
}

async fn assert_drop_bidi_stream_cancels_producer(client: &GreeterClient, left: &AtomicUsize) {
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "producer must wait for the client to leave"
    );
    drop(stream);
    wait_flag(left).await;
    drop(tx);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_dropping_a_received_stream_cancels_a_waiting_producer() {
    let left = Arc::new(AtomicUsize::new(0));
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_drop_server_stream_cancels_producer(&client, &left).await;
    drop(client);
    task.abort();

    let left = Arc::new(AtomicUsize::new(0));
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_drop_bidi_stream_cancels_producer(&client, &left).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_dropping_a_received_stream_cancels_a_waiting_producer() {
    let left = Arc::new(AtomicUsize::new(0));
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_drop_server_stream_cancels_producer(&client, &left).await;
    drop(client);
    task.abort();

    let left = Arc::new(AtomicUsize::new(0));
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_drop_bidi_stream_cancels_producer(&client, &left).await;
    drop(client);
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_dropping_a_received_stream_cancels_a_waiting_producer() {
    let left = Arc::new(AtomicUsize::new(0));
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_drop_server_stream_cancels_producer(&client, &left).await;
    drop(client);
    task.abort();

    let left = Arc::new(AtomicUsize::new(0));
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_drop_bidi_stream_cancels_producer(&client, &left).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_dropping_a_received_stream_cancels_a_waiting_producer() {
    let left = Arc::new(AtomicUsize::new(0));
    let (client_io, server_io) = duplex_pair();
    let svc = WaitAfterFirst {
        left: Arc::clone(&left),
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
    assert_drop_server_stream_cancels_producer(&client, &left).await;
    drop(client);
    server.abort();

    let left = Arc::new(AtomicUsize::new(0));
    let (client_io, server_io) = duplex_pair();
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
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
    assert_drop_bidi_stream_cancels_producer(&client, &left).await;
    drop(client);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_handle_cancels_a_live_bidi_stream_after_headers() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, call) = client.stream_hello(Request::new(()));
    let handle = call.handle();
    tx.send(req("ada")).await.expect("send");
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "producer must wait until cancel"
    );
    handle.cancel();
    wait_flag(&left).await;
    drop(stream);
    drop(tx);
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_handle_cancels_a_bidi_stream_after_the_sender_closes() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, call) = client.stream_hello(Request::new(()));
    let handle = call.handle();
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "producer must wait until cancel"
    );
    handle.cancel();
    wait_flag(&left).await;
    drop(stream);
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_cancels_a_bidi_stream_after_the_sender_closes() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = BidiWaitAfterFirst {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let mut request = Request::new(());
    request.set_timeout(Duration::from_millis(80));
    let (tx, call) = client.stream_hello(request);
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut stream = call.await.expect("headers").into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "producer must wait until the deadline"
    );
    wait_flag(&left).await;
    drop(stream);
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_handle_cancels_client_streaming_after_the_sender_closes() {
    let drained = Arc::new(AtomicUsize::new(0));
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = ClientStreamWaitAfterClose {
        drained: Arc::clone(&drained),
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, mut call) = client.client_hello(Request::new(()));
    let handle = call.handle();
    tx.send(req("ada")).await.expect("send");
    tx.close();
    wait_half_close_drained(&mut call, &drained).await;
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "handler must wait until cancel"
    );
    handle.cancel();
    let err = call.await.expect_err("cancelled");
    assert_eq!(err.code(), Code::Cancelled, "{err}");
    wait_flag(&left).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_call_cancels_client_streaming_after_the_sender_closes() {
    let drained = Arc::new(AtomicUsize::new(0));
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = ClientStreamWaitAfterClose {
        drained: Arc::clone(&drained),
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let (tx, mut call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    wait_half_close_drained(&mut call, &drained).await;
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "handler must wait until drop"
    );
    drop(call);
    wait_flag(&left).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_cancels_client_streaming_after_the_sender_closes() {
    let drained = Arc::new(AtomicUsize::new(0));
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = ClientStreamWaitAfterClose {
        drained: Arc::clone(&drained),
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let mut request = Request::new(());
    request.set_timeout(Duration::from_millis(200));
    let (tx, mut call) = client.client_hello(request);
    tx.send(req("ada")).await.expect("send");
    tx.close();
    wait_half_close_drained(&mut call, &drained).await;
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "handler must wait until the deadline"
    );
    let err = call.await.expect_err("deadline");
    assert_eq!(err.code(), Code::DeadlineExceeded, "{err}");
    wait_flag(&left).await;
    drop(client);
    task.abort();
}

struct ClientStreamFailAfterOne {
    left: Arc<AtomicUsize>,
}

impl Greeter for ClientStreamFailAfterOne {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(Status::unimplemented("fail-after-one"))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let cancelled = request.cancelled();
        let left = Arc::clone(&self.left);
        drop(tokio::spawn(async move {
            cancelled.await;
            left.fetch_add(1, Ordering::Relaxed);
        }));
        let mut inbound = request.into_inner();
        let first = inbound
            .message()
            .await?
            .ok_or_else(|| Status::internal("empty"))?;
        if first.name().to_str().unwrap_or("") != "ada" {
            return Err(Status::internal("unexpected name"));
        }
        std::future::pending().await
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(Status::unimplemented("fail-after-one"))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let cancelled = request.cancelled();
        let left = Arc::clone(&self.left);
        drop(tokio::spawn(async move {
            cancelled.await;
            left.fetch_add(1, Ordering::Relaxed);
        }));
        let mut inbound = request.into_inner();
        let first = inbound
            .message()
            .await?
            .ok_or_else(|| Status::internal("empty"))?;
        if first.name().to_str().unwrap_or("") != "ada" {
            return Err(Status::internal("unexpected name"));
        }
        std::future::pending().await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_call_handle_cancels_a_bidi_stream_before_headers() {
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
    assert_call_handle_cancels_bidi_before_headers(&client, &probe).await;
    drop(client);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_cancels_a_bidi_stream_before_headers() {
    let left = Arc::new(AtomicUsize::new(0));
    let (addr, listener) = bind().await;
    let svc = ClientStreamFailAfterOne {
        left: Arc::clone(&left),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(svc).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    let mut request = Request::new(());
    request.set_timeout(Duration::from_millis(80));
    let (tx, call) = client.stream_hello(request);
    tx.send(req("ada")).await.expect("send");
    let err = call.await.expect_err("deadline");
    assert_eq!(err.code(), Code::DeadlineExceeded, "{err}");
    wait_flag(&left).await;
    drop(tx);
    drop(client);
    task.abort();
}
