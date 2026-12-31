//! Retry commitment boundaries and execution counting tests.
//!
//! Pinned reference: gRFC A6 (Client-side retry support in gRPC) at
//! grpc/proposal@6342be729b96478a2897ceb208a8cddcd832a17b (see docs/plan/README.md).
//!
//! Retry safety verification for RT-02:
//! - Scenario A: failure before headers (connection refused / failed connect / REFUSED_STREAM)
//!   -> verify transparent retry is safe and works (execution counter = 1).
//! - Scenario B: server receives request, increments counter, connection drops before response headers
//!   -> assert post-dispatch connection drops DO NOT transparently retry (counter stays 1).
//! - Scenario C: response headers committed
//!   -> assert no retry on subsequent stream error (counter = 1).

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use bytes::Bytes;
use common::{name_of, name_of_request, reply, req, reserve_loopback, serve, serve_on};
use http::header::CONTENT_TYPE;
use http::{HeaderValue, StatusCode};
use pbrs::{Parse, Serialize};
use pbrs_grpc::hello::{Greeter, GreeterClient, HelloReply, HelloRequest};
use pbrs_grpc::timeout::parse_timeout;
use pbrs_grpc::{
    Channel, ChannelConfig, Code, Request, Response, ServerConfig, Status, Streaming, codec,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};

/// Observe a complete response HEADERS frame accepted by the TCP socket.
/// Merely queueing HEADERS before send_reset can discard them inside h2.
struct HeaderWriteWitness {
    socket: TcpStream,
    pending: Vec<u8>,
    written: Option<tokio::sync::oneshot::Sender<()>>,
    reset_written: Option<tokio::sync::oneshot::Sender<()>>,
}

impl HeaderWriteWitness {
    fn new(socket: TcpStream) -> (Self, tokio::sync::oneshot::Receiver<()>) {
        let (written, received) = tokio::sync::oneshot::channel();
        (
            Self {
                socket,
                pending: Vec::new(),
                written: Some(written),
                reset_written: None,
            },
            received,
        )
    }

    fn with_reset(
        socket: TcpStream,
    ) -> (
        Self,
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Receiver<()>,
    ) {
        let (mut witness, headers) = Self::new(socket);
        let (reset, reset_received) = tokio::sync::oneshot::channel();
        witness.reset_written = Some(reset);
        (witness, headers, reset_received)
    }

    fn record(&mut self, bytes: &[u8]) {
        if self.written.is_none() && self.reset_written.is_none() {
            return;
        }
        self.pending.extend_from_slice(bytes);
        while self.pending.len() >= 9 {
            let length = (usize::from(self.pending[0]) << 16)
                | (usize::from(self.pending[1]) << 8)
                | usize::from(self.pending[2]);
            if self.pending.len() < 9 + length {
                break;
            }
            let stream = u32::from_be_bytes(self.pending[5..9].try_into().unwrap()) & 0x7fff_ffff;
            if self.pending[3] == 1 && self.pending[4] & 4 != 0 && stream == 1 {
                if let Some(written) = self.written.take() {
                    written.send(()).unwrap();
                }
            }
            if self.pending[3] == 3 && stream == 1 {
                if let Some(written) = self.reset_written.take() {
                    written.send(()).unwrap();
                }
            }
            if self.written.is_none() && self.reset_written.is_none() {
                self.pending.clear();
                return;
            }
            self.pending.drain(..9 + length);
        }
        assert!(self.pending.len() < 64 * 1024, "unexpected peer frame size");
    }
}

impl AsyncRead for HeaderWriteWitness {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.socket).poll_read(cx, buf)
    }
}

impl AsyncWrite for HeaderWriteWitness {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        bytes: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let result = std::pin::Pin::new(&mut self.socket).poll_write(cx, bytes);
        if let std::task::Poll::Ready(Ok(count)) = result {
            self.record(&bytes[..count]);
        }
        result
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.socket).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

/// Greeter implementation that tracks invocations with an atomic counter.
struct CountingGreeter {
    executions: Arc<AtomicUsize>,
}

impl CountingGreeter {
    fn new(executions: Arc<AtomicUsize>) -> Self {
        Self { executions }
    }
}

impl Greeter for CountingGreeter {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(reply(name_of_request(request.get_ref()))))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        self.executions.fetch_add(1, Ordering::SeqCst);
        let name = name_of_request(request.get_ref());
        let (tx, stream) = Streaming::channel(4);
        drop(tokio::spawn(async move {
            let _ = tx.send(reply(name)).await;
        }));
        Ok(Response::new(stream))
    }
}

#[derive(Clone, Copy)]
enum EarlyResetControl {
    Peer,
    CallerCancel,
    Deadline,
}

async fn queued_http_error_then_cancel_reset(
    server_stream: bool,
    grpc_status: Option<&'static str>,
    control: EarlyResetControl,
) -> Status {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("address");
    let (settings_tx, settings_rx) = tokio::sync::oneshot::channel();
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    let (proceed_tx, proceed_rx) = tokio::sync::oneshot::channel();
    let (reset_tx, reset_rx) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let (socket, headers_written, reset_written) = HeaderWriteWitness::with_reset(socket);
        let mut conn = h2::server::Builder::new()
            .initial_window_size(0)
            .handshake::<_, Bytes>(socket)
            .await
            .expect("handshake");
        let mut ping = conn.ping_pong().expect("PING handle");
        tokio::select! {
            result = ping.ping(h2::Ping::opaque()) => {
                result.expect("SETTINGS acknowledgement");
            }
            incoming = conn.accept() => panic!("request before SETTINGS: {incoming:?}"),
        }
        settings_tx.send(()).expect("SETTINGS barrier");
        let (request, mut respond) = conn
            .accept()
            .await
            .expect("request")
            .expect("request headers");
        accepted_tx.send(()).expect("request barrier");
        proceed_rx.await.expect("release peer");
        let mut response = http::Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header(CONTENT_TYPE, "application/grpc")
            .header("x-terminal", "kept");
        if let Some(status) = grpc_status {
            response = response.header("grpc-status", status);
        }
        let mut send = respond
            .send_response(response.body(()).expect("response"), false)
            .expect("response headers");
        tokio::time::timeout(Duration::from_secs(3), async {
            tokio::select! {
                result = headers_written => result.expect("HEADERS write witness"),
                incoming = conn.accept() => panic!("unexpected request: {incoming:?}"),
            }
            tokio::select! {
                result = ping.ping(h2::Ping::opaque()) => {
                    result.expect("HEADERS acknowledgement");
                }
                incoming = conn.accept() => panic!("unexpected request: {incoming:?}"),
            }
            send.send_reset(h2::Reason::CANCEL);
            tokio::select! {
                result = reset_written => result.expect("reset write witness"),
                incoming = conn.accept() => panic!("unexpected request: {incoming:?}"),
            }
            tokio::select! {
                result = ping.ping(h2::Ping::opaque()) => {
                    result.expect("reset acknowledgement");
                }
                incoming = conn.accept() => panic!("unexpected request: {incoming:?}"),
            }
        })
        .await
        .expect("peer response and reset must be processed");
        reset_tx.send(()).expect("reset barrier");
        let held = (request, respond, send);
        if let Some(Ok(_)) = conn.accept().await {
            panic!("unexpected second request");
        }
        drop(held);
    });
    let _guard = common::ServerGuard(peer);
    let channel = Channel::connect_with(
        addr,
        ChannelConfig::new()
            .connections(1)
            .max_send_buffer_size(1024),
    )
    .await
    .expect("connect")
    .byte_budget(128 * 1024);
    tokio::time::timeout(Duration::from_secs(3), settings_rx)
        .await
        .expect("SETTINGS barrier timed out")
        .expect("SETTINGS barrier failed");
    let client = GreeterClient::new(channel);
    let mut request = Request::new(req(&"x".repeat(32 * 1024)));
    request.set_timeout(Duration::from_secs(5));
    type SingleCall =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), Status>> + Send>>;
    let (handle, mut call): (_, SingleCall) = if server_stream {
        let call = client.server_hello(request);
        let handle = call.handle();
        (handle, Box::pin(async move { call.await.map(|_| ()) }))
    } else {
        let call = client.say_hello(request);
        let handle = call.handle();
        (handle, Box::pin(async move { call.await.map(|_| ()) }))
    };
    tokio::time::timeout(Duration::from_secs(3), async {
        tokio::select! {
            accepted = accepted_rx => accepted.expect("request accepted"),
            result = &mut call => panic!("call finished before response: {result:?}"),
        }
    })
    .await
    .expect("request stalled before headers");
    let accepted_at = tokio::time::Instant::now();
    proceed_tx.send(()).expect("release peer");
    // Do not poll the call while the peer delivers both frames. On the next
    // call poll, send and response are ready together and send is polled first.
    tokio::time::timeout(Duration::from_secs(3), reset_rx)
        .await
        .expect("reset barrier timed out")
        .expect("reset barrier failed");
    match control {
        EarlyResetControl::Peer => {}
        EarlyResetControl::CallerCancel => handle.cancel(),
        EarlyResetControl::Deadline => {
            tokio::time::sleep_until(accepted_at + Duration::from_millis(5100)).await;
        }
    }
    tokio::time::timeout(Duration::from_secs(5), &mut call)
        .await
        .expect("response timed out")
        .expect_err("an incomplete upload cannot succeed")
}

