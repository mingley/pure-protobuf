use super::*;

pub(super) fn stamp_opt_out<T>(mut request: Request<T>) -> Request<T> {
    request.set_wait_for_ready(false);
    request.set_timeout(Duration::from_secs(5));
    request
}

pub(super) fn stamp_wait_deadline<T>(mut request: Request<T>, timeout: Duration) -> Request<T> {
    request.set_wait_for_ready(true);
    request.set_timeout(timeout);
    request
}

pub(super) async fn echo_every_shape(client: &GreeterClient, timeout: Option<Duration>) {
    let reply = client
        .say_hello(stamp_timeout(Request::new(req("ada")), timeout))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut stream = client
        .server_hello(stamp_timeout(Request::new(req("ada")), timeout))
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(stream.message().await.expect("end").is_none());
    assert!(
        stream.is_terminated(),
        "server-stream fused after end-of-stream"
    );

    let (tx, call) = client.client_hello(stamp_timeout(Request::new(()), timeout));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(stamp_timeout(Request::new(()), timeout));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
    assert!(inbound.message().await.expect("end").is_none());
    assert!(
        inbound.is_terminated(),
        "bidi inbound fused after end-of-stream"
    );
}

pub(super) async fn echo_test_every_shape(client: &TestServiceClient) {
    client
        .empty_call(Request::new(Empty::new()))
        .await
        .expect("unary");

    let mut stream = client
        .streaming_output_call(Request::new(StreamingOutputCallRequest::new()))
        .await
        .expect("server-stream")
        .into_inner();
    assert!(
        stream.message().await.expect("end").is_none(),
        "empty StreamingOutputCall plan must end"
    );
    assert!(
        stream.is_terminated(),
        "StreamingOutputCall fused after end-of-stream"
    );

    let (tx, call) = client.streaming_input_call(Request::new(()));
    tx.close();
    call.await.expect("client-stream");

    let (tx, call) = client.full_duplex_call(Request::new(()));
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    assert!(
        inbound.message().await.expect("end").is_none(),
        "empty FullDuplexCall must end"
    );
    assert!(
        inbound.is_terminated(),
        "FullDuplexCall fused after end-of-stream"
    );
}

pub(super) async fn gzip_test_every_shape(client: &TestServiceClient) {
    let empty = client
        .empty_call(Request::new(Empty::new()))
        .await
        .expect("unary");
    assert!(empty.compressed(), "EmptyCall gzip");
    assert_eq!(empty.encoding(), Some("gzip"), "{:?}", empty.encoding());

    let reply = client
        .streaming_output_call(Request::new(StreamingOutputCallRequest::new()))
        .await
        .expect("server-stream");
    assert_eq!(
        reply.encoding(),
        Some("gzip"),
        "StreamingOutputCall encoding"
    );
    let mut stream = reply.into_inner();
    assert!(
        stream.message().await.expect("end").is_none(),
        "empty StreamingOutputCall plan must end"
    );

    let (tx, call) = client.streaming_input_call(Request::new(()));
    assert!(tx.compress(), "StreamingInputCall StreamSender must gzip");
    tx.close();
    let summary = call.await.expect("client-stream");
    assert!(summary.compressed(), "StreamingInputCall reply gzip");
    assert_eq!(summary.encoding(), Some("gzip"));

    let (tx, call) = client.full_duplex_call(Request::new(()));
    assert!(tx.compress(), "FullDuplexCall StreamSender must gzip");
    let reply = call.await.expect("bidi");
    assert_eq!(reply.encoding(), Some("gzip"), "FullDuplexCall encoding");
    tx.close();
    let mut inbound = reply.into_inner();
    assert!(
        inbound.message().await.expect("end").is_none(),
        "empty FullDuplexCall must end"
    );
}

pub(super) async fn echo_reverser_every_shape(channel: &Channel) {
    let reply: HelloReply = channel
        .unary("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect("unary")
        .into_inner();
    assert_eq!(name_of(&reply), "desserts");

    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("stressed")),
        )
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
    assert!(stream.message().await.expect("end").is_none());

    let (tx, call) = channel
        .client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "desserts");

    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "desserts");
    assert!(inbound.message().await.expect("end").is_none());
}

