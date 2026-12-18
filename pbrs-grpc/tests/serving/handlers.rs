use super::*;

/// A handler slow enough that the drain has to wait for it.
pub(super) struct Slow;

impl Slow {
    pub(super) async fn hang(&self) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

impl pbrs_grpc::Greeter for Slow {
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
        Ok(Response::new(common::reply("ok")))
    }

    async fn server_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        self.hang().await;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }

    async fn stream_hello(
        &self,
        _request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        self.hang().await;
        Ok(Response::new(pbrs_grpc::Streaming::empty()))
    }
}

/// Four Slow RPCs that have entered the 200 ms hang, one per call shape.
pub(super) struct SlowInFlight {
    pub(super) unary: Call<Response<HelloReply>>,
    pub(super) server: Call<Response<pbrs_grpc::Streaming<HelloReply>>>,
    pub(super) client_tx: pbrs_grpc::StreamSender<HelloRequest>,
    pub(super) client_call: Call<Response<HelloReply>>,
    pub(super) bidi_tx: pbrs_grpc::StreamSender<HelloRequest>,
    pub(super) bidi_call: Call<Response<pbrs_grpc::Streaming<HelloReply>>>,
}

/// First poll starts each RPC. Park until Slow's hang is running on every shape.
pub(super) async fn start_slow_in_flight(client: &GreeterClient) -> SlowInFlight {
    let mut unary = client.say_hello(Request::new(req("ada")));
    let mut server = client.server_hello(Request::new(req("ada")));
    let (client_tx, mut client_call) = client.client_hello(Request::new(()));
    let (bidi_tx, mut bidi_call) = client.stream_hello(Request::new(()));
    tokio::select! {
        biased;
        result = &mut unary => panic!("Slow unary returned before park: {result:?}"),
        result = &mut server => panic!("Slow server-stream returned before park: {result:?}"),
        result = &mut client_call => panic!("Slow client-stream returned before park: {result:?}"),
        result = &mut bidi_call => panic!("Slow bidi returned before park: {result:?}"),
        () = tokio::time::sleep(Duration::from_millis(30)) => {}
    }
    SlowInFlight {
        unary,
        server,
        client_tx,
        client_call,
        bidi_tx,
        bidi_call,
    }
}

pub(super) async fn finish_slow_in_flight(flight: SlowInFlight) {
    let SlowInFlight {
        unary,
        server,
        client_tx,
        client_call,
        bidi_tx,
        bidi_call,
    } = flight;
    let reply = tokio::time::timeout(Duration::from_secs(5), unary)
        .await
        .expect("in-flight unary hung")
        .expect("in-flight unary must complete");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let mut stream = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("in-flight server-stream hung")
        .expect("in-flight server-stream must complete")
        .into_inner();
    assert!(
        stream.message().await.expect("end").is_none(),
        "Slow server-stream is empty after the hang"
    );

    let reply = tokio::time::timeout(Duration::from_secs(5), client_call)
        .await
        .expect("in-flight client-stream hung")
        .expect("in-flight client-stream must complete");
    assert_eq!(name_of(reply.get_ref()), "ok");
    drop(client_tx);

    let mut inbound = tokio::time::timeout(Duration::from_secs(5), bidi_call)
        .await
        .expect("in-flight bidi hung")
        .expect("in-flight bidi must complete")
        .into_inner();
    drop(bidi_tx);
    assert!(
        inbound.message().await.expect("end").is_none(),
        "Slow bidi is empty after the hang"
    );
}

#[derive(Default)]
pub(super) struct FixtureHandlerProbe {
    pub(super) admitted: AtomicUsize,
    pub(super) dropped: AtomicUsize,
    pub(super) polled: AtomicUsize,
    pub(super) waker: atomic_waker::AtomicWaker,
}

pub(super) struct FixtureHandlerGuard<'a>(pub(super) &'a FixtureHandlerProbe);

impl FixtureHandlerProbe {
    pub(super) fn enter(&self) -> FixtureHandlerGuard<'_> {
        self.admitted.fetch_add(1, Ordering::Relaxed);
        FixtureHandlerGuard(self)
    }

    pub(super) async fn track<F: std::future::Future>(&self, future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        std::future::poll_fn(|cx| {
            self.waker.register(cx.waker());
            let result = future.as_mut().poll(cx);
            self.polled.fetch_add(1, Ordering::Relaxed);
            result
        })
        .await
    }
}