#[tokio::test]
async fn queued_http_error_survives_cancel_reset_during_upload() {
    for server_stream in [false, true] {
        for (grpc_status, expected) in [
            (None, Code::Unavailable),
            (Some("8"), Code::ResourceExhausted),
            // An initial OK cannot complete the blocked upload. The
            // transport retains the peer's RST_STREAM(CANCEL) instead.
            (Some("0"), Code::Cancelled),
        ] {
            let status = queued_http_error_then_cancel_reset(
                server_stream,
                grpc_status,
                EarlyResetControl::Peer,
            )
            .await;
            assert_eq!(
                status.code(),
                expected,
                "server_stream={server_stream}, grpc_status={grpc_status:?}"
            );
            if grpc_status == Some("0") {
                assert!(std::error::Error::source(&status).is_some());
            } else {
                assert_eq!(status.metadata().get("x-terminal"), Some("kept"));
            }
        }
        let cancelled = queued_http_error_then_cancel_reset(
            server_stream,
            Some("8"),
            EarlyResetControl::CallerCancel,
        )
        .await;
        assert_eq!(cancelled.code(), Code::Cancelled);
        assert!(std::error::Error::source(&cancelled).is_none());
        let expired = queued_http_error_then_cancel_reset(
            server_stream,
            Some("8"),
            EarlyResetControl::Deadline,
        )
        .await;
        assert_eq!(expired.code(), Code::DeadlineExceeded);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trailers_only_rejection_survives_early_request_body_reset() {
    for shape in ["unary", "server_stream"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept connection");
            let mut conn = h2::server::handshake(socket).await.expect("handshake");
            let (request, mut respond) = conn
                .accept()
                .await
                .expect("request")
                .expect("valid request");
            let response = http::Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/grpc")
                .header("grpc-status", "8")
                .header("grpc-message", "too%20many%20concurrent%20RPCs")
                .body(())
                .expect("trailers-only response");
            respond.send_response(response, true).expect("reject");
            drop(respond);
            drop(request);
            while let Some(Ok(_)) = conn.accept().await {}
        });

        let channel = Channel::connect_with(
            addr,
            ChannelConfig::new()
                .connections(1)
                .max_send_buffer_size(1024),
        )
        .await
        .expect("connect");
        let client = GreeterClient::new(channel.byte_budget(256 * 1024));
        let mut request = Request::new(req(&"x".repeat(128 * 1024)));
        request.set_timeout(Duration::from_secs(3));
        let result = if shape == "unary" {
            tokio::time::timeout(Duration::from_secs(5), client.say_hello(request))
                .await
                .expect("unary rejection timed out")
                .map(|_| ())
        } else {
            tokio::time::timeout(Duration::from_secs(5), client.server_hello(request))
                .await
                .expect("server-stream rejection timed out")
                .map(|_| ())
        };
        let status = result.expect_err("server refused the RPC");
        assert_eq!(
            status.code(),
            Code::ResourceExhausted,
            "{shape}: server status lost to an HTTP/2 send failure: {status}"
        );
        assert_eq!(status.message(), "too many concurrent RPCs");
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_send_window_stall_obeys_deadline_for_both_single_request_shapes() {
    for shape in ["unary", "server_stream"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept connection");
            let mut conn = h2::server::handshake(socket).await.expect("handshake");
            let (request, _respond) = conn
                .accept()
                .await
                .expect("request")
                .expect("valid request");
            let _body = request.into_body();
            while let Some(Ok(_)) = conn.accept().await {}
        });
        let channel = Channel::connect_with(
            addr,
            ChannelConfig::new()
                .connections(1)
                .max_send_buffer_size(1024),
        )
        .await
        .expect("connect");
        let client = GreeterClient::new(channel.byte_budget(256 * 1024));
        let mut request = Request::new(req(&"x".repeat(128 * 1024)));
        request.set_timeout(Duration::from_millis(120));
        let started = std::time::Instant::now();
        let result = if shape == "unary" {
            tokio::time::timeout(Duration::from_secs(2), client.say_hello(request))
                .await
                .expect("unary must not hang behind send flow control")
                .map(|_| ())
        } else {
            tokio::time::timeout(Duration::from_secs(2), client.server_hello(request))
                .await
                .expect("server stream must not hang behind send flow control")
                .map(|_| ())
        };
        let status = result.expect_err("peer withheld request send credit");
        assert_eq!(status.code(), Code::DeadlineExceeded, "{shape}: {status}");
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{shape}: request send exceeded the deadline"
        );
        server.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_send_window_stall_obeys_cancellation() {
    for shape in ["unary", "server_stream"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept connection");
            let mut conn = h2::server::handshake(socket).await.expect("handshake");
            let (request, _respond) = conn
                .accept()
                .await
                .expect("request")
                .expect("valid request");
            accepted_tx.send(()).expect("acknowledge request headers");
            let _body = request.into_body();
            while let Some(Ok(_)) = conn.accept().await {}
        });
        let channel = Channel::connect_with(
            addr,
            ChannelConfig::new()
                .connections(1)
                .max_send_buffer_size(1024),
        )
        .await
        .expect("connect")
        .byte_budget(256 * 1024);
        let client = GreeterClient::new(channel.clone());
        let mut request = Request::new(req(&"x".repeat(128 * 1024)));
        request.set_timeout(Duration::from_secs(3));
        let (handle, task) = if shape == "unary" {
            let call = client.say_hello(request);
            let handle = call.handle();
            (handle, tokio::spawn(async move { call.await.map(|_| ()) }))
        } else {
            let call = client.server_hello(request);
            let handle = call.handle();
            (handle, tokio::spawn(async move { call.await.map(|_| ()) }))
        };
        tokio::time::timeout(Duration::from_secs(1), accepted_rx)
            .await
            .expect("request headers did not reach the server")
            .expect("server task failed before admission");
        handle.cancel();
        let status = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("cancel did not interrupt the blocked send")
            .expect("call task failed")
            .expect_err("cancelled call must not succeed");
        assert_eq!(status.code(), Code::Cancelled, "{shape}: {status}");
        assert_eq!(channel.byte_budget_allocated(), 0);
        server.abort();
    }
}

async fn read_request_body<T>(
    conn: &mut h2::server::Connection<T, Bytes>,
    body: &mut h2::RecvStream,
) -> Vec<u8>
where
    T: AsyncRead + AsyncWrite + Unpin,
{
    let mut received = Vec::new();
    // RecvStream alone cannot read later DATA unless the connection is also polled.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            tokio::select! {
                biased;
                chunk = body.data() => match chunk {
                    Some(Ok(chunk)) => received.extend_from_slice(&chunk),
                    Some(Err(error)) => panic!("request DATA failed: {error}"),
                    None => break,
                },
                accepted = conn.accept() => match accepted {
                    Some(Ok(_)) => panic!("unexpected second request before body completed"),
                    Some(Err(error)) => panic!("HTTP/2 connection failed: {error}"),
                    None => panic!("HTTP/2 connection closed before body completed"),
                },
            }
        }
    })
    .await
    .expect("request body stalled while driving HTTP/2");
    received
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryStep {
    Success,
    Unavailable,
    Internal,
    Unknown,
}

