use super::*;

/// A pending handler that reports both entry and destruction.
#[derive(Default)]
struct HangState {
    started: tokio::sync::Notify,
    dropped: tokio::sync::Notify,
}

struct Hang {
    state: Arc<HangState>,
}

struct HangGuard<'a>(&'a tokio::sync::Notify);

impl Drop for HangGuard<'_> {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

impl Hang {
    async fn hang(&self) {
        let _guard = HangGuard(&self.state.dropped);
        self.state.started.notify_one();
        std::future::pending::<()>().await;
    }
}

impl pbrs_grpc::Greeter for Hang {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.hang().await;
        let mut reply = HelloReply::new();
        reply.set_message(request.get_ref().name());
        Ok(Response::new(reply))
    }

    async fn client_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        self.hang().await;
        Err(Status::internal("handler should have been dropped"))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        self.hang().await;
        Err(Status::internal("handler should have been dropped"))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        self.hang().await;
        Err(Status::internal("handler should have been dropped"))
    }
}

async fn assert_cancel_after_begin_is_cancelled_not_ok(client: &GreeterClient) {
    let (tx, call) = client.client_hello(Request::new(()));
    let handle = call.handle();
    handle.cancel();
    // Hold `tx` until the call settles. Dropping it is a half-close, which
    // can complete as OK before the RST is observed.
    let err = call.await.expect_err("cancel_after_begin");
    assert_eq!(err.code(), Code::Cancelled, "{err}");
    drop(tx);
}

#[tokio::test]
async fn cancel_after_begin_is_cancelled_not_ok() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    assert_cancel_after_begin_is_cancelled_not_ok(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test]
async fn tls_cancel_after_begin_is_cancelled_not_ok() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_cancel_after_begin_is_cancelled_not_ok(&GreeterClient::new(tls_channel(addr).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn mtls_cancel_after_begin_is_cancelled_not_ok() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo).serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_cancel_after_begin_is_cancelled_not_ok(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn unix_cancel_after_begin_is_cancelled_not_ok() {
    let (path, _guard, task) = start_unix(move |sock| GreeterServer::new(Echo).serve_unix(sock));
    assert_cancel_after_begin_is_cancelled_not_ok(&GreeterClient::new(unix_channel(&path).await))
        .await;
    task.abort();
}

#[tokio::test]
async fn from_io_cancel_after_begin_is_cancelled_not_ok() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Echo).serve_connection(server_io));
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io");
    assert_cancel_after_begin_is_cancelled_not_ok(&GreeterClient::new(channel)).await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_reset_drops_the_handler() {
    let state = Arc::new(HangState::default());
    let (addr, listener) = bind().await;
    let hang = Hang {
        state: Arc::clone(&state),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    assert_reset_drops_handler(client.say_hello(Request::new(req("ada"))), &state).await;
    assert_reset_drops_handler(client.server_hello(Request::new(req("ada"))), &state).await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_reset_drops_handler(call, &state).await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_reset_drops_handler(call, &state).await;
    drop(tx);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_call_drops_the_handler() {
    let state = Arc::new(HangState::default());
    let (addr, listener) = bind().await;
    let hang = Hang {
        state: Arc::clone(&state),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_listener(listener).await.ok();
    });
    let client = GreeterClient::new(channel(addr).await);
    assert_drop_call_drops_handler(client.say_hello(Request::new(req("ada"))), &state).await;
    assert_drop_call_drops_handler(client.server_hello(Request::new(req("ada"))), &state).await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_drop_call_drops_handler(call, &state).await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_drop_call_drops_handler(call, &state).await;
    drop(tx);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_hanging_handler_drops_on_call_drop_and_reset() {
    let state = Arc::new(HangState::default());
    let tls = tls_identity();
    let (addr, listener) = bind().await;
    let hang = Hang {
        state: Arc::clone(&state),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client = GreeterClient::new(tls_channel(addr).await);
    assert_hang_drop_and_reset_on_every_shape(&client, &state).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_hanging_handler_drops_on_call_drop_and_reset() {
    let state = Arc::new(HangState::default());
    let tls = mtls_identity();
    let (addr, listener) = bind().await;
    let hang = Hang {
        state: Arc::clone(&state),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let client_tls = client_mtls();
    let client = GreeterClient::new(tls_channel_with(addr, client_tls).await);
    assert_hang_drop_and_reset_on_every_shape(&client, &state).await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_hanging_handler_drops_on_call_drop_and_reset() {
    let state = Arc::new(HangState::default());
    let (path, _guard) = unix_test_path();
    let sock = path.clone();
    let hang = Hang {
        state: Arc::clone(&state),
    };
    let task = tokio::spawn(async move {
        GreeterServer::new(hang).serve_unix(sock).await.ok();
    });
    let client = GreeterClient::new(unix_channel(&path).await);
    assert_hang_drop_and_reset_on_every_shape(&client, &state).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_hanging_handler_drops_on_call_drop_and_reset() {
    let state = Arc::new(HangState::default());
    let (client_io, server_io) = duplex_pair();
    let hang = Hang {
        state: Arc::clone(&state),
    };
    let server = tokio::spawn(async move {
        GreeterServer::new(hang)
            .serve_connection(server_io)
            .await
            .ok();
    });
    let client = GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    );
    assert_hang_drop_and_reset_on_every_shape(&client, &state).await;
    server.abort();
}

async fn wait_for_hanging_handler<T>(call: &mut Call<T>, state: &HangState) {
    // Drive the lazy Call until the handler acknowledges entry. The watchdog
    // bounds a stalled test even when integration tests share a busy machine.
    tokio::select! {
        biased;
        _ = call => panic!("Hang returned before cancellation"),
        () = state.started.notified() => {},
        () = tokio::time::sleep(Duration::from_secs(1)) => {
            panic!("handler should have started");
        }
    }
}

async fn assert_drop_call_drops_handler<T>(mut call: Call<T>, state: &HangState) {
    wait_for_hanging_handler(&mut call, state).await;
    drop(call);
    tokio::time::timeout(Duration::from_millis(250), state.dropped.notified())
        .await
        .expect("dropping the Call should RST the stream and destroy the handler");
}

async fn assert_reset_drops_handler<T>(mut call: Call<T>, state: &HangState) {
    wait_for_hanging_handler(&mut call, state).await;
    call.handle().cancel();
    tokio::time::timeout(Duration::from_millis(250), async {
        let err = match call.await {
            Ok(_) => panic!("cancelled Call resolved Ok"),
            Err(status) => status,
        };
        assert_eq!(err.code(), Code::Cancelled, "{err}");
        state.dropped.notified().await;
    })
    .await
    .expect("CallHandle cancel should RST the stream and destroy the handler");
}

async fn assert_hang_drop_and_reset_on_every_shape(client: &GreeterClient, state: &HangState) {
    assert_drop_call_drops_handler(client.say_hello(Request::new(req("ada"))), state).await;
    assert_drop_call_drops_handler(client.server_hello(Request::new(req("ada"))), state).await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_drop_call_drops_handler(call, state).await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_drop_call_drops_handler(call, state).await;
    drop(tx);

    assert_reset_drops_handler(client.say_hello(Request::new(req("ada"))), state).await;
    assert_reset_drops_handler(client.server_hello(Request::new(req("ada"))), state).await;
    let (tx, call) = client.client_hello(Request::new(()));
    assert_reset_drops_handler(call, state).await;
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_reset_drops_handler(call, state).await;
    drop(tx);
}