impl Drop for FixtureHandlerGuard<'_> {
    fn drop(&mut self) {
        self.0.dropped.fetch_add(1, Ordering::Relaxed);
        // Release the retained task waker after take has released its internal
        // registration state, avoiding a probe/task retention cycle.
        drop(self.0.waker.take());
    }
}

pub(super) struct ProbedFixtureGreeter<G> {
    pub(super) inner: G,
    pub(super) probe: Arc<FixtureHandlerProbe>,
}

impl<G: Greeter> Greeter for ProbedFixtureGreeter<G> {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let _guard = self.probe.enter();
        self.probe.track(self.inner.say_hello(request)).await
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let _guard = self.probe.enter();
        self.probe.track(self.inner.client_hello(request)).await
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let _guard = self.probe.enter();
        self.probe.track(self.inner.server_hello(request)).await
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let _guard = self.probe.enter();
        self.probe.track(self.inner.stream_hello(request)).await
    }
}

// Keep real socket/TLS I/O runnable without automatically advancing a paused
// Tokio clock to the next deadline. The independent wall guard detects stalls.
pub(super) async fn drive_frozen_fixture<F: std::future::Future>(
    future: F,
    label: &str,
) -> F::Output {
    let wall_deadline = Instant::now() + Duration::from_secs(5);
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|cx| {
        assert!(Instant::now() < wall_deadline, "fixture stalled: {label}");
        cx.waker().wake_by_ref();
        future.as_mut().poll(cx)
    })
    .await
}