pub(super) async fn gzip_reverser_every_shape(channel: &Channel) {
    let reply = channel
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect("unary");
    assert!(reply.compressed(), "Reverse gzip");
    assert_eq!(reply.encoding(), Some("gzip"));
    assert_eq!(name_of(reply.get_ref()), "desserts");

    let reply = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("stressed")),
        )
        .await
        .expect("server-stream");
    assert_eq!(reply.encoding(), Some("gzip"), "Server encoding");
    let mut stream = reply.into_inner();
    let framed = stream.next_framed().await.expect("frame").expect("message");
    assert!(framed.compressed, "Server frames gzip");
    assert_eq!(name_of(&framed.message), "desserts");

    let (tx, call) = channel
        .client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    assert!(tx.compress(), "Client StreamSender must gzip");
    tx.send(req("stressed")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert!(reply.compressed(), "Client reply gzip");
    assert_eq!(reply.encoding(), Some("gzip"));
    assert_eq!(name_of(reply.get_ref()), "desserts");

    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    assert!(tx.compress(), "Bidi StreamSender must gzip");
    let reply = call.await.expect("bidi");
    assert_eq!(reply.encoding(), Some("gzip"), "Bidi encoding");
    let mut inbound = reply.into_inner();
    tx.send(req("stressed")).await.expect("send");
    let framed = inbound
        .next_framed()
        .await
        .expect("frame")
        .expect("message");
    assert!(framed.compressed, "Bidi frames gzip");
    assert_eq!(name_of(&framed.message), "desserts");
    tx.close();
    while inbound.message().await.expect("drain").is_some() {}
}

pub(super) fn fat_test_payload() -> Payload {
    let mut p = Payload::new();
    p.set_body(vec![0u8; 64]);
    p
}

pub(super) async fn assert_greeter_oversize_every_shape(client: &GreeterClient) {
    let oversize = req(&"x".repeat(64));
    let err = client
        .say_hello(Request::new(oversize.clone()))
        .await
        .expect_err("unary over the server cap");
    assert_eq!(err.code(), Code::ResourceExhausted);
    match client.server_hello(Request::new(oversize.clone())).await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream over the server cap must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(oversize.clone()).await.expect("send");
    tx.close();
    let err = call.await.expect_err("client-stream over the server cap");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(oversize).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi over the server cap must fail"),
        },
    }
}

pub(super) fn fat_test_response() -> SimpleRequest {
    let mut r = SimpleRequest::new();
    r.set_response_size(64);
    r
}

pub(super) fn fat_test_output_plan() -> StreamingOutputCallRequest {
    let mut r = StreamingOutputCallRequest::new();
    let mut p = ResponseParameters::new();
    p.set_size(64);
    r.response_parameters_mut().push(p);
    r
}

pub(super) async fn assert_test_oversize_encode_every_shape(client: &TestServiceClient) {
    // EmptyCall and StreamingInputCall responses stay under the 16-byte cap.
    let err = client
        .unary_call(Request::new(fat_test_response()))
        .await
        .expect_err("unary encode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");

    match client
        .streaming_output_call(Request::new(fat_test_output_plan()))
        .await
    {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream over the encode cap must fail"),
        },
    }

    let (tx, call) = client.full_duplex_call(Request::new(()));
    tx.send(fat_test_output_plan()).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi over the encode cap must fail"),
        },
    }
}

