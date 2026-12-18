use super::*;

fn one_ok_one_exhausted(codes: [Code; 2], what: &str) {
    assert!(
        codes.contains(&Code::Ok) && codes.contains(&Code::ResourceExhausted),
        "{what}: one Ok and one RESOURCE_EXHAUSTED, got {codes:?}"
    );
}

async fn assert_rpc_cap(client: &GreeterClient) {
    let (a, b) = tokio::join!(
        client.say_hello(Request::new(req("a"))),
        client.say_hello(Request::new(req("b"))),
    );
    one_ok_one_exhausted(
        [
            a.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
            b.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
        ],
        "unary",
    );

    let (c, d) = tokio::join!(client.server_hello(Request::new(req("c"))), async {
        let (tx, call) = client.stream_hello(Request::new(()));
        drop(tx);
        call.await
    });
    one_ok_one_exhausted(
        [
            c.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
            d.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
        ],
        "server-stream/bidi",
    );

    let (e, f) = tokio::join!(
        async {
            let (tx, call) = client.client_hello(Request::new(()));
            drop(tx);
            call.await
        },
        client.say_hello(Request::new(req("g"))),
    );
    one_ok_one_exhausted(
        [
            e.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
            f.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
        ],
        "client-stream",
    );
}

fn require_server_rpc_cap(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.concurrent_rpc_limit() != Some(1) {
        return Err(Status::internal("rpc concurrent_rpc_limit"));
    }
    Ok(())
}

fn require_client_rpc_cap(call: &mut Outgoing<'_>) -> Result<(), Status> {
    if call.concurrent_rpc_limit() != Some(1) {
        return Err(Status::internal("outgoing concurrent_rpc_limit"));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extra_rpcs_are_refused_when_the_process_cap_is_hit() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_concurrent_rpcs(1)
            .intercept(require_server_rpc_cap)
            .serve_listener(listener)
    })
    .await;
    assert_rpc_cap(&GreeterClient::new(channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tls_extra_rpcs_are_refused_when_the_process_cap_is_hit() {
    let tls = tls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_concurrent_rpcs(1)
            .intercept(require_server_rpc_cap)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    assert_rpc_cap(&GreeterClient::new(tls_channel(addr).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mtls_extra_rpcs_are_refused_when_the_process_cap_is_hit() {
    let tls = mtls_identity();
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Slow)
            .max_concurrent_rpcs(1)
            .intercept(require_server_rpc_cap)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
    })
    .await;
    let client_tls = client_mtls();
    assert_rpc_cap(&GreeterClient::new(
        tls_channel_with(addr, client_tls).await,
    ))
    .await;
    task.abort();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unix_extra_rpcs_are_refused_when_the_process_cap_is_hit() {
    let (path, _guard, task) = start_unix(move |sock| {
        GreeterServer::new(Slow)
            .max_concurrent_rpcs(1)
            .intercept(require_server_rpc_cap)
            .serve_unix(sock)
    });
    assert_rpc_cap(&GreeterClient::new(unix_channel(&path).await)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_extra_rpcs_are_refused_when_the_process_cap_is_hit() {
    let (client_io, server) = start_duplex(move |server_io| {
        GreeterServer::new(Slow)
            .max_concurrent_rpcs(1)
            .intercept(require_server_rpc_cap)
            .serve_connection(server_io)
    });
    assert_rpc_cap(&GreeterClient::new(
        Channel::from_io(client_io, "localhost")
            .await
            .expect("from_io"),
    ))
    .await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_extra_rpcs_are_refused_when_the_channel_cap_is_hit() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    assert_rpc_cap(&GreeterClient::new(channel(addr).await).max_concurrent_rpcs(1)).await;
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_io_client_extra_rpcs_are_refused_when_the_channel_cap_is_hit() {
    let (client_io, server) =
        start_duplex(move |server_io| GreeterServer::new(Slow).serve_connection(server_io));
    let ch = Channel::from_io(client_io, "localhost")
        .await
        .expect("from_io")
        .max_concurrent_rpcs(1);
    assert_rpc_cap(&GreeterClient::new(ch)).await;
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channel_config_max_concurrent_rpcs_refuses_extras() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    let ch = channel_cfg(addr, ChannelConfig::new().max_concurrent_rpcs(1)).await;
    assert_rpc_cap(&GreeterClient::new(ch).intercept(require_client_rpc_cap)).await;
    task.abort();
}

#[tokio::test]
async fn client_rpc_cap_releases_after_the_call_finishes() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await)
        .max_concurrent_rpcs(1)
        .intercept(require_client_rpc_cap);
    client
        .say_hello(Request::new(req("a")))
        .await
        .expect("first");
    client
        .say_hello(Request::new(req("b")))
        .await
        .expect("second");
    task.abort();
}

#[tokio::test]
async fn client_rpc_cap_holds_a_server_stream_until_drop() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Echo).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).max_concurrent_rpcs(1);
    let resp = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("stream");
    let err = client
        .say_hello(Request::new(req("b")))
        .await
        .expect_err("held");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(resp);
    client
        .say_hello(Request::new(req("c")))
        .await
        .expect("after drop");
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn client_rpc_cap_is_shared_across_clones() {
    let (addr, task) =
        start_tcp(move |listener| GreeterServer::new(Slow).serve_listener(listener)).await;
    let client = GreeterClient::new(channel(addr).await).max_concurrent_rpcs(1);
    let other = client.clone();
    let (a, b) = tokio::join!(
        client.say_hello(Request::new(req("a"))),
        other.say_hello(Request::new(req("b"))),
    );
    one_ok_one_exhausted(
        [
            a.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
            b.map(|_| Code::Ok).unwrap_or_else(|e| e.code()),
        ],
        "clones",
    );
    task.abort();
}

#[tokio::test]
async fn outbound_rpcs_send_a_kernel_user_agent() {
    let (addr, task) = start_tcp(move |listener| {
        GreeterServer::new(Echo)
            .intercept(require_kernel_user_agent)
            .serve_listener(listener)
    })
    .await;
    assert_kernel_user_agent(channel(addr).await).await;
    task.abort();
}