pub(super) async fn await_fixture_admission<F: std::future::Future>(
    mut future: std::pin::Pin<&mut F>,
    probe: &FixtureHandlerProbe,
    expected: usize,
) {
    drive_frozen_fixture(
        std::future::poll_fn(|cx| {
            assert!(
                future.as_mut().poll(cx).is_pending(),
                "call completed before controlled handler admission"
            );
            if probe.admitted.load(Ordering::Relaxed) >= expected {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        "handler admission",
    )
    .await;
}

pub(super) async fn assert_fixture_pending<F: std::future::Future>(
    mut future: std::pin::Pin<&mut F>,
) {
    std::future::poll_fn(|cx| {
        assert!(
            future.as_mut().poll(cx).is_pending(),
            "call completed before the controlled boundary"
        );
        std::task::Poll::Ready(())
    })
    .await;
}

pub(super) async fn await_fixture_repoll(probe: &FixtureHandlerProbe, expected: usize) {
    let previous_polls = probe.polled.load(Ordering::Relaxed);
    probe.waker.wake();
    drive_frozen_fixture(
        std::future::poll_fn(|_| {
            if probe.polled.load(Ordering::Relaxed) > previous_polls
                || probe.dropped.load(Ordering::Relaxed) >= expected
            {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        "handler poll before configured deadline",
    )
    .await;
}

#[cfg(unix)]
pub(super) async fn await_fixture_unix_listener(path: &std::path::Path) {
    drive_frozen_fixture(
        std::future::poll_fn(|_| {
            if path.exists() {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        "Unix listener readiness",
    )
    .await;
}

pub(super) async fn await_fixture_drop(probe: &FixtureHandlerProbe, expected: usize) {
    drive_frozen_fixture(
        std::future::poll_fn(|_| {
            if probe.dropped.load(Ordering::Relaxed) >= expected {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        }),
        "handler destruction",
    )
    .await;
}

pub(super) fn test_message_limits() -> MessageLimits {
    MessageLimits::new()
        .with_max_decoding(16)
        .with_max_encoding(32)
}

pub(super) fn interceptor_blocked() -> Status {
    let mut info = pbrs_grpc::pb::ErrorInfo::new();
    info.set_reason("BLOCKED");
    info.set_domain("example.com");
    Status::with_error_details(
        Code::FailedPrecondition,
        "blocked locally",
        [pbrs_grpc::pb::Any::pack(&info).expect("pack")],
    )
    .expect("details")
}

pub(super) fn interceptor_blocked_from_error_details() -> Status {
    let details = pbrs_grpc::pb::ErrorDetails {
        error_info: Some(pbrs_grpc::pb::ErrorInfo::with_reason(
            "BLOCKED",
            "example.com",
        )),
        ..pbrs_grpc::pb::ErrorDetails::default()
    };
    Status::from_error_details(Code::FailedPrecondition, "blocked locally", &details)
        .expect("details")
}

pub(super) fn assert_interceptor_blocked(err: &Status) {
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    assert_eq!(err.message(), "blocked locally");
    let info = err
        .rpc()
        .expect("google.rpc.Status")
        .details()
        .get(0)
        .expect("one Any")
        .unpack::<pbrs_grpc::pb::ErrorInfo>()
        .expect("ErrorInfo");
    assert_eq!(info.reason().to_str().unwrap_or(""), "BLOCKED");
    assert_eq!(info.domain().to_str().unwrap_or(""), "example.com");
    let unpacked = err
        .error_details()
        .expect("ErrorDetails")
        .error_info
        .expect("ErrorInfo");
    assert_eq!(unpacked.reason().to_str().unwrap_or(""), "BLOCKED");
    assert_eq!(unpacked.domain().to_str().unwrap_or(""), "example.com");
}

pub(super) async fn assert_greeter_blocked_every_shape(client: &GreeterClient) {
    assert_interceptor_blocked(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    match client.server_hello(Request::new(req("ada"))).await {
        Err(err) => assert_interceptor_blocked(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_interceptor_blocked(&err),
            Ok(_) => panic!("server-stream interceptor reject must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("bidi"));
    drop(tx);
}

pub(super) struct FailGreeter;

impl Greeter for FailGreeter {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Err(interceptor_blocked())
    }

    async fn client_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Err(interceptor_blocked())
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(interceptor_blocked())
    }

    async fn stream_hello(
        &self,
        _: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        Err(interceptor_blocked())
    }
}

pub(super) fn typed_after_headers_status() -> Status {
    let mut info = pbrs_grpc::pb::ErrorInfo::new();
    info.set_reason("API_DISABLED");
    info.set_domain("example.com");
    let mut status = Status::with_error_details(
        Code::FailedPrecondition,
        "api disabled",
        [pbrs_grpc::pb::Any::pack(&info).expect("pack")],
    )
    .expect("encode");
    status
        .metadata_mut()
        .insert("x-retry-after", "30")
        .expect("md");
    status
}

pub(super) fn typed_after_headers_from_error_details() -> Status {
    let details = pbrs_grpc::pb::ErrorDetails {
        error_info: Some(pbrs_grpc::pb::ErrorInfo::with_reason(
            "API_DISABLED",
            "example.com",
        )),
        ..pbrs_grpc::pb::ErrorDetails::default()
    };
    let mut status = Status::from_error_details(Code::FailedPrecondition, "api disabled", &details)
        .expect("encode");
    status
        .metadata_mut()
        .insert("x-retry-after", "30")
        .expect("md");
    status
}

pub(super) fn assert_typed_after_headers(err: &Status) {
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    assert_eq!(err.message(), "api disabled");
    let info = err
        .rpc()
        .expect("google.rpc.Status")
        .details()
        .get(0)
        .expect("one Any")
        .unpack::<pbrs_grpc::pb::ErrorInfo>()
        .expect("ErrorInfo");
    assert_eq!(info.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(info.domain().to_str().unwrap_or(""), "example.com");
    let unpacked = err
        .error_details()
        .expect("ErrorDetails")
        .error_info
        .expect("ErrorInfo");
    assert_eq!(unpacked.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(unpacked.domain().to_str().unwrap_or(""), "example.com");
    assert_eq!(err.metadata().get("x-retry-after"), Some("30"));
    assert!(err.metadata().get_bin("grpc-status-details-bin").is_none());
}

pub(super) fn fail_after_one() -> pbrs_grpc::Streaming<HelloReply> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        let mut reply = HelloReply::new();
        reply.set_message("ada");
        tx.send(reply).await.ok();
        tx.fail(typed_after_headers_status()).await;
    }));
    stream
}

pub(super) fn fail_after_one_from_error_details() -> pbrs_grpc::Streaming<HelloReply> {
    let (tx, stream) = pbrs_grpc::Streaming::channel(1);
    drop(tokio::spawn(async move {
        let mut reply = HelloReply::new();
        reply.set_message("ada");
        tx.send(reply).await.ok();
        tx.fail(typed_after_headers_from_error_details()).await;
    }));
    stream
}

pub(super) fn stamp_outgoing_context(call: &mut Outgoing<'_>) -> Result<(), Status> {
    let path = call.path();
    call.metadata_mut().insert("x-path", path)?;
    let service = call.service();
    call.metadata_mut().set("x-service", service)?;
    let method = call.method();
    call.metadata_mut().set("x-method", method)?;
    let authority = call.authority();
    call.metadata_mut().insert("x-authority", authority)?;
    let scheme = call.scheme();
    call.metadata_mut().set("x-scheme", scheme)?;
    Ok(())
}

pub(super) fn require_stamped_context(rpc: &mut Rpc) -> Result<(), Status> {
    if rpc.metadata().get("x-path") != Some(rpc.path()) {
        return Err(Status::invalid_argument(format!(
            "x-path {:?} path {}",
            rpc.metadata().get("x-path"),
            rpc.path()
        )));
    }
    if rpc.metadata().get("x-service") != Some(rpc.service()) {
        return Err(Status::invalid_argument(format!(
            "x-service {:?} service {}",
            rpc.metadata().get("x-service"),
            rpc.service()
        )));
    }
    if rpc.metadata().get("x-method") != Some(rpc.method()) {
        return Err(Status::invalid_argument(format!(
            "x-method {:?} method {}",
            rpc.metadata().get("x-method"),
            rpc.method()
        )));
    }
    if rpc.metadata().get("x-authority") != rpc.authority() {
        return Err(Status::invalid_argument(format!(
            "x-authority {:?} authority {:?}",
            rpc.metadata().get("x-authority"),
            rpc.authority()
        )));
    }
    if rpc.metadata().get("x-scheme") != rpc.scheme() {
        return Err(Status::invalid_argument(format!(
            "x-scheme {:?} scheme {:?}",
            rpc.metadata().get("x-scheme"),
            rpc.scheme()
        )));
    }
    Ok(())
}

pub(super) fn interceptor_set_timeout_5s(rpc: &mut Rpc) -> Result<(), Status> {
    rpc.set_timeout(Duration::from_secs(5));
    Ok(())
}

pub(super) fn assert_api_disabled(err: &Status) {
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    assert_eq!(err.message(), "api disabled");
    let info = err
        .rpc()
        .expect("google.rpc.Status")
        .details()
        .get(0)
        .expect("one Any")
        .unpack::<pbrs_grpc::pb::ErrorInfo>()
        .expect("ErrorInfo");
    assert_eq!(info.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(info.domain().to_str().unwrap_or(""), "example.com");
    let details = err.error_details().expect("ErrorDetails");
    let unpacked = details.error_info.expect("ErrorInfo");
    assert_eq!(unpacked.reason().to_str().unwrap_or(""), "API_DISABLED");
    assert_eq!(unpacked.domain().to_str().unwrap_or(""), "example.com");
}

pub(super) fn require_kernel_user_agent(rpc: &mut Rpc) -> Result<(), Status> {
    let ua = rpc.metadata().get("user-agent").unwrap_or("");
    if !ua.starts_with("pbrs-grpc/") {
        return Err(Status::invalid_argument(format!("user-agent {ua:?}")));
    }
    Ok(())
}

pub(super) async fn assert_kernel_user_agent(ch: Channel) {
    echo_every_shape(&GreeterClient::new(ch), None).await;
}

/// Refuses a request that was not gzipped.
pub(super) struct GzipProbe;

pub(super) fn require_gzip_unary(request: Request<HelloRequest>) -> Result<HelloRequest, Status> {
    if !request.compressed() {
        return Err(Status::invalid_argument("expected gzip"));
    }
    let encoding = request.encoding().map(str::to_owned);
    let (msg, parts) = request.into_message_and_parts();
    if !parts.compressed() {
        return Err(Status::internal("parts dropped Compressed-Flag"));
    }
    if encoding.as_deref() != Some("gzip") || parts.encoding() != Some("gzip") {
        return Err(Status::internal(format!(
            "gzip encoding {:?} parts {:?}",
            encoding,
            parts.encoding()
        )));
    }
    Ok(msg)
}

pub(super) async fn require_gzip_inbound(
    request: Request<pbrs_grpc::Streaming<HelloRequest>>,
) -> Result<HelloReply, Status> {
    if request.compressed() {
        return Err(Status::internal(
            "streaming Request.compressed is the unary first-frame flag",
        ));
    }
    if request.encoding() != Some("gzip") {
        return Err(Status::invalid_argument("expected gzip"));
    }
    let mut stream = request.into_inner();
    let framed = stream
        .next_framed()
        .await?
        .ok_or_else(|| Status::internal("empty gzip stream"))?;
    if !framed.compressed {
        return Err(Status::internal(
            "gzip frame missing per-message Compressed-Flag",
        ));
    }
    Ok(common::reply(common::name_of_request(&framed.message)))
}

impl pbrs_grpc::Greeter for GzipProbe {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = require_gzip_unary(request)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Ok(Response::new(require_gzip_inbound(request).await?))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let msg = require_gzip_unary(request)?;
        let name = common::name_of_request(&msg);
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(common::reply(name)).await.ok();
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let reply = require_gzip_inbound(request).await?;
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(reply).await.ok();
        }));
        Ok(Response::new(stream))
    }
}

pub(super) struct SeesGzip;

pub(super) fn sees_gzip_unary(request: Request<HelloRequest>) -> Result<HelloRequest, Status> {
    if !request.accepts_gzip() {
        return Err(Status::internal("kernel client advertises gzip"));
    }
    if request.compresses_outbound() {
        return Err(Status::internal("default server does not gzip"));
    }
    if !request.accepts_compressed() {
        return Err(Status::internal("default server inflates gzip"));
    }
    let encoding = request.encoding().map(str::to_owned);
    let compressed = request.compressed();
    let (msg, parts) = request.into_message_and_parts();
    if !parts.accepts_gzip() {
        return Err(Status::internal("parts dropped accepts_gzip"));
    }
    if parts.compresses_outbound() {
        return Err(Status::internal("parts invented compresses_outbound"));
    }
    if !parts.accepts_compressed() {
        return Err(Status::internal("parts dropped accepts_compressed"));
    }
    if parts.encoding() != encoding.as_deref() {
        return Err(Status::internal(format!(
            "parts encoding {:?}",
            parts.encoding()
        )));
    }
    if parts.compressed() != compressed {
        return Err(Status::internal("parts dropped Compressed-Flag"));
    }
    match (encoding.as_deref(), compressed) {
        (None, false) | (Some("gzip"), true) => {}
        other => {
            return Err(Status::internal(format!("unary gzip facts {other:?}")));
        }
    }
    Ok(msg)
}

pub(super) async fn sees_gzip_inbound(
    request: Request<pbrs_grpc::Streaming<HelloRequest>>,
) -> Result<HelloReply, Status> {
    if request.compressed() {
        return Err(Status::internal(
            "streaming Request.compressed is the unary first-frame flag",
        ));
    }
    if !request.accepts_gzip() {
        return Err(Status::internal("kernel client advertises gzip"));
    }
    if request.compresses_outbound() {
        return Err(Status::internal("default server does not gzip"));
    }
    if !request.accepts_compressed() {
        return Err(Status::internal("default server inflates gzip"));
    }
    let encoding = request.encoding().map(str::to_owned);
    let mut stream = request.into_inner();
    match encoding.as_deref() {
        None => {
            if let Some(framed) = stream.next_framed().await? {
                if framed.compressed {
                    return Err(Status::internal("identity frame was gzipped"));
                }
            }
        }
        Some("gzip") => {
            let framed = stream
                .next_framed()
                .await?
                .ok_or_else(|| Status::internal("empty gzip stream"))?;
            if !framed.compressed {
                return Err(Status::internal(
                    "gzip frame missing per-message Compressed-Flag",
                ));
            }
        }
        other => {
            return Err(Status::internal(format!("stream encoding {other:?}")));
        }
    }
    let mut reply = HelloReply::new();
    reply.set_message("gzip");
    Ok(reply)
}

impl pbrs_grpc::Greeter for SeesGzip {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let msg = sees_gzip_unary(request)?;
        Ok(Response::new(common::reply(common::name_of_request(&msg))))
    }

    async fn client_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        Ok(Response::new(sees_gzip_inbound(request).await?))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let msg = sees_gzip_unary(request)?;
        let name = common::name_of_request(&msg);
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(common::reply(name)).await.ok();
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<pbrs_grpc::Streaming<HelloRequest>>,
    ) -> Result<Response<pbrs_grpc::Streaming<HelloReply>>, Status> {
        let reply = sees_gzip_inbound(request).await?;
        let (tx, stream) = pbrs_grpc::Streaming::channel(1);
        drop(tokio::spawn(async move {
            tx.send(reply).await.ok();
        }));
        Ok(Response::new(stream))
    }
}