pub(super) async fn wait_then_complete_every_shape(
    client: &GreeterClient,
    wait_on_request: bool,
    start: impl std::future::Future,
) {
    let timeout = Some(Duration::from_secs(5));
    let mut unary = client.say_hello(stamp_wait_ready(
        Request::new(req("late")),
        wait_on_request,
        timeout,
    ));
    let mut server_stream = client.server_hello(stamp_wait_ready(
        Request::new(req("late")),
        wait_on_request,
        timeout,
    ));
    let (tx_c, mut client_stream) =
        client.client_hello(stamp_wait_ready(Request::new(()), wait_on_request, timeout));
    let (tx_b, mut bidi) =
        client.stream_hello(stamp_wait_ready(Request::new(()), wait_on_request, timeout));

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
    assert_eq!(name_of(reply.get_ref()), "late");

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
    assert_eq!(name_of(&first), "late");

    tx_c.send(req("late")).await.expect("send");
    tx_c.close();
    let reply = tokio::time::timeout(Duration::from_secs(2), client_stream)
        .await
        .expect("client-stream hung after listen")
        .expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "late");

    tx_b.send(req("late")).await.expect("send");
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
    assert_eq!(name_of(&first), "late");
}

pub(super) fn echo_named_stream(name: String) -> Response<pbrs_grpc::Streaming<HelloReply>> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        tx.send(common::reply(name)).await.ok();
    }));
    Response::new(stream)
}

pub(super) async fn gzip_every_shape(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut stream = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");

    let (tx, call) = client.client_hello(Request::new(()));
    assert!(tx.compress(), "StreamSender must gzip");
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
    assert!(tx.compress(), "bidi StreamSender must gzip");
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), "ada");
}

pub(super) async fn assert_server_gzip_every_shape(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert!(
        reply.compressed(),
        "server send_compressed plus client grpc-accept-encoding: gzip"
    );
    assert_eq!(
        reply.encoding(),
        Some("gzip"),
        "received unary must surface grpc-encoding"
    );
    assert_eq!(name_of(reply.get_ref()), "ada");

    let reply = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert_eq!(
        reply.encoding(),
        Some("gzip"),
        "received server-stream must surface grpc-encoding"
    );
    let mut stream = reply.into_inner();
    let framed = stream.next_framed().await.expect("frame").expect("message");
    assert!(
        framed.compressed,
        "Server::send_compressed must gzip identity StreamSender::send frames"
    );
    assert_eq!(name_of(&framed.message), "ada");

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert!(
        reply.compressed(),
        "client-stream unary reply must be gzipped"
    );
    assert_eq!(reply.encoding(), Some("gzip"));
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("bidi");
    assert_eq!(reply.encoding(), Some("gzip"), "bidi must surface gzip");
    let mut inbound = reply.into_inner();
    let framed = inbound
        .next_framed()
        .await
        .expect("frame")
        .expect("message");
    assert!(
        framed.compressed,
        "bidi send_compressed frames must be gzip"
    );
    assert_eq!(name_of(&framed.message), "ada");
}