fn history_script(seed: u64) -> Vec<HistoryStep> {
    let mut state = 0xa6f1_0000_u64.wrapping_add(seed);
    let mut script = Vec::new();
    for _ in 0..5 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        script.push(match state % 4 {
            0 => HistoryStep::Success,
            1 => HistoryStep::Unavailable,
            2 => HistoryStep::Internal,
            _ => HistoryStep::Unknown,
        });
    }
    // Include boundary histories alongside the generated combinations.
    match seed {
        0 => script.fill(HistoryStep::Success),
        1 => script.fill(HistoryStep::Unavailable),
        2 => script.fill(HistoryStep::Internal),
        3 => script.fill(HistoryStep::Unknown),
        _ => {}
    }
    script
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seeded_unary_side_effect_histories_preserve_unknown_outcomes() {
    for seed in 0..16 {
        let script = history_script(seed);
        for configured in [false, true] {
            // Model the approved contract independently of the client:
            // success/internal stop; unknown/unavailable need an explicit
            // policy and may execute at most three times.
            let mut expected = Vec::new();
            for step in script.iter().take(if configured { 3 } else { 1 }) {
                expected.push(*step);
                if matches!(step, HistoryStep::Success | HistoryStep::Internal) {
                    break;
                }
            }
            let expected_code = match expected.last().expect("nonempty script") {
                HistoryStep::Success => Code::Ok,
                HistoryStep::Internal => Code::Internal,
                HistoryStep::Unavailable | HistoryStep::Unknown => Code::Unavailable,
            };
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("address");
            let history = Arc::new(tokio::sync::Mutex::new(Vec::new()));
            let seen = history.clone();
            let peer_script = script.clone();
            let server = tokio::spawn(async move {
                let mut connections = tokio::task::JoinSet::new();
                while let Ok((socket, _)) = listener.accept().await {
                    let seen = seen.clone();
                    let script = peer_script.clone();
                    connections.spawn(async move {
                        let mut conn = h2::server::handshake(socket).await.expect("handshake");
                        while let Some(Ok((request, mut respond))) = conn.accept().await {
                            let mut body = request.into_body();
                            let received = read_request_body(&mut conn, &mut body).await;
                            let mut bytes = bytes::BytesMut::from(received.as_slice());
                            let frame = codec::pop(&mut bytes)
                                .expect("decode frame")
                                .expect("frame");
                            assert!(bytes.is_empty());
                            assert!(!frame.compressed);
                            let request =
                                HelloRequest::parse_bytes(frame.payload).expect("request");
                            let key = name_of_request(&request);
                            let step = if key == "follow-up" {
                                HistoryStep::Success
                            } else {
                                // Record the side effect before any response or
                                // TCP loss, so an unknown result cannot hide it.
                                let mut history = seen.lock().await;
                                let step = script
                                    .get(history.len())
                                    .copied()
                                    .unwrap_or(HistoryStep::Success);
                                history.push((key, step));
                                step
                            };
                            if step == HistoryStep::Unknown {
                                // Drop the connection after execution, before
                                // response headers: outcome is unknown to client.
                                break;
                            }
                            let response = http::Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "application/grpc");
                            if step == HistoryStep::Success {
                                let mut send = respond
                                    .send_response(response.body(()).expect("headers"), false)
                                    .expect("response");
                                let payload = reply("success").serialize().expect("serialize");
                                send.send_data(
                                    codec::encode(&payload, false).expect("frame"),
                                    false,
                                )
                                .expect("DATA");
                                let mut trailers = http::HeaderMap::new();
                                trailers.insert("grpc-status", HeaderValue::from_static("0"));
                                send.send_trailers(trailers).expect("trailers");
                            } else {
                                respond
                                    .send_response(
                                        response
                                            .header(
                                                "grpc-status",
                                                if step == HistoryStep::Internal {
                                                    "13"
                                                } else {
                                                    "14"
                                                },
                                            )
                                            .body(())
                                            .expect("rejection"),
                                        true,
                                    )
                                    .expect("trailers-only");
                            }
                        }
                    });
                }
            });
            let _guard = common::ServerGuard(server);
            let mut channel = Channel::connect_with(
                addr,
                ChannelConfig::new().connections(1).max_concurrent_rpcs(1),
            )
            .await
            .expect("connect")
            .byte_budget(1024);
            if configured {
                channel = channel
                    .service_config(
                        r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                    "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
                    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
                    )
                    .expect("policy");
            }
            let client = GreeterClient::new(channel.clone());
            let key = format!("operation-{seed}");
            let mut request = Request::new(req(&key));
            request.set_timeout(Duration::from_secs(2));
            let result = client.say_hello(request).await;
            let code = result
                .as_ref()
                .map_or_else(|status| status.code(), |_| Code::Ok);
            assert_eq!(code, expected_code, "seed={seed}, configured={configured}");
            let actual = history.lock().await.clone();
            assert_eq!(
                actual,
                expected
                    .iter()
                    .map(|step| (key.clone(), *step))
                    .collect::<Vec<_>>(),
                "seed={seed}, configured={configured}"
            );
            let stats = channel.retry_stats();
            assert_eq!(
                stats.transparent_retries, 0,
                "an unknown outcome is not a refusal"
            );
            assert_eq!(
                stats.policy_retries as usize,
                if configured { expected.len() - 1 } else { 0 }
            );
            assert_eq!(stats.committed_ok, u64::from(expected_code == Code::Ok));
            assert_eq!(channel.byte_budget_allocated(), 0);
            println!(
                "RETRY_HISTORY {}",
                serde_json::json!({
                    "seed":seed,"configured":configured,
                    "script":script.iter().map(|step| format!("{step:?}")).collect::<Vec<_>>(),
                    "executions":actual.iter().map(|(key,step)| serde_json::json!({"operation":key,"outcome":format!("{step:?}")})).collect::<Vec<_>>(),
                    "client_code":format!("{code:?}"),"policy_retries":stats.policy_retries,
                    "transparent_retries":stats.transparent_retries,"byte_budget_allocated":channel.byte_budget_allocated()
                })
            );
            let follow_up = tokio::time::timeout(
                Duration::from_secs(3),
                client.say_hello(Request::new(req("follow-up"))),
            )
            .await
            .expect("RPC admission reclaimed")
            .expect("follow-up");
            assert_eq!(name_of(follow_up.get_ref()), "success");
            assert_eq!(channel.byte_budget_allocated(), 0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn caller_driven_streams_keep_method_retry_policy_inert_after_send() {
    for shape in ["client_stream", "bidi"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("address");
        let executions = Arc::new(AtomicUsize::new(0));
        let seen = executions.clone();
        let server = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((socket, _)) = listener.accept().await {
                let seen = seen.clone();
                connections.spawn(async move {
                    let mut conn = h2::server::handshake(socket).await.expect("handshake");
                    while let Some(Ok((request, mut respond))) = conn.accept().await {
                        let mut body = request.into_body();
                        let received = read_request_body(&mut conn, &mut body).await;
                        assert!(
                            received.len() > codec::HEADER_LEN,
                            "request DATA preceded execution"
                        );
                        let execution = seen.fetch_add(1, Ordering::SeqCst);
                        if execution == 0 {
                            respond.send_reset(h2::Reason::CANCEL);
                        } else {
                            let response = http::Response::builder()
                                .status(StatusCode::OK)
                                .header(CONTENT_TYPE, "application/grpc")
                                .body(())
                                .expect("response");
                            let mut send = respond.send_response(response, false).expect("headers");
                            let payload = reply("follow-up").serialize().expect("serialize");
                            send.send_data(codec::encode(&payload, false).expect("frame"), false)
                                .expect("DATA");
                            let mut trailers = http::HeaderMap::new();
                            trailers.insert("grpc-status", HeaderValue::from_static("0"));
                            send.send_trailers(trailers).expect("trailers");
                        }
                    }
                });
            }
        });
        let _guard = common::ServerGuard(server);
        let channel = Channel::connect_with(
            addr,
            ChannelConfig::new().connections(1).max_concurrent_rpcs(1),
        )
        .await
        .expect("connect")
        .byte_budget(1024)
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
                "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE","CANCELLED"]}}]}"#,
        )
        .expect("policy");
        let client = GreeterClient::new(channel.clone());
        let mut request = Request::new(());
        request.set_timeout(Duration::from_secs(2));
        let status = if shape == "client_stream" {
            let (tx, call) = client.client_hello(request);
            tx.send(req("side-effect")).await.expect("send");
            tx.close();
            call.await.expect_err("reset is terminal")
        } else {
            let (tx, call) = client.stream_hello(request);
            tx.send(req("side-effect")).await.expect("send");
            tx.close();
            call.await.expect_err("reset is terminal")
        };
        // A peer CANCEL is CANCELLED; it provides no proof that execution
        // did not occur and must not enable a transparent or policy replay.
        assert_eq!(status.code(), Code::Cancelled, "{shape}");
        assert_eq!(executions.load(Ordering::SeqCst), 1, "{shape}: no replay");
        assert_eq!(channel.retry_stats().policy_retries, 0);
        assert_eq!(channel.retry_stats().transparent_retries, 0);
        assert_eq!(channel.byte_budget_allocated(), 0);
        let follow_up = tokio::time::timeout(
            Duration::from_secs(3),
            client.say_hello(Request::new(req("next call"))),
        )
        .await
        .expect("RPC admission reclaimed")
        .expect("follow-up");
        assert_eq!(name_of(follow_up.get_ref()), "follow-up");
        assert_eq!(executions.load(Ordering::SeqCst), 2);
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