pub(super) async fn assert_identity_encoding_every_shape(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert!(
        !reply.compressed(),
        "identity unary must not set Compressed-Flag"
    );
    assert!(
        reply.encoding().is_none(),
        "identity unary must not invent grpc-encoding"
    );
    assert_eq!(
        reply.gzip_level(),
        pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL,
        "received reply must not carry peer deflate effort"
    );
    assert!(
        !reply.compresses_outbound(),
        "received reply must not carry peer send_compressed overlay"
    );
    assert!(
        !reply.accepts_gzip(),
        "received reply must not carry peer grpc-accept-encoding"
    );
    assert!(
        reply.deadline().is_none(),
        "received reply must not carry peer deadline Instant"
    );
    assert!(
        reply.timeout().is_none(),
        "received reply must not carry peer timeout duration"
    );
    assert!(
        reply.limits().is_none(),
        "received reply must not carry peer encode cap"
    );
    assert!(
        reply.peer_timeout().is_none(),
        "received reply must not carry client grpc-timeout"
    );
    assert!(
        reply.rpc_timeout().is_none(),
        "received reply must not carry peer server overlay"
    );
    assert!(
        !reply.accepts_compressed(),
        "received reply must not carry peer inbound overlay"
    );
    assert!(
        reply.send_buffer_size().is_none(),
        "received reply must not carry peer send buffer"
    );
    assert_eq!(name_of(reply.get_ref()), "ada");

    let reply = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert!(
        reply.encoding().is_none(),
        "identity stream must not invent grpc-encoding"
    );
    assert_eq!(
        reply.gzip_level(),
        pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL,
        "received stream must not carry peer deflate effort"
    );
    assert!(
        !reply.compresses_outbound(),
        "received stream must not carry peer send_compressed overlay"
    );
    assert!(
        !reply.accepts_gzip(),
        "received stream must not carry peer grpc-accept-encoding"
    );
    assert!(
        reply.deadline().is_none(),
        "received stream must not carry peer deadline Instant"
    );
    assert!(
        reply.timeout().is_none(),
        "received stream must not carry peer timeout duration"
    );
    assert!(
        reply.limits().is_none(),
        "received stream must not carry peer encode cap"
    );
    assert!(
        reply.peer_timeout().is_none(),
        "received stream must not carry client grpc-timeout"
    );
    assert!(
        reply.rpc_timeout().is_none(),
        "received stream must not carry peer server overlay"
    );
    assert!(
        !reply.accepts_compressed(),
        "received stream must not carry peer inbound overlay"
    );
    assert!(
        reply.send_buffer_size().is_none(),
        "received stream must not carry peer send buffer"
    );
    let mut stream = reply.into_inner();
    let framed = stream.next_framed().await.expect("frame").expect("message");
    assert!(
        !framed.compressed,
        "default server must leave identity StreamSender::send uncompressed"
    );
    assert_eq!(name_of(&framed.message), "ada");

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert!(!reply.compressed());
    assert!(reply.encoding().is_none());
    assert_eq!(
        reply.gzip_level(),
        pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL,
        "received client-stream must not carry peer deflate effort"
    );
    assert!(
        !reply.compresses_outbound(),
        "received client-stream must not carry peer send_compressed overlay"
    );
    assert!(
        !reply.accepts_gzip(),
        "received client-stream must not carry peer grpc-accept-encoding"
    );
    assert!(
        reply.deadline().is_none(),
        "received client-stream must not carry peer deadline Instant"
    );
    assert!(
        reply.timeout().is_none(),
        "received client-stream must not carry peer timeout duration"
    );
    assert!(
        reply.limits().is_none(),
        "received client-stream must not carry peer encode cap"
    );
    assert!(
        reply.peer_timeout().is_none(),
        "received client-stream must not carry client grpc-timeout"
    );
    assert!(
        reply.rpc_timeout().is_none(),
        "received client-stream must not carry peer server overlay"
    );
    assert!(
        !reply.accepts_compressed(),
        "received client-stream must not carry peer inbound overlay"
    );
    assert!(
        reply.send_buffer_size().is_none(),
        "received client-stream must not carry peer send buffer"
    );
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("bidi");
    assert!(reply.encoding().is_none());
    assert_eq!(
        reply.gzip_level(),
        pbrs_grpc::DEFAULT_GZIP_COMPRESSION_LEVEL,
        "received bidi must not carry peer deflate effort"
    );
    assert!(
        !reply.compresses_outbound(),
        "received bidi must not carry peer send_compressed overlay"
    );
    assert!(
        !reply.accepts_gzip(),
        "received bidi must not carry peer grpc-accept-encoding"
    );
    assert!(
        reply.deadline().is_none(),
        "received bidi must not carry peer deadline Instant"
    );
    assert!(
        reply.timeout().is_none(),
        "received bidi must not carry peer timeout duration"
    );
    assert!(
        reply.limits().is_none(),
        "received bidi must not carry peer encode cap"
    );
    assert!(
        reply.peer_timeout().is_none(),
        "received bidi must not carry client grpc-timeout"
    );
    assert!(
        reply.rpc_timeout().is_none(),
        "received bidi must not carry peer server overlay"
    );
    assert!(
        !reply.accepts_compressed(),
        "received bidi must not carry peer inbound overlay"
    );
    assert!(
        reply.send_buffer_size().is_none(),
        "received bidi must not carry peer send buffer"
    );
    let mut inbound = reply.into_inner();
    let framed = inbound
        .next_framed()
        .await
        .expect("frame")
        .expect("message");
    assert!(!framed.compressed);
    assert_eq!(name_of(&framed.message), "ada");
}

pub(super) async fn assert_deadline_quickly<T>(call: Call<T>, max_elapsed: Duration) {
    assert_deadline_in(call, Duration::ZERO, max_elapsed).await;
}

pub(super) async fn assert_deadline_in<T>(
    call: Call<T>,
    min_elapsed: Duration,
    max_elapsed: Duration,
) {
    let started = Instant::now();
    let err = match call.await {
        Ok(_) => panic!("expected deadline"),
        Err(status) => status,
    };
    assert_eq!(err.code(), Code::DeadlineExceeded, "{err}");
    assert!(
        started.elapsed() >= min_elapsed,
        "deadline returned too fast: {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < max_elapsed,
        "deadline too slow: {:?}",
        started.elapsed()
    );
}

pub(super) async fn assert_deadline_quickly_on_every_shape(
    client: &GreeterClient,
    timeout: Option<Duration>,
    max_elapsed: Duration,
) {
    assert_deadline_quickly(
        client.say_hello(stamp_timeout(Request::new(req("ada")), timeout)),
        max_elapsed,
    )
    .await;
    assert_deadline_quickly(
        client.server_hello(stamp_timeout(Request::new(req("ada")), timeout)),
        max_elapsed,
    )
    .await;
    let (tx, call) = client.client_hello(stamp_timeout(Request::new(()), timeout));
    assert_deadline_quickly(call, max_elapsed).await;
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_timeout(Request::new(()), timeout));
    assert_deadline_quickly(call, max_elapsed).await;
    drop(tx);
}

pub(super) async fn assert_err_on_every_shape(client: &GreeterClient, want: Code) {
    let err = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), want, "{err}");
    let err = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), want, "{err}");
    let (tx, call) = client.client_hello(Request::new(()));
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), want, "{err}");
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), want, "{err}");
    drop(tx);
}

pub(super) async fn assert_err_on_test_every_shape(client: &TestServiceClient, want: Code) {
    let err = client
        .empty_call(Request::new(Empty::new()))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), want, "{err}");
    let err = client
        .streaming_output_call(Request::new(StreamingOutputCallRequest::new()))
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), want, "{err}");
    let (tx, call) = client.streaming_input_call(Request::new(()));
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), want, "{err}");
    drop(tx);
    let (tx, call) = client.full_duplex_call(Request::new(()));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), want, "{err}");
    drop(tx);
}

pub(super) async fn assert_test_blocked_every_shape(client: &TestServiceClient) {
    assert_interceptor_blocked(
        &client
            .empty_call(Request::new(Empty::new()))
            .await
            .expect_err("unary"),
    );
    match client
        .streaming_output_call(Request::new(StreamingOutputCallRequest::new()))
        .await
    {
        Err(err) => assert_interceptor_blocked(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_interceptor_blocked(&err),
            Ok(_) => panic!("server-stream interceptor reject must fail"),
        },
    }
    let (tx, call) = client.streaming_input_call(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.full_duplex_call(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("bidi"));
    drop(tx);
}

pub(super) async fn assert_reverser_err_every_shape(channel: &Channel, want: Code) {
    let err = channel
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), want, "{err}");
    let err = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("stressed")),
        )
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), want, "{err}");
    let (tx, call) = channel
        .client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), want, "{err}");
    drop(tx);
    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), want, "{err}");
    drop(tx);
}