// ============================================================================
// Scenario A: Failure before headers -> transparent retry is safe and works
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_unary_policy_cannot_replay_after_response_headers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let seen = executions.clone();
    let server = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        while let Ok((socket, _)) = listener.accept().await {
            let seen = seen.clone();
            connections.spawn(async move {
                let mut conn = h2::server::handshake(socket).await.expect("handshake");
                while let Some(Ok((request, mut respond))) = conn.accept().await {
                    let mut body = request.into_body();
                    let _ = read_request_body(&mut conn, &mut body).await;
                    let execution = seen.fetch_add(1, Ordering::SeqCst);
                    let response = http::Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/grpc")
                        .body(())
                        .expect("response");
                    let mut send = respond.send_response(response, false).expect("headers");
                    if execution == 0 {
                        // Drive the connection so headers reach the awaiting
                        // client before the later reset interrupts the body.
                        let pending =
                            tokio::time::timeout(Duration::from_millis(100), conn.accept()).await;
                        assert!(pending.is_err(), "no second RPC before the first ends");
                        send.send_reset(h2::Reason::CANCEL);
                    } else {
                        let payload = reply("follow-up").serialize().expect("serialize");
                        let frame = codec::encode(&payload, false).expect("encode frame");
                        send.send_data(frame, false).expect("DATA");
                        let mut trailers = http::HeaderMap::new();
                        trailers.insert("grpc-status", HeaderValue::from_static("0"));
                        send.send_trailers(trailers).expect("trailers");
                    }
                }
            });
        }
    });
    let _guard = common::ServerGuard(server);
    let channel = Channel::connect_with(
        addr,
        ChannelConfig::new().connections(1).max_concurrent_rpcs(1),
    )
    .await
    .expect("connect")
    .byte_budget(1024)
    .service_config(
        r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
            "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
            "backoffMultiplier":1,"retryableStatusCodes":["CANCELLED"]}}]}"#,
    )
    .expect("policy");
    let client = GreeterClient::new(channel.clone());
    let mut request = Request::new(req("side-effect"));
    request.set_timeout(Duration::from_secs(3));
    let status = client
        .say_hello(request)
        .await
        .expect_err("committed reset is terminal");
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "policy must not duplicate execution"
    );
    assert_eq!(channel.retry_stats().policy_retries, 0);
    assert_eq!(channel.byte_budget_allocated(), 0);

    let follow_up = tokio::time::timeout(
        Duration::from_secs(3),
        client.say_hello(Request::new(req("next call"))),
    )
    .await
    .expect("RPC admission slot must be reclaimed")
    .expect("follow-up");
    assert_eq!(name_of(follow_up.get_ref()), "follow-up");
    assert_eq!(executions.load(Ordering::SeqCst), 2);
    assert_eq!(channel.byte_budget_allocated(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_streaming_policy_does_not_replay_committed_http_errors() {
    for (grpc_status, expected) in [
        (None, Code::Unavailable),
        (Some("14"), Code::Unavailable),
        (Some("8"), Code::ResourceExhausted),
    ] {
        for headers_only in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("address");
            let executions = Arc::new(AtomicUsize::new(0));
            let seen = executions.clone();
            let server = tokio::spawn(async move {
                let mut connections = tokio::task::JoinSet::new();
                while let Ok((socket, _)) = listener.accept().await {
                    let seen = seen.clone();
                    connections.spawn(async move {
                        let mut conn = h2::server::handshake(socket).await.expect("handshake");
                        let mut held = Vec::new();
                        while let Some(Ok((request, mut respond))) = conn.accept().await {
                            let mut body = request.into_body();
                            let received = read_request_body(&mut conn, &mut body).await;
                            assert!(received.len() >= codec::HEADER_LEN);
                            let execution = seen.fetch_add(1, Ordering::SeqCst);
                            if execution == 0 {
                                let mut response = http::Response::builder()
                                    .status(StatusCode::SERVICE_UNAVAILABLE)
                                    .header(CONTENT_TYPE, "text/plain")
                                    .header("x-terminal", "proxy");
                                if let Some(status) = grpc_status {
                                    response = response.header("grpc-status", status);
                                }
                                let send = respond
                                    .send_response(
                                        response.body(()).expect("response"),
                                        headers_only,
                                    )
                                    .expect("headers");
                                held.push((respond, send));
                            } else {
                                let response = http::Response::builder()
                                    .status(StatusCode::OK)
                                    .header(CONTENT_TYPE, "application/grpc")
                                    .body(())
                                    .expect("response");
                                let mut send =
                                    respond.send_response(response, false).expect("headers");
                                let payload = reply("follow-up").serialize().expect("serialize");
                                send.send_data(
                                    codec::encode(&payload, false).expect("frame"),
                                    false,
                                )
                                .expect("DATA");
                                let mut trailers = http::HeaderMap::new();
                                trailers.insert("grpc-status", HeaderValue::from_static("0"));
                                send.send_trailers(trailers).expect("trailers");
                            }
                        }
                        drop(held);
                    });
                }
            });
            let _guard = common::ServerGuard(server);
            let channel = Channel::connect_with(
                addr,
                ChannelConfig::new().connections(1).max_concurrent_rpcs(1),
            )
            .await
            .expect("connect")
            .service_config(
                r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                    "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
                    "backoffMultiplier":1,
                    "retryableStatusCodes":["UNAVAILABLE","RESOURCE_EXHAUSTED"]}}]}"#,
            )
            .expect("policy");
            let client = GreeterClient::new(channel.clone());
            let status = tokio::time::timeout(
                Duration::from_secs(3),
                client.server_hello(Request::new(req("side-effect"))),
            )
            .await
            .expect("response must complete")
            .expect_err("committed HTTP error must not be retried");
            assert_eq!(status.code(), expected);
            assert_eq!(status.metadata().get("x-terminal"), Some("proxy"));
            assert_eq!(executions.load(Ordering::SeqCst), 1, "must not replay");
            assert_eq!(channel.retry_stats().policy_retries, 0);
            assert_eq!(channel.retry_stats().transparent_retries, 0);

            let follow_up = tokio::time::timeout(
                Duration::from_secs(3),
                client.say_hello(Request::new(req("next call"))),
            )
            .await
            .expect("connection slot must be reclaimed")
            .expect("follow-up");
            assert_eq!(name_of(follow_up.get_ref()), "follow-up");
            assert_eq!(executions.load(Ordering::SeqCst), 2);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trailers_only_cancelled_during_upload_remains_retryable() {
    for server_stream in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("address");
        let executions = Arc::new(AtomicUsize::new(0));
        let seen = executions.clone();
        let (settings_tx, settings_rx) = tokio::sync::oneshot::channel();
        let peer = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("connection");
            let mut conn = h2::server::Builder::new()
                .initial_window_size(0)
                .handshake::<_, Bytes>(socket)
                .await
                .expect("handshake");
            let mut ping = conn.ping_pong().expect("PING handle");
            tokio::select! {
                result = ping.ping(h2::Ping::opaque()) => {
                    result.expect("SETTINGS acknowledgement");
                }
                incoming = conn.accept() => {
                    panic!("request before zero-credit SETTINGS: {incoming:?}");
                }
            }
            settings_tx.send(()).expect("SETTINGS barrier");
            let mut held = None;
            for attempt in 0..2 {
                let (request, mut respond) = conn
                    .accept()
                    .await
                    .expect("request")
                    .expect("request headers");
                seen.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    // The request cannot finish with zero stream credit.
                    let send = respond
                        .send_response(
                            http::Response::builder()
                                .header(CONTENT_TYPE, "application/grpc")
                                .header("grpc-status", "1")
                                .header("grpc-message", "retry")
                                .body(())
                                .expect("rejection"),
                            true,
                        )
                        .expect("trailers-only rejection");
                    held = Some((request, respond, send));
                } else {
                    conn.set_initial_window_size(128 * 1024)
                        .expect("grant credit to retry");
                    let mut body = request.into_body();
                    let bytes = read_request_body(&mut conn, &mut body).await;
                    assert!(bytes.len() > 32 * 1024, "retry must upload the frame");
                    let mut send = respond
                        .send_response(
                            http::Response::builder()
                                .header(CONTENT_TYPE, "application/grpc")
                                .body(())
                                .expect("response"),
                            false,
                        )
                        .expect("response headers");
                    let payload = reply("recovered").serialize().expect("serialize");
                    send.send_data(codec::encode(&payload, false).expect("frame"), false)
                        .expect("DATA");
                    let mut trailers = http::HeaderMap::new();
                    trailers.insert("grpc-status", HeaderValue::from_static("0"));
                    send.send_trailers(trailers).expect("trailers");
                }
            }
            if let Some(Ok(_)) = conn.accept().await {
                panic!("unexpected additional request");
            }
            drop(held);
        });
        let _guard = common::ServerGuard(peer);
        let channel = Channel::connect_with(
            addr,
            ChannelConfig::new()
                .connections(1)
                .max_send_buffer_size(1024),
        )
        .await
        .expect("connect")
        .byte_budget(128 * 1024)
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                "maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
                "backoffMultiplier":1,"retryableStatusCodes":["CANCELLED"]}}]}"#,
        )
        .expect("policy");
        tokio::time::timeout(Duration::from_secs(3), settings_rx)
            .await
            .expect("SETTINGS barrier timed out")
            .expect("SETTINGS barrier failed");
        let client = GreeterClient::new(channel.clone());
        let mut request = Request::new(req(&"x".repeat(32 * 1024)));
        request.set_timeout(Duration::from_secs(5));
        tokio::time::timeout(Duration::from_secs(8), async {
            if server_stream {
                let mut stream = client
                    .server_hello(request)
                    .await
                    .expect("server-stream retry")
                    .into_inner();
                let message = stream.message().await.expect("message").expect("reply");
                assert_eq!(name_of(&message), "recovered");
                assert!(stream.message().await.expect("trailers").is_none());
            } else {
                let response = client.say_hello(request).await.expect("unary retry");
                assert_eq!(name_of(response.get_ref()), "recovered");
            }
        })
        .await
        .expect("retry stalled");
        assert_eq!(executions.load(Ordering::SeqCst), 2);
        assert_eq!(channel.retry_stats().policy_retries, 1);
        assert_eq!(channel.retry_stats().transparent_retries, 0);
        assert_eq!(channel.byte_budget_allocated(), 0);
    }
}

async fn committed_response_during_stalled_upload(
    server_stream: bool,
    reset: Option<h2::Reason>,
    expected: Code,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let seen = executions.clone();
    let server = tokio::spawn(async move {
        let mut connections = tokio::task::JoinSet::new();
        while let Ok((socket, _)) = listener.accept().await {
            let seen = seen.clone();
            connections.spawn(async move {
                let (socket, headers_written) = HeaderWriteWitness::new(socket);
                let mut headers_written = Some(headers_written);
                let mut conn = h2::server::Builder::new()
                    .initial_window_size(1024)
                    .handshake::<_, Bytes>(socket)
                    .await
                    .expect("handshake");
                let mut ping = conn.ping_pong().expect("PING handle");
                let mut held = Vec::new();
                while let Some(Ok((request, mut respond))) = conn.accept().await {
                    let execution = seen.fetch_add(1, Ordering::SeqCst);
                    let mut body = request.into_body();
                    let response = http::Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/grpc")
                        .body(())
                        .expect("response");
                    if execution == 0 {
                        let mut send = respond.send_response(response, false).expect("headers");
                        // Withhold request credit while driving the connection
                        // until the response HEADERS are written to the socket.
                        let written = headers_written.take().expect("HEADERS witness");
                        tokio::time::timeout(Duration::from_secs(3), async {
                            tokio::select! {
                                result = written => result.expect("HEADERS write witness"),
                                incoming = conn.accept() => {
                                    panic!("unexpected request: {incoming:?}");
                                }
                            }
                            // HTTP/2 preserves frame order: this ACK confirms
                            // the client processed the preceding HEADERS.
                            tokio::select! {
                                result = ping.ping(h2::Ping::opaque()) => {
                                    result.expect("PING acknowledgement");
                                }
                                incoming = conn.accept() => {
                                    panic!("unexpected request: {incoming:?}");
                                }
                            }
                        })
                        .await
                        .expect("HEADERS must reach the client before reset");
                        if let Some(reason) = reset {
                            send.send_reset(reason);
                        } else {
                            held.push((body, send));
                        }
                    } else {
                        let _ = read_request_body(&mut conn, &mut body).await;
                        let mut send = respond.send_response(response, false).expect("headers");
                        let payload = reply("follow-up").serialize().expect("serialize");
                        send.send_data(codec::encode(&payload, false).expect("frame"), false)
                            .expect("DATA");
                        let mut trailers = http::HeaderMap::new();
                        trailers.insert("grpc-status", HeaderValue::from_static("0"));
                        send.send_trailers(trailers).expect("trailers");
                    }
                }
            });
        }
    });
    let _guard = common::ServerGuard(server);
    let attempt_limit = if reset.is_none() {
        r#", "perAttemptRecvTimeout":"5s""#
    } else {
        ""
    };
    let config = format!(
        r#"{{"methodConfig":[{{"name":[{{}}],"retryPolicy":{{
            "maxAttempts":3,"initialBackoff":"0s","maxBackoff":"0s",
            "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE","CANCELLED"]
            {attempt_limit}}}}}]}}"#
    );
    let channel = Channel::connect_with(
        addr,
        ChannelConfig::new()
            .connections(1)
            .max_concurrent_rpcs(1)
            .max_send_buffer_size(1024),
    )
    .await
    .expect("connect")
    .byte_budget(256 * 1024)
    .service_config(&config)
    .expect("policy");
    let client = GreeterClient::new(channel.clone());
    let mut request = Request::new(req(&"x".repeat(128 * 1024)));
    request.set_timeout(Duration::from_secs(10));
    let result = tokio::time::timeout(Duration::from_secs(12), async {
        if server_stream {
            client.server_hello(request).await.map(|_| ())
        } else {
            client.say_hello(request).await.map(|_| ())
        }
    })
    .await
    .expect("stalled upload must terminate");
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "response headers must prevent policy replay during upload"
    );
    let status = result.expect_err("committed upload failure is terminal");
    assert_eq!(
        status.code(),
        expected,
        "server_stream={server_stream}, reset={reset:?}"
    );
    if reset.is_some() {
        assert!(std::error::Error::source(&status).is_some());
    }
    assert_eq!(channel.retry_stats().policy_retries, 0);
    assert_eq!(channel.retry_stats().transparent_retries, 0);
    assert_eq!(channel.byte_budget_allocated(), 0);
    let follow_up = tokio::time::timeout(
        Duration::from_secs(3),
        client.say_hello(Request::new(req("next call"))),
    )
    .await
    .expect("RPC admission slot must be reclaimed")
    .expect("follow-up");
    assert_eq!(name_of(follow_up.get_ref()), "follow-up");
    assert_eq!(executions.load(Ordering::SeqCst), 2);
    assert_eq!(channel.byte_budget_allocated(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_headers_during_upload_prevent_policy_replay_after_reset() {
    for server_stream in [false, true] {
        // Even REFUSED_STREAM cannot undo the commitment witnessed by
        // the HEADERS and PING barrier on this attempt.
        for (reason, expected) in [
            (h2::Reason::CANCEL, Code::Cancelled),
            (h2::Reason::REFUSED_STREAM, Code::Unavailable),
        ] {
            committed_response_during_stalled_upload(server_stream, Some(reason), expected).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn response_headers_during_upload_prevent_policy_replay_after_attempt_timeout() {
    for server_stream in [false, true] {
        committed_response_during_stalled_upload(server_stream, None, Code::DeadlineExceeded).await;
    }
}

/// Scenario A1: Connection refused on initial dial. With wait-for-ready, the client
/// retries connection until the listener starts, and executes the RPC exactly once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_a_connection_refused_wait_for_ready_retries_safely() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let executions = Arc::new(AtomicUsize::new(0));

    let channel = Channel::connect_lazy(addr).expect("connect_lazy");
    let client = GreeterClient::new(channel);

    let client_task = tokio::spawn(async move {
        let mut request = Request::new(req("scenario_a1"));
        request.set_wait_for_ready(true);
        client.say_hello(request).await
    });

    // Client connection attempts initially fail before headers (ECONNREFUSED).
    tokio::time::sleep(Duration::from_millis(50)).await;

    // Server starts listening on the reserved port.
    let listener = reserved.listen();
    let _guard = serve_on(
        listener,
        CountingGreeter::new(Arc::clone(&executions)),
        ServerConfig::default(),
    );

    let response = client_task.await.expect("client task").expect("say_hello");
    assert_eq!(name_of(response.get_ref()), "scenario_a1");
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "Scenario A1: Failure before headers transparently retried and executed exactly once"
    );
}

/// Scenario A2: Server sends HTTP/2 REFUSED_STREAM before processing.
/// gRFC A6 explicitly allows transparent retry on REFUSED_STREAM because the remote
/// peer refused the stream prior to performing any application processing (RFC 7540 §8.1.4).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_a_refused_stream_retries_safely() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let executions_clone = Arc::clone(&executions);

    let server_task = tokio::spawn(async move {
        // Attempt 1: Server accepts connection and stream, but immediately sends REFUSED_STREAM.
        let (socket, _) = listener.accept().await.expect("accept conn 1");
        let mut conn = h2::server::Builder::new()
            .initial_window_size(1_024)
            .handshake::<_, Bytes>(socket)
            .await
            .expect("handshake 1");
        if let Some(Ok((_req, respond))) = conn.accept().await {
            // Refuse stream before any application logic runs:
            let mut send = respond;
            send.send_reset(h2::Reason::REFUSED_STREAM);
        }
        // Drive conn 1 until closed:
        drop(tokio::spawn(async move {
            while let Some(Ok(_)) = conn.accept().await {}
        }));

        // Attempt 2: Client transparently retries on a new connection.
        let (socket2, _) = listener.accept().await.expect("accept conn 2");
        let mut conn2 = h2::server::handshake(socket2).await.expect("handshake 2");
        if let Some(Ok((req, mut respond2))) = conn2.accept().await {
            let mut body = req.into_body();
            let _received = read_request_body(&mut conn2, &mut body).await;
            executions_clone.fetch_add(1, Ordering::SeqCst);

            let reply_msg = reply("refused_retry_success");
            let reply_bytes = reply_msg.serialize().expect("serialize");
            let frame = codec::encode(&reply_bytes, false).expect("encode frame");
            let response = http::Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/grpc")
                .body(())
                .expect("response");
            let mut send_stream = respond2.send_response(response, false).expect("headers");
            send_stream.send_data(frame, false).expect("send data");
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", HeaderValue::from_static("0"));
            send_stream.send_trailers(trailers).expect("trailers");
        }
        while let Some(Ok(_)) = conn2.accept().await {}
    });

    let client = GreeterClient::connect(addr).await.expect("connect");
    let response = client
        .say_hello(Request::new(req(&"x".repeat(32 * 1024))))
        .await
        .expect("say_hello after transparent retry");

    assert_eq!(name_of(response.get_ref()), "refused_retry_success");
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "Scenario A2: REFUSED_STREAM transparently retried and executed exactly once on attempt 2"
    );
    server_task.abort();
}

/// Answer the first `answers` calls, then hold every later one. Counts the
/// calls that reached this connection.
async fn answer_then_hold(
    socket: TcpStream,
    answers: usize,
    seen: Arc<AtomicUsize>,
    mut close: tokio::sync::oneshot::Receiver<()>,
) {
    let mut conn = h2::server::Builder::new()
        .max_concurrent_streams(64)
        .initial_connection_window_size(16 << 20)
        .handshake::<_, Bytes>(socket)
        .await
        .expect("handshake");
    let mut held = Vec::new();
    loop {
        let accepted = tokio::select! {
            accepted = conn.accept() => accepted,
            _ = &mut close => return,
        };
        let Some(Ok((request, mut respond))) = accepted else {
            return;
        };
        if seen.fetch_add(1, Ordering::SeqCst) >= answers {
            held.push((request, respond));
            continue;
        }
        drop(tokio::spawn(async move {
            let mut body = request.into_body();
            while let Some(Ok(chunk)) = body.data().await {
                body.flow_control()
                    .release_capacity(chunk.len())
                    .expect("release");
            }
            let reply = reply("ok").serialize().expect("serialize");
            let response = http::Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/grpc")
                .body(())
                .expect("response");
            let mut send = respond.send_response(response, false).expect("headers");
            send.send_data(codec::encode(&reply, false).expect("frame"), false)
                .expect("data");
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", HeaderValue::from_static("0"));
            send.send_trailers(trailers).expect("trailers");
        }));
    }
}

#[derive(Clone, Copy)]
enum QueuedShape {
    Unary,
    ServerStream,
    ClientStream,
}

/// With streams finishing quickly, a few calls queue on the connection ahead
/// of a free slot. The peer never sees them, so losing the connection must
/// retry them, and must not retry the calls the peer did receive.
async fn calls_queued_ahead_of_a_slot_retry_after_connection_loss(
    shape: QueuedShape,
    payload: usize,
) {
    const CALLS: usize = 3_000;
    const ANSWERS: usize = 2_000;
    const HELD: usize = 64;
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let seen = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
    let (close, closed) = tokio::sync::oneshot::channel();
    let (first, second) = (Arc::clone(&seen[0]), Arc::clone(&seen[1]));
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept 1");
        answer_then_hold(socket, ANSWERS, first, closed).await;
        let (socket, _) = listener.accept().await.expect("accept 2");
        let (_open, never) = tokio::sync::oneshot::channel();
        answer_then_hold(socket, usize::MAX, second, never).await;
    });

    let client = GreeterClient::connect(addr).await.expect("connect");
    let mut calls = tokio::task::JoinSet::new();
    for _ in 0..CALLS {
        let client = client.clone();
        calls.spawn(async move {
            let request = Request::new(req(&"q".repeat(payload)));
            match shape {
                QueuedShape::Unary => client.say_hello(request).await.map(drop),
                QueuedShape::ServerStream => {
                    let mut replies = client.server_hello(request).await?.into_inner();
                    replies.message().await?.expect("one reply");
                    Ok(())
                }
                QueuedShape::ClientStream => {
                    let (tx, call) = client.client_hello(Request::new(()));
                    // A lost call can close the channel first.
                    let _ = tx.send(request.into_inner()).await;
                    drop(tx);
                    call.await.map(drop)
                }
            }
        });
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        while seen[0].load(Ordering::SeqCst) < ANSWERS + HELD {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // Let the client queue what it can behind the full connection.
        tokio::time::sleep(Duration::from_millis(50)).await;
        close.send(()).expect("server still running");
    })
    .await
    .expect("first connection did not fill");

    let mut lost = 0;
    let results = tokio::time::timeout(Duration::from_secs(20), calls.join_all())
        .await
        .expect("a call hung after the connection loss");
    for result in results {
        let result: Result<(), Status> = result;
        if let Err(status) = result {
            assert_eq!(status.code(), Code::Unavailable, "{status}");
            lost += 1;
        }
    }
    assert_eq!(seen[0].load(Ordering::SeqCst), ANSWERS + HELD);
    assert_eq!(lost, HELD, "only calls the peer received may fail");
    assert_eq!(
        seen[1].load(Ordering::SeqCst),
        CALLS - ANSWERS - HELD,
        "each unsent call runs once on the new connection"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_a_queued_unary_calls_retry_after_connection_loss() {
    calls_queued_ahead_of_a_slot_retry_after_connection_loss(QueuedShape::Unary, 8).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_a_queued_server_streams_retry_after_connection_loss() {
    calls_queued_ahead_of_a_slot_retry_after_connection_loss(QueuedShape::ServerStream, 8).await;
}

/// A caller-driven upload cannot be replayed once open, so it waits off the
/// connection and still moves to the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_a_queued_client_streams_retry_after_connection_loss() {
    calls_queued_ahead_of_a_slot_retry_after_connection_loss(QueuedShape::ClientStream, 8).await;
}

/// The caller is still waiting for send credit when the connection goes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_a_queued_partial_uploads_retry_after_connection_loss() {
    calls_queued_ahead_of_a_slot_retry_after_connection_loss(QueuedShape::Unary, 100_000).await;
    calls_queued_ahead_of_a_slot_retry_after_connection_loss(QueuedShape::ServerStream, 100_000)
        .await;
}