pub(super) async fn assert_reverser_blocked_every_shape(channel: &Channel) {
    let err = channel
        .unary::<HelloRequest, HelloReply>("/demo.Reverser/Reverse", Request::new(req("stressed")))
        .await
        .expect_err("unary");
    assert_interceptor_blocked(&err);
    let err = channel
        .server_streaming::<HelloRequest, HelloReply>(
            "/demo.Reverser/Server",
            Request::new(req("stressed")),
        )
        .await
        .expect_err("server-stream");
    assert_interceptor_blocked(&err);
    let (tx, call) = channel
        .client_streaming::<HelloRequest, HelloReply>("/demo.Reverser/Client", Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) =
        channel.bidi::<HelloRequest, HelloReply>("/demo.Reverser/Bidi", Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("bidi"));
    drop(tx);
}

pub(super) async fn assert_opt_out_every_shape(client: &GreeterClient) {
    let err = client
        .say_hello(stamp_opt_out(Request::new(req("nope"))))
        .await
        .expect_err("unary");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let err = client
        .server_hello(stamp_opt_out(Request::new(req("nope"))))
        .await
        .expect_err("server-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    let (tx, call) = client.client_hello(stamp_opt_out(Request::new(())));
    let err = call.await.expect_err("client-stream");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(tx);
    let (tx, call) = client.stream_hello(stamp_opt_out(Request::new(())));
    let err = call.await.expect_err("bidi");
    assert_eq!(err.code(), Code::Unavailable, "{err}");
    drop(tx);
}

pub(super) async fn assert_test_client_encode_cap(client: &TestServiceClient) {
    let mut unary = SimpleRequest::new();
    unary.set_payload(fat_test_payload());
    let err = client
        .unary_call(Request::new(unary))
        .await
        .expect_err("unary encode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");

    let mut out = StreamingOutputCallRequest::new();
    out.set_payload(fat_test_payload());
    match client.streaming_output_call(Request::new(out)).await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(_) => panic!("server-stream TestService client encode cap must fail before headers"),
    }

    let mut input = StreamingInputCallRequest::new();
    input.set_payload(fat_test_payload());
    let (tx, call) = client.streaming_input_call(Request::new(()));
    let err = tx.send(input).await.expect_err("client-stream send");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(call);

    let mut bidi = StreamingOutputCallRequest::new();
    bidi.set_payload(fat_test_payload());
    let (tx, call) = client.full_duplex_call(Request::new(()));
    let err = tx.send(bidi).await.expect_err("bidi send");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
    drop(call);
}

pub(super) async fn assert_test_client_decode_cap(client: &TestServiceClient) {
    // EmptyCall / StreamingInputCall replies stay under 16 bytes.
    let err = client
        .unary_call(Request::new(fat_test_response()))
        .await
        .expect_err("unary decode");
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");

    match client
        .streaming_output_call(Request::new(fat_test_output_plan()))
        .await
    {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("server-stream TestService client decode cap must fail"),
        },
    }

    let (tx, call) = client.full_duplex_call(Request::new(()));
    tx.send(fat_test_output_plan()).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_eq!(err.code(), Code::ResourceExhausted, "{err}"),
            Ok(_) => panic!("bidi TestService client decode cap must fail"),
        },
    }
}

pub(super) fn encode_message_limits() -> MessageLimits {
    MessageLimits::new().with_max_encoding(16)
}

pub(super) fn decode_message_limits() -> MessageLimits {
    MessageLimits::new().with_max_decoding(16)
}

pub(super) fn dial_encode_limits() -> ChannelConfig {
    ChannelConfig::new().message_limits(encode_message_limits())
}

pub(super) fn dial_decode_limits() -> ChannelConfig {
    ChannelConfig::new().message_limits(decode_message_limits())
}

pub(super) fn flood_hello() -> Request<HelloRequest> {
    let mut request = Request::new(req("ada"));
    request
        .metadata_mut()
        .insert("x-flood", "v".repeat(4096))
        .expect("meta");
    request
}

pub(super) async fn assert_header_flood_then_echo(flood: GreeterClient, healthy: GreeterClient) {
    let _ = tokio::time::timeout(Duration::from_secs(2), flood.say_hello(flood_hello())).await;
    echo_every_shape(&healthy, None).await;
}

pub(super) fn echo_uncapped() -> GreeterServer<Echo> {
    GreeterServer::new(Echo)
}