// ============================================================================
// Scenario B: Request dispatched to server -> connection drops -> baseline retries
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_body_arriving_after_headers_does_not_stall_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let (headers_tx, headers_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut conn = h2::server::handshake(socket).await.expect("handshake");
        let (request, _respond) = conn
            .accept()
            .await
            .expect("request")
            .expect("valid request");
        headers_tx.send(()).expect("acknowledge request headers");
        let mut body = request.into_body();
        read_request_body(&mut conn, &mut body).await
    });

    let socket = TcpStream::connect(addr).await.expect("connect");
    let (mut sender, conn) = h2::client::handshake(socket)
        .await
        .expect("client handshake");
    let client_driver = tokio::spawn(async move {
        let _ = conn.await;
    });
    let (response, mut send) = sender
        .send_request(
            http::Request::builder()
                .method("POST")
                .uri("http://localhost/test")
                .body(())
                .expect("request"),
            false,
        )
        .expect("send request HEADERS");
    // Force the server to await DATA only after it has accepted the HEADERS.
    tokio::time::timeout(Duration::from_secs(5), headers_rx)
        .await
        .expect("server did not accept HEADERS")
        .expect("server stopped before receiving HEADERS");
    send.send_data(Bytes::from_static(b"ready"), true)
        .expect("send delayed DATA");
    let received = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("server stalled after delayed DATA")
        .expect("server task failed");
    assert_eq!(received, b"ready");
    drop(response);
    client_driver.abort();
}

/// Scenario B (Unary):
/// Server receives request, increments execution counter to 1, then connection drops
/// before sending response headers.
///
/// Post-dispatch connection drop must NOT transparently retry (gRFC A6).
/// Counter must remain 1 and client receives an Unavailable error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_b_unary_drops_after_request_dispatched_baseline_retries() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let executions_clone = Arc::clone(&executions);

    let server_task = tokio::spawn(async move {
        // Attempt 1: Server receives request, increments counter, then drops connection
        // before response headers are sent.
        let (socket, _) = listener.accept().await.expect("accept 1");
        let mut conn = h2::server::handshake(socket).await.expect("handshake 1");
        if let Some(Ok((req, respond))) = conn.accept().await {
            let mut body = req.into_body();
            let _received = read_request_body(&mut conn, &mut body).await;
            // Application logic started: increment execution counter
            executions_clone.fetch_add(1, Ordering::SeqCst);
            // Abruptly terminate connection: drop respond and conn without headers
            drop(respond);
            drop(body);
            drop(conn);
        }

        // If client wrongfully attempts a second execution, record it:
        if let Ok((socket2, _)) = listener.accept().await {
            if let Ok(mut conn2) = h2::server::handshake(socket2).await {
                if let Some(Ok((_req, _respond2))) = conn2.accept().await {
                    executions_clone.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    });

    let client = GreeterClient::connect(addr).await.expect("connect");
    let result = tokio::time::timeout(
        Duration::from_secs(7),
        client.say_hello(Request::new(req("test"))),
    )
    .await
    .expect("unary post-dispatch drop hung");

    assert!(result.is_err(), "Expected error after connection drop");
    let status = result.unwrap_err();
    assert_eq!(status.code(), Code::Unavailable);

    // CRITICAL ASSERTION:
    // Post-dispatch connection drop must NOT transparently retry.
    // Execution counter must remain 1.
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "Scenario B: Client must not retry after request dispatch; executions must stay 1"
    );
    server_task.abort();
}

/// Scenario B (Server Streaming):
/// Server receives request, increments execution counter to 1, then connection drops
/// before sending response headers.
///
/// Post-dispatch connection drop must NOT transparently retry (gRFC A6).
/// Counter must remain 1 and client receives an Unavailable error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_b_server_streaming_drops_after_request_dispatched_baseline_retries() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let executions_clone = Arc::clone(&executions);

    let server_task = tokio::spawn(async move {
        // Attempt 1: Server receives request, increments counter, drops connection
        let (socket, _) = listener.accept().await.expect("accept 1");
        let mut conn = h2::server::handshake(socket).await.expect("handshake 1");
        if let Some(Ok((req, respond))) = conn.accept().await {
            let mut body = req.into_body();
            let _received = read_request_body(&mut conn, &mut body).await;
            executions_clone.fetch_add(1, Ordering::SeqCst);
            drop(respond);
            drop(body);
            drop(conn);
        }

        // If client wrongfully attempts a second execution, record it:
        if let Ok((socket2, _)) = listener.accept().await {
            if let Ok(mut conn2) = h2::server::handshake(socket2).await {
                if let Some(Ok((_req, _respond2))) = conn2.accept().await {
                    executions_clone.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    });

    let client = GreeterClient::connect(addr).await.expect("connect");
    let result = tokio::time::timeout(
        Duration::from_secs(7),
        client.server_hello(Request::new(req("test"))),
    )
    .await
    .expect("server-stream post-dispatch drop hung");

    assert!(result.is_err(), "Expected error after connection drop");
    let status = result.unwrap_err();
    assert_eq!(status.code(), Code::Unavailable);

    // CRITICAL ASSERTION:
    // Post-dispatch connection drop must NOT transparently retry.
    // Execution counter must remain 1.
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "Scenario B: Server streaming must not retry after request dispatch; executions must stay 1"
    );
    server_task.abort();
}

// ============================================================================
// Scenario C: Response headers committed -> no retry on subsequent stream error
// ============================================================================

/// Scenario C (Unary):
/// Server receives request, increments execution counter to 1, sends response headers
/// (committing the response). Then a stream error occurs (RST_STREAM).
///
/// Acceptance criteria: Client must NOT retry once response headers have arrived.
/// Execution counter must remain 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_c_unary_response_headers_committed_no_retry_on_stream_error() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let executions_clone = Arc::clone(&executions);
    let (committed_tx, committed_rx) = tokio::sync::oneshot::channel();

    let server_task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let (socket, headers_written) = HeaderWriteWitness::new(socket);
        let mut conn = h2::server::handshake(socket).await.expect("handshake");
        if let Some(Ok((req, mut respond))) = conn.accept().await {
            let mut body = req.into_body();
            let _received = read_request_body(&mut conn, &mut body).await;
            executions_clone.fetch_add(1, Ordering::SeqCst);

            // Send response HEADERS: commits the response to the client!
            let response = http::Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/grpc")
                .body(())
                .expect("response");
            let mut send_stream = respond.send_response(response, false).expect("headers");

            // Independently drive the connection until complete HEADERS
            // actually reach TCP, then send the later cancellation reset.
            tokio::time::timeout(Duration::from_secs(2), async {
                tokio::select! {
                    result = headers_written => result.expect("HEADERS write witness"),
                    result = conn.accept() => panic!("unexpected second RPC: {result:?}"),
                }
            })
            .await
            .expect("response HEADERS must be written before reset");
            committed_tx
                .send(())
                .expect("client observes commitment witness");
            send_stream.send_reset(h2::Reason::CANCEL);
        }
        while let Some(Ok(_)) = conn.accept().await {}
    });

    let channel = Channel::connect(addr).await.expect("connect");
    let client = GreeterClient::new(channel.clone());
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        client.say_hello(Request::new(req("test"))),
    )
    .await
    .expect("committed reset must terminate the call");

    tokio::time::timeout(Duration::from_secs(2), committed_rx)
        .await
        .expect("peer must establish HEADERS commitment")
        .expect("peer failed before the HEADERS commitment witness");
    assert!(result.is_err(), "Expected error after stream reset");
    let status = result.unwrap_err();
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(channel.retry_stats().transparent_retries, 0);
    assert_eq!(channel.retry_stats().policy_retries, 0);

    // CRITICAL ASSERTION: No transparent retry because response was committed!
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "Scenario C: Response committed; client must NOT retry on subsequent stream error"
    );
    server_task.abort();
}

/// Scenario C (Server Streaming):
/// Server receives request, increments counter to 1, sends response headers and one data item.
/// Client's Call resolves with `Response<Streaming<T>>`.
/// When subsequent stream error occurs (RST_STREAM) during streaming, client cannot retry.
/// Execution counter must remain 1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_c_server_streaming_response_headers_committed_no_retry() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let executions_clone = Arc::clone(&executions);
    let (reset_tx, reset_rx) = tokio::sync::oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut conn = h2::server::handshake(socket).await.expect("handshake");
        if let Some(Ok((req, mut respond))) = conn.accept().await {
            let mut body = req.into_body();
            let _received = read_request_body(&mut conn, &mut body).await;
            executions_clone.fetch_add(1, Ordering::SeqCst);

            // Send response HEADERS: commits the response to the client
            let response = http::Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/grpc")
                .body(())
                .expect("response");
            let mut send_stream = respond.send_response(response, false).expect("headers");

            // Send first stream message
            let reply_msg = reply("first_stream_item");
            let reply_bytes = reply_msg.serialize().expect("serialize");
            let frame = codec::encode(&reply_bytes, false).expect("encode frame");
            send_stream.send_data(frame, false).expect("send data");

            // Handle stream reset in background while conn is driven:
            tokio::spawn(async move {
                let _ = reset_rx.await;
                send_stream.send_reset(h2::Reason::CANCEL);
            });
        }
        while let Some(Ok(_)) = conn.accept().await {}
    });

    let client = GreeterClient::connect(addr).await.expect("connect");
    let response = client
        .server_hello(Request::new(req("test")))
        .await
        .expect("server_hello call succeeds on response headers");

    let mut stream = response.into_inner();
    let first_msg = stream
        .message()
        .await
        .expect("first message")
        .expect("item");
    assert_eq!(name_of(&first_msg), "first_stream_item");

    // Signal server to send stream reset now that response is committed and stream is active:
    reset_tx.send(()).expect("signal reset");

    let msg_err = stream.message().await.expect_err("expected stream error");
    assert_eq!(msg_err.code(), Code::Cancelled);

    // CRITICAL ASSERTION: No transparent retry because response was committed!
    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "Scenario C: Server streaming response committed; client must not retry"
    );
    server_task.abort();
}

// ============================================================================
// Scenario D: Absolute deadline propagation across retries, queueing, and slots
// ============================================================================

/// Scenario D1: Transparent retry preserves original deadline and transmits
/// remaining timeout instead of restarting the initial duration.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_d_deadline_preserved_and_remaining_timeout_decreases_across_retry() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let attempt1_timeout = Arc::new(tokio::sync::Mutex::new(None::<Duration>));
    let attempt2_timeout = Arc::new(tokio::sync::Mutex::new(None::<Duration>));
    let t1_clone = Arc::clone(&attempt1_timeout);
    let t2_clone = Arc::clone(&attempt2_timeout);

    let server_task = tokio::spawn(async move {
        // Attempt 1: Server accepts connection and stream.
        let (socket, _) = listener.accept().await.expect("accept conn 1");
        let mut conn = h2::server::handshake(socket).await.expect("handshake 1");
        if let Some(Ok((req, respond))) = conn.accept().await {
            if let Some(val) = req.headers().get("grpc-timeout") {
                if let Ok(s) = val.to_str() {
                    *t1_clone.lock().await = parse_timeout(s);
                }
            }
            // Delay before refusing stream so time clearly elapses:
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut send = respond;
            send.send_reset(h2::Reason::REFUSED_STREAM);
        }
        drop(tokio::spawn(async move {
            while let Some(Ok(_)) = conn.accept().await {}
        }));

        // Attempt 2: Client transparently retries with remaining deadline budget.
        let (socket2, _) = listener.accept().await.expect("accept conn 2");
        let mut conn2 = h2::server::handshake(socket2).await.expect("handshake 2");
        if let Some(Ok((req, mut respond2))) = conn2.accept().await {
            if let Some(val) = req.headers().get("grpc-timeout") {
                if let Ok(s) = val.to_str() {
                    *t2_clone.lock().await = parse_timeout(s);
                }
            }
            let mut body = req.into_body();
            let _received = read_request_body(&mut conn2, &mut body).await;
            let reply_msg = reply("retry_budget_success");
            let reply_bytes = reply_msg.serialize().expect("serialize");
            let frame = codec::encode(&reply_bytes, false).expect("encode frame");
            let response = http::Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/grpc")
                .body(())
                .expect("response");
            let mut send_stream = respond2.send_response(response, false).expect("headers");
            send_stream.send_data(frame, false).expect("send data");
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", HeaderValue::from_static("0"));
            send_stream.send_trailers(trailers).expect("trailers");
        }
        while let Some(Ok(_)) = conn2.accept().await {}
    });

    let client = GreeterClient::connect(addr).await.expect("connect");
    let mut request = Request::new(req("test"));
    request.set_timeout(Duration::from_millis(1500));
    let response = client.say_hello(request).await.expect("say_hello succeeds");

    assert_eq!(name_of(response.get_ref()), "retry_budget_success");

    let t1 = attempt1_timeout
        .lock()
        .await
        .expect("attempt 1 timeout recorded");
    let t2 = attempt2_timeout
        .lock()
        .await
        .expect("attempt 2 timeout recorded");

    // CRITICAL ASSERTIONS:
    // 1. Initial attempt was close to 1500ms.
    assert!(
        t1 <= Duration::from_millis(1500) && t1 >= Duration::from_millis(1400),
        "t1 was {t1:?}"
    );
    // 2. Retry attempt timeout must strictly decrease (deadline preserved across retry).
    assert!(
        t2 < t1,
        "t2 ({t2:?}) must be strictly less than t1 ({t1:?})"
    );
    // 3. Difference should reflect the ~50ms elapsed sleep.
    assert!(
        t1 - t2 >= Duration::from_millis(35),
        "t1 - t2 was {:?}",
        t1 - t2
    );

    server_task.abort();
}

/// Scenario D2: Deadline expires while waiting for connection (wait-for-ready).
/// Verifies call aborts with DEADLINE_EXCEEDED without extra attempts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_d_deadline_expires_waiting_for_connection_returns_deadline_exceeded() {
    let reserved = reserve_loopback();
    let addr = reserved.addr();
    let executions = Arc::new(AtomicUsize::new(0));

    let channel = Channel::connect_lazy(addr).expect("connect_lazy");
    let client = GreeterClient::new(channel);

    let mut request = Request::new(req("scenario_d2"));
    request.set_wait_for_ready(true);
    request.set_timeout(Duration::from_millis(60));

    let result = client.say_hello(request).await;
    assert!(result.is_err(), "Expected deadline exceeded");
    let status = result.unwrap_err();
    assert_eq!(status.code(), Code::DeadlineExceeded);

    // Now start the listener. The expired client call must NOT make extra attempts.
    let listener = reserved.listen();
    let _guard = serve_on(
        listener,
        CountingGreeter::new(Arc::clone(&executions)),
        ServerConfig::default(),
    );

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        executions.load(Ordering::SeqCst),
        0,
        "No attempts should have reached the server after deadline expired"
    );
}

/// Scenario D3: Deadline expires while waiting for an HTTP/2 stream slot.
/// Verifies call aborts with DEADLINE_EXCEEDED without extra attempts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scenario_d_deadline_expires_waiting_for_slot_returns_deadline_exceeded() {
    struct SlotBlockingGreeter {
        started_tx: Arc<tokio::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>>,
        release_rx: Arc<tokio::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>>,
        call2_executions: Arc<AtomicUsize>,
    }

    impl Greeter for SlotBlockingGreeter {
        async fn say_hello(
            &self,
            _request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            self.call2_executions.fetch_add(1, Ordering::SeqCst);
            Ok(Response::new(reply("call2_done")))
        }

        async fn client_hello(
            &self,
            request: Request<Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            let mut inbound = request.into_inner();
            if let Some(_msg) = inbound.message().await? {
                if let Some(tx) = self.started_tx.lock().await.take() {
                    let _ = tx.send(());
                }
                if let Some(rx) = self.release_rx.lock().await.take() {
                    let _ = rx.await;
                }
            }
            Ok(Response::new(reply("call1_done")))
        }

        async fn server_hello(
            &self,
            _request: Request<HelloRequest>,
        ) -> Result<Response<Streaming<HelloReply>>, Status> {
            Err(Status::unimplemented("unused"))
        }
    }

    let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let call2_executions = Arc::new(AtomicUsize::new(0));

    let greeter = SlotBlockingGreeter {
        started_tx: Arc::new(tokio::sync::Mutex::new(Some(started_tx))),
        release_rx: Arc::new(tokio::sync::Mutex::new(Some(release_rx))),
        call2_executions: Arc::clone(&call2_executions),
    };

    // Server limits concurrent streams per connection to 1:
    let (addr, _guard) = serve(greeter, ServerConfig::new().max_concurrent_streams(1))
        .await
        .expect("serve");

    let channel = Channel::connect_with(addr, ChannelConfig::new().connections(1))
        .await
        .expect("connect");
    let client = GreeterClient::new(channel);

    // Call 1: occupies the sole stream slot by sending on an active stream without half-closing
    let (tx1, call1) = client.client_hello(Request::new(()));
    let call1_task = tokio::spawn(call1);
    tx1.send(req("call1_blocking")).await.expect("send msg 1");

    // Wait until Call 1 is active on the server
    started_rx.await.expect("call 1 started");

    // Call 2: issued on the same connection, needs a stream slot, but cap is 1 and stream 1 is active
    let mut req2 = Request::new(req("call2"));
    req2.set_timeout(Duration::from_millis(50));
    let call2_result = client.say_hello(req2).await;

    // Call 2 must fail with DeadlineExceeded while waiting for a stream slot
    assert!(
        call2_result.is_err(),
        "Expected call 2 to fail with deadline exceeded"
    );
    let status2 = call2_result.unwrap_err();
    assert_eq!(status2.code(), Code::DeadlineExceeded);

    // Release Call 1 to complete cleanly
    let _ = release_tx.send(());
    tx1.close();
    let call1_result = call1_task.await.expect("call 1 task").expect("call 1 ok");
    assert_eq!(name_of(call1_result.get_ref()), "call1_done");

    // Call 2 was never executed on the server
    assert_eq!(
        call2_executions.load(Ordering::SeqCst),
        0,
        "Call 2 must not have executed on server after slot wait timed out"
    );
}
