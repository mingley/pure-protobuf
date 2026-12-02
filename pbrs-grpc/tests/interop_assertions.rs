//! Assertions for gRPC interop test case behavior and failure modes.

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

use pbrs_grpc::interop_cases::{cancel_after_first_response, connect, run_case};
use pbrs_grpc::testing::{
    Empty, InteropTestService, Payload, ResponseParameters, SimpleRequest, SimpleResponse,
    StreamingInputCallRequest, StreamingInputCallResponse, StreamingOutputCallRequest,
    StreamingOutputCallResponse, TestService, TestServiceClient, TestServiceServer,
};
use pbrs_grpc::{Code, Request, Response, Status, Streaming};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

struct ServerGuard(JoinHandle<()>);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn spawn_test_server<S: TestService>(service: S) -> (SocketAddr, ServerGuard) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        TestServiceServer::new(service)
            .serve_listener(listener)
            .await
            .ok();
    });
    (addr, ServerGuard(handle))
}

async fn connect_client(addr: SocketAddr) -> TestServiceClient {
    let mut last = Status::unavailable("connect");
    for _ in 0..80 {
        match connect(addr).await {
            Ok(client) => return client,
            Err(e) => {
                last = e;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect to {addr}: {last}");
}

fn output_request(sizes: &[i32]) -> Request<StreamingOutputCallRequest> {
    let mut request = StreamingOutputCallRequest::new();
    for &size in sizes {
        let mut parameter = ResponseParameters::new();
        parameter.set_size(size);
        request.response_parameters_mut().push(parameter);
    }
    Request::new(request)
}

/// Queues a response and clean EOF before the client can cancel.
struct CleanEofAfterFirstResponseService;

impl TestService for CleanEofAfterFirstResponseService {
    async fn full_duplex_call(
        &self,
        _request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        let mut msg = StreamingOutputCallResponse::new();
        let mut p = Payload::new();
        p.set_body(vec![0u8; 10]);
        msg.set_payload(p);
        tx.send(msg).await.ok();
        // Close the stream cleanly (EOF) before returning the response stream
        // so that message and trailers are batched together onto the wire.
        drop(tx);
        Ok(Response::new(stream))
    }
}

/// Queues two responses before the client can cancel.
struct ExtraMessageAfterFirstResponseService;

impl TestService for ExtraMessageAfterFirstResponseService {
    async fn full_duplex_call(
        &self,
        _request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        let mut msg1 = StreamingOutputCallResponse::new();
        let mut p1 = Payload::new();
        p1.set_body(vec![0u8; 31415]);
        msg1.set_payload(p1);
        tx.send(msg1).await.ok();

        // Send a second message before returning response stream so both are queued.
        let mut msg2 = StreamingOutputCallResponse::new();
        let mut p2 = Payload::new();
        p2.set_body(vec![0u8; 31415]);
        msg2.set_payload(p2);
        tx.send(msg2).await.ok();
        Ok(Response::new(stream))
    }
}

/// A mock server that correctly propagates cancellation by watching inbound for
/// the client reset and failing the response stream with CANCELLED.
struct PropagatingMockService;

impl TestService for PropagatingMockService {
    async fn full_duplex_call(
        &self,
        request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            if let Ok(Some(_req)) = inbound.message().await {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; 31415]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
                if let Err(st) = inbound.message().await {
                    tx.fail(st).await;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

#[tokio::test]
async fn cancel_after_first_response_succeeds_with_interop_server() {
    let (addr, _guard) = spawn_test_server(InteropTestService).await;
    let client = connect_client(addr).await;

    let res = cancel_after_first_response(&client).await;
    assert!(
        res.is_ok(),
        "expected cancel_after_first_response to succeed on InteropTestService, got: {res:?}"
    );

    let res_run_case = run_case(&client, "cancel_after_first_response").await;
    assert!(
        res_run_case.is_ok(),
        "expected run_case(cancel_after_first_response) to succeed, got: {res_run_case:?}"
    );
}

#[tokio::test]
async fn cancel_after_first_response_succeeds_with_propagating_server() {
    let (addr, _guard) = spawn_test_server(PropagatingMockService).await;
    let client = connect_client(addr).await;

    let res = cancel_after_first_response(&client).await;
    assert!(
        res.is_ok(),
        "expected cancel_after_first_response to succeed on propagating server, got: {res:?}"
    );
}

#[tokio::test]
async fn cancel_after_first_response_precedes_queued_clean_eof() {
    let (addr, _guard) = spawn_test_server(CleanEofAfterFirstResponseService).await;
    let client = connect_client(addr).await;

    let res = cancel_after_first_response(&client).await;
    // Peer completion can already be buffered when the client cancels. The
    // locally cancelled reader must still return CANCELLED before observing EOF.
    assert!(
        res.is_ok(),
        "local cancellation must precede queued EOF: {res:?}"
    );

    let client2 = connect_client(addr).await;
    let run_res = run_case(&client2, "cancel_after_first_response").await;
    assert!(run_res.is_ok(), "run_case cancellation: {run_res:?}");
}

#[tokio::test]
async fn cancel_after_first_response_precedes_queued_extra_messages() {
    let (addr, _guard) = spawn_test_server(ExtraMessageAfterFirstResponseService).await;
    let client = connect_client(addr).await;

    let res = cancel_after_first_response(&client).await;
    assert!(
        res.is_ok(),
        "local cancellation must precede queued messages: {res:?}"
    );

    let client2 = connect_client(addr).await;
    let run_res = run_case(&client2, "cancel_after_first_response").await;
    assert!(run_res.is_ok(), "run_case cancellation: {run_res:?}");
}

#[tokio::test]
async fn cancel_after_first_response_requires_a_first_response() {
    let (addr, _guard) = spawn_test_server(DuplexMissingStatusService).await;
    let client = connect_client(addr).await;
    for result in [
        cancel_after_first_response(&client).await,
        run_case(&client, "cancel_after_first_response").await,
    ] {
        let status = result.expect_err("missing first response must fail the case");
        assert_eq!(status.code(), Code::Internal);
        assert!(status.message().contains("missing first response"));
    }
}

#[tokio::test]
async fn cancel_after_first_response_preserves_peer_errors_before_the_first_response() {
    let (addr, _guard) = spawn_test_server(DuplexWrongStatusService).await;
    let client = connect_client(addr).await;
    for result in [
        cancel_after_first_response(&client).await,
        run_case(&client, "cancel_after_first_response").await,
    ] {
        let status = result.expect_err("peer failure must not pass as client cancellation");
        assert_eq!(status.code(), Code::NotFound);
        assert_eq!(status.message(), "nope");
    }
}

#[tokio::test]
async fn cancel_after_first_response_resets_the_peer_while_stream_handles_stay_alive() {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (reset_tx, mut reset_rx) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        // Observe the wire with the independently locked registry h2 backend.
        let mut connection = h2::server::handshake(server_io)
            .await
            .expect("raw peer handshake");
        let (_request, mut respond) = connection
            .accept()
            .await
            .expect("one request")
            .expect("valid request");
        let mut response = respond
            .send_response(
                http::Response::builder()
                    .header("content-type", "application/grpc")
                    .body(())
                    .expect("response headers"),
                false,
            )
            .expect("send headers");
        // An empty protobuf response with its gRPC length prefix. Keep the
        // response open: no trailers, half-close, or server completion can
        // produce the cancellation acknowledgment below.
        response
            .send_data(bytes::Bytes::from_static(&[0; 5]), false)
            .expect("first response message");
        let reason = tokio::select! {
            reason = std::future::poll_fn(|cx| response.poll_reset(cx)) => {
                reason.expect("peer received RST_STREAM")
            }
            incoming = connection.accept() => {
                panic!("connection ended or received another request before reset: {incoming:?}");
            }
        };
        reset_tx.send(reason).expect("reset observer is waiting");
    });
    let _guard = ServerGuard(peer);
    let channel = pbrs_grpc::Channel::from_io(client_io, "localhost")
        .await
        .expect("client handshake");
    let client = TestServiceClient::new(channel);
    let (sender, call) = client.full_duplex_call(Request::new(()));
    let handle = call.handle();
    sender
        .send(StreamingOutputCallRequest::new())
        .await
        .expect("send request");
    let mut responses = call.await.expect("response headers").into_inner();
    assert!(responses.message().await.expect("first response").is_some());
    assert!(matches!(
        reset_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    handle.cancel();
    let reason = tokio::time::timeout(Duration::from_secs(2), &mut reset_rx)
        .await
        .expect("explicit cancellation must reach the peer")
        .expect("peer reset acknowledgment");
    assert_eq!(reason, h2::Reason::CANCEL);
    // Read only after the peer acknowledged RST. Dropping a handle or reading
    // a terminal response must not be what makes the wire observer succeed.
    assert_eq!(
        responses
            .message()
            .await
            .expect_err("cancelled response")
            .code(),
        Code::Cancelled
    );
    drop((responses, sender, client));
}

// --- Mock services for asserting failure modes ---

struct CorruptPayloadUnaryService;

impl TestService for CorruptPayloadUnaryService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.into_inner().response_size()).unwrap_or(0);
        let mut msg = SimpleResponse::new();
        let mut p = Payload::new();
        p.set_body(vec![0x7f; size]);
        msg.set_payload(p);
        Ok(Response::new(msg))
    }
}

struct WrongPayloadLengthUnaryService;

impl TestService for WrongPayloadLengthUnaryService {
    async fn unary_call(
        &self,
        _request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let mut msg = SimpleResponse::new();
        let mut p = Payload::new();
        p.set_body(vec![0u8; 128]);
        msg.set_payload(p);
        Ok(Response::new(msg))
    }
}

struct WrongAggregatedSizeStreamingInputService;

impl TestService for WrongAggregatedSizeStreamingInputService {
    async fn streaming_input_call(
        &self,
        request: Request<Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        let mut inbound = request.into_inner();
        while inbound.message().await?.is_some() {}
        let mut resp = StreamingInputCallResponse::new();
        resp.set_aggregated_payload_size(12345);
        Ok(Response::new(resp))
    }
}

struct WrongLengthsServerStreamingService;

impl TestService for WrongLengthsServerStreamingService {
    async fn streaming_output_call(
        &self,
        _request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            for &n in &[31415, 10, 2653, 58979] {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; n]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

struct CorruptPayloadServerStreamingService;

impl TestService for CorruptPayloadServerStreamingService {
    async fn streaming_output_call(
        &self,
        _request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            for &n in &[31415, 9, 2653, 58979] {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0xAA; n]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

struct WrongCountServerStreamingService;

impl TestService for WrongCountServerStreamingService {
    async fn streaming_output_call(
        &self,
        _request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            for &n in &[31415, 9] {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; n]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

struct WrongLengthPingPongService;

impl TestService for WrongLengthPingPongService {
    async fn full_duplex_call(
        &self,
        request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            while let Ok(Some(_req)) = inbound.message().await {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; 10]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

struct CorruptPayloadPingPongService;

impl TestService for CorruptPayloadPingPongService {
    async fn full_duplex_call(
        &self,
        request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            while let Ok(Some(req)) = inbound.message().await {
                let size = req
                    .response_parameters()
                    .get(0)
                    .map(|p| p.size())
                    .unwrap_or(0);
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0xBE; usize::try_from(size).unwrap_or(0)]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

struct ExtraMessageEmptyStreamService;

impl TestService for ExtraMessageEmptyStreamService {
    async fn full_duplex_call(
        &self,
        _request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        let mut msg = StreamingOutputCallResponse::new();
        let mut p = Payload::new();
        p.set_body(vec![0u8; 10]);
        msg.set_payload(p);
        tx.send(msg).await.ok();
        Ok(Response::new(stream))
    }
}

struct LeakedTrailingMetadataService;

impl TestService for LeakedTrailingMetadataService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        if let Some(init) = request.metadata().get("x-grpc-test-echo-initial") {
            resp.metadata_mut()
                .insert("x-grpc-test-echo-initial", init)
                .ok();
        }
        if let Some(tb) = request.metadata().get_bin("x-grpc-test-echo-trailing-bin") {
            resp.metadata_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &tb)
                .ok();
            resp.trailers_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &tb)
                .ok();
        }
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        Ok(resp)
    }
}

struct MissingTrailingMetadataService;

impl TestService for MissingTrailingMetadataService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        if let Some(init) = request.metadata().get("x-grpc-test-echo-initial") {
            resp.metadata_mut()
                .insert("x-grpc-test-echo-initial", init)
                .ok();
        }
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        Ok(resp)
    }
}

struct WrongStatusCodeService;

impl TestService for WrongStatusCodeService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let inner = request.into_inner();
        let msg = if inner.has_response_status() {
            inner.response_status().message().to_string()
        } else {
            "test status message".to_string()
        };
        Err(Status::new(Code::InvalidArgument, msg))
    }
}

struct WrongStatusMessageService;

impl TestService for WrongStatusMessageService {
    async fn unary_call(
        &self,
        _request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        Err(Status::new(Code::Unknown, "completely wrong message"))
    }
}

struct UnimplementedReturnsOkService;

impl TestService for UnimplementedReturnsOkService {
    async fn unimplemented_call(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<Empty>, Status> {
        Ok(Response::new(Empty::new()))
    }
}

struct ServerCompressedUnaryFailsWhenNotCompressed;

impl TestService for ServerCompressedUnaryFailsWhenNotCompressed {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        resp.set_compress(false);
        Ok(resp)
    }
}

struct ServerCompressedStreamingFailsWhenNotCompressed;

impl TestService for ServerCompressedStreamingFailsWhenNotCompressed {
    async fn streaming_output_call(
        &self,
        request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        let inner = request.into_inner();
        let sizes: Vec<usize> = inner
            .response_parameters()
            .iter()
            .map(|p| usize::try_from(p.size()).unwrap_or(0))
            .collect();
        tokio::spawn(async move {
            for size in sizes {
                let mut msg = StreamingOutputCallResponse::new();
                let mut payload = Payload::new();
                payload.set_body(vec![0u8; size]);
                msg.set_payload(payload);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

// --- Test cases verifying assertion failures ---

#[tokio::test]
async fn large_unary_fails_on_corrupt_payload() {
    let (addr, _guard) = spawn_test_server(CorruptPayloadUnaryService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "large_unary").await;
    assert!(
        res.is_err(),
        "expected large_unary to fail on corrupt payload"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("non-zero"),
        "expected error message about non-zero bytes, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn large_unary_fails_on_wrong_length() {
    let (addr, _guard) = spawn_test_server(WrongPayloadLengthUnaryService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "large_unary").await;
    assert!(res.is_err(), "expected large_unary to fail on wrong length");
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("payload len"),
        "expected error message about payload length, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn client_streaming_fails_on_wrong_aggregated_size() {
    let (addr, _guard) = spawn_test_server(WrongAggregatedSizeStreamingInputService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "client_streaming").await;
    assert!(
        res.is_err(),
        "expected client_streaming to fail on wrong aggregated size"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("74922"),
        "expected error message mentioning 74922, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_streaming_fails_on_wrong_lengths() {
    let (addr, _guard) = spawn_test_server(WrongLengthsServerStreamingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_streaming").await;
    assert!(
        res.is_err(),
        "expected server_streaming to fail on wrong lengths"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
}

#[tokio::test]
async fn server_streaming_fails_on_corrupt_payload() {
    let (addr, _guard) = spawn_test_server(CorruptPayloadServerStreamingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_streaming").await;
    assert!(
        res.is_err(),
        "expected server_streaming to fail on corrupt payload"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("non-zero"),
        "expected error message about non-zero bytes, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_streaming_fails_on_wrong_count() {
    let (addr, _guard) = spawn_test_server(WrongCountServerStreamingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_streaming").await;
    assert!(
        res.is_err(),
        "expected server_streaming to fail on truncated stream"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
}

#[tokio::test]
async fn ping_pong_fails_on_wrong_length() {
    let (addr, _guard) = spawn_test_server(WrongLengthPingPongService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "ping_pong").await;
    assert!(res.is_err(), "expected ping_pong to fail on wrong length");
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
}

#[tokio::test]
async fn ping_pong_fails_on_corrupt_payload() {
    let (addr, _guard) = spawn_test_server(CorruptPayloadPingPongService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "ping_pong").await;
    assert!(
        res.is_err(),
        "expected ping_pong to fail on corrupt payload"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("non-zero"),
        "expected error message about non-zero bytes, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn empty_stream_fails_on_unexpected_message() {
    let (addr, _guard) = spawn_test_server(ExtraMessageEmptyStreamService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "empty_stream").await;
    assert!(
        res.is_err(),
        "expected empty_stream to fail on unexpected message"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
}

#[tokio::test]
async fn custom_metadata_joined_by_http_intermediary() {
    let (addr, _server) = spawn_test_server(InteropTestService).await;
    let tcp = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let (mut client, connection) = h2::client::handshake(tcp).await.expect("HTTP/2");
    let _driver = ServerGuard(tokio::spawn(async move {
        connection.await.expect("peer");
    }));
    let request = http::Request::post(format!("http://{addr}/grpc.testing.TestService/UnaryCall"))
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .header("x-grpc-test-echo-trailing-bin", "AQ==, Ag")
        .body(())
        .expect("request");
    let (response, mut send) = client.send_request(request, false).expect("send headers");
    send.send_data(bytes::Bytes::from_static(&[0; 5]), true)
        .expect("empty protobuf");
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut body = response.await.expect("response").into_body();
        while let Some(frame) = body.data().await {
            frame.expect("DATA");
        }
        let trailers = body.trailers().await.expect("trailers").expect("status");
        assert_eq!(trailers["grpc-status"], "0");
        assert_eq!(trailers["x-grpc-test-echo-trailing-bin"], "AQ");
    })
    .await
    .expect("unary timeout");
}

#[tokio::test]
async fn custom_metadata_fails_when_trailing_metadata_leaked_into_headers() {
    let (addr, _guard) = spawn_test_server(LeakedTrailingMetadataService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "custom_metadata").await;
    assert!(
        res.is_err(),
        "expected custom_metadata to fail when trailing-bin in headers"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("trailing-bin in headers"),
        "expected error message about trailing-bin in headers, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn custom_metadata_fails_when_trailing_metadata_missing() {
    let (addr, _guard) = spawn_test_server(MissingTrailingMetadataService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "custom_metadata").await;
    assert!(
        res.is_err(),
        "expected custom_metadata to fail when trailing-bin missing"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("missing trailing-bin trailers"),
        "expected error message about missing trailing-bin, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn status_code_and_message_fails_on_wrong_status_code() {
    let (addr, _guard) = spawn_test_server(WrongStatusCodeService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "status_code_and_message").await;
    assert!(res.is_err(), "expected failure on wrong status code");
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("status code mismatch"),
        "expected error about status code mismatch, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn status_code_and_message_fails_on_wrong_status_message() {
    let (addr, _guard) = spawn_test_server(WrongStatusMessageService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "status_code_and_message").await;
    assert!(res.is_err(), "expected failure on wrong status message");
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("status message mismatch"),
        "expected error about status message mismatch, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn special_status_message_fails_on_wrong_message() {
    let (addr, _guard) = spawn_test_server(WrongStatusMessageService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "special_status_message").await;
    assert!(
        res.is_err(),
        "expected failure on wrong special status message"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("status message mismatch"),
        "expected error about status message mismatch, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn unimplemented_method_fails_when_server_returns_ok() {
    let (addr, _guard) = spawn_test_server(UnimplementedReturnsOkService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "unimplemented_method").await;
    assert!(
        res.is_err(),
        "expected failure when unimplemented method returns OK"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("UNIMPLEMENTED"),
        "expected error mentioning UNIMPLEMENTED, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_compressed_unary_fails_when_not_compressed() {
    let (addr, _guard) = spawn_test_server(ServerCompressedUnaryFailsWhenNotCompressed).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_compressed_unary").await;
    assert!(
        res.is_err(),
        "expected failure when response is uncompressed"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("compressed"),
        "expected error mentioning compressed, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_compressed_streaming_fails_when_not_compressed() {
    let (addr, _guard) = spawn_test_server(ServerCompressedStreamingFailsWhenNotCompressed).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_compressed_streaming").await;
    assert!(
        res.is_err(),
        "expected failure when streaming response is uncompressed"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
}

// --- IO-04 mutation fixtures for the remaining asserted properties ---

struct EmptyErrorService;

impl TestService for EmptyErrorService {
    async fn empty_call(&self, _request: Request<Empty>) -> Result<Response<Empty>, Status> {
        Err(Status::invalid_argument("boom"))
    }
}

struct ExtraMessageServerStreamingService;

impl TestService for ExtraMessageServerStreamingService {
    async fn streaming_output_call(
        &self,
        _request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            for &n in &[31415, 9, 2653, 58979, 1] {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; n]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        Ok(Response::new(stream))
    }
}

struct ExtraMessagePingPongService;

impl TestService for ExtraMessagePingPongService {
    async fn full_duplex_call(
        &self,
        request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            while let Ok(Some(req)) = inbound.message().await {
                let size = req
                    .response_parameters()
                    .get(0)
                    .map(|p| p.size())
                    .unwrap_or(0);
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; usize::try_from(size.max(0)).unwrap_or(0)]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
            // Client half-closed after its expected replies: send one extra.
            let mut extra = StreamingOutputCallResponse::new();
            let mut p = Payload::new();
            p.set_body(vec![0u8; 1]);
            extra.set_payload(p);
            tx.send(extra).await.ok();
        });
        Ok(Response::new(stream))
    }
}

struct WrongInitialMetadataService;

impl TestService for WrongInitialMetadataService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        resp.metadata_mut()
            .insert("x-grpc-test-echo-initial", "wrong value")
            .ok();
        if let Some(tb) = request.metadata().get_bin("x-grpc-test-echo-trailing-bin") {
            resp.trailers_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &tb)
                .ok();
        }
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        Ok(resp)
    }
}

struct DuplexStatusExtraMessageService;

impl TestService for DuplexStatusExtraMessageService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let inner = request.into_inner();
        if inner.has_response_status() {
            let st = inner.response_status();
            return Err(Status::new(
                Code::from_i32(st.code()),
                st.message().to_string(),
            ));
        }
        Ok(Response::new(SimpleResponse::new()))
    }

    async fn full_duplex_call(
        &self,
        _request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        let mut msg = StreamingOutputCallResponse::new();
        let mut p = Payload::new();
        p.set_body(vec![0u8; 10]);
        msg.set_payload(p);
        tx.send(msg).await.ok();
        drop(tx);
        Ok(Response::new(stream))
    }
}

struct UnimplementedWrongCodeService;

impl TestService for UnimplementedWrongCodeService {
    async fn unimplemented_call(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<Empty>, Status> {
        Err(Status::not_found("wrong code"))
    }
}

struct ProbeIgnoringUnaryService;

impl TestService for ProbeIgnoringUnaryService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut msg = SimpleResponse::new();
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        msg.set_payload(p);
        Ok(Response::new(msg))
    }
}

struct ProbeIgnoringStreamingInputService;

impl TestService for ProbeIgnoringStreamingInputService {
    async fn streaming_input_call(
        &self,
        request: Request<Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        let mut inbound = request.into_inner();
        let mut total: i32 = 0;
        while let Some(m) = inbound.message().await? {
            total = total.saturating_add(i32::try_from(m.payload().body().len()).unwrap_or(0));
        }
        let mut resp = StreamingInputCallResponse::new();
        resp.set_aggregated_payload_size(total);
        Ok(Response::new(resp))
    }
}

struct WrongAggCompressedStreamingService {
    calls: std::sync::atomic::AtomicUsize,
}

impl TestService for WrongAggCompressedStreamingService {
    async fn streaming_input_call(
        &self,
        request: Request<Streaming<StreamingInputCallRequest>>,
    ) -> Result<Response<StreamingInputCallResponse>, Status> {
        let mut inbound = request.into_inner();
        while inbound.message().await?.is_some() {}
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if call == 0 {
            return Err(Status::invalid_argument("request not compressed"));
        }
        let mut resp = StreamingInputCallResponse::new();
        resp.set_aggregated_payload_size(1);
        Ok(Response::new(resp))
    }
}

struct InvertedFlagsCompressedStreamingService;

impl TestService for InvertedFlagsCompressedStreamingService {
    async fn streaming_output_call(
        &self,
        _request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            let mut first = StreamingOutputCallResponse::new();
            let mut p0 = Payload::new();
            p0.set_body(vec![0u8; 31415]);
            first.set_payload(p0);
            if tx.send(first).await.is_err() {
                return;
            }
            let mut second = StreamingOutputCallResponse::new();
            let mut p1 = Payload::new();
            p1.set_body(vec![0u8; 92653]);
            second.set_payload(p1);
            tx.send_compressed(second).await.ok();
        });
        let mut resp = Response::new(stream);
        resp.set_compress(true);
        Ok(resp)
    }
}

struct ExtraMessageCompressedStreamingService;

impl TestService for ExtraMessageCompressedStreamingService {
    async fn streaming_output_call(
        &self,
        _request: Request<StreamingOutputCallRequest>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            let mut first = StreamingOutputCallResponse::new();
            let mut p0 = Payload::new();
            p0.set_body(vec![0u8; 31415]);
            first.set_payload(p0);
            if tx.send_compressed(first).await.is_err() {
                return;
            }
            for &n in &[92653usize, 1usize] {
                let mut msg = StreamingOutputCallResponse::new();
                let mut p = Payload::new();
                p.set_body(vec![0u8; n]);
                msg.set_payload(p);
                if tx.send(msg).await.is_err() {
                    return;
                }
            }
        });
        let mut resp = Response::new(stream);
        resp.set_compress(true);
        Ok(resp)
    }
}

struct AlwaysCompressedUnaryService;

impl TestService for AlwaysCompressedUnaryService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        resp.set_compress(true);
        Ok(resp)
    }
}

#[tokio::test]
async fn empty_unary_propagates_server_error_as_final_status() {
    let (addr, _guard) = spawn_test_server(EmptyErrorService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "empty_unary").await;
    assert!(res.is_err(), "expected empty_unary to fail on server error");
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument);
    assert!(
        err.message().contains("boom"),
        "expected propagated message, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_streaming_fails_on_extra_message() {
    let (addr, _guard) = spawn_test_server(ExtraMessageServerStreamingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_streaming").await;
    assert!(
        res.is_err(),
        "expected server_streaming to fail on extra message"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("more messages than requested"),
        "expected error about extra messages, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn ping_pong_fails_on_extra_message_after_close() {
    let (addr, _guard) = spawn_test_server(ExtraMessagePingPongService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "ping_pong").await;
    assert!(
        res.is_err(),
        "expected ping_pong to fail on extra message after close"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("unexpected extra message"),
        "expected error about extra message, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn custom_metadata_fails_on_wrong_initial_value() {
    let (addr, _guard) = spawn_test_server(WrongInitialMetadataService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "custom_metadata").await;
    assert!(
        res.is_err(),
        "expected custom_metadata to fail on wrong initial value"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("missing initial metadata"),
        "expected error about initial metadata, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn status_code_and_message_duplex_fails_on_extra_message() {
    let (addr, _guard) = spawn_test_server(DuplexStatusExtraMessageService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "status_code_and_message").await;
    assert!(
        res.is_err(),
        "expected status_code_and_message to fail when duplex sends a message"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("duplex status extra message"),
        "expected error about duplex extra message, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn unimplemented_method_fails_on_wrong_code() {
    let (addr, _guard) = spawn_test_server(UnimplementedWrongCodeService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "unimplemented_method").await;
    assert!(
        res.is_err(),
        "expected failure when unimplemented method returns the wrong code"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("want UNIMPLEMENTED"),
        "expected error mentioning UNIMPLEMENTED, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn client_compressed_unary_fails_when_probe_ignored() {
    let (addr, _guard) = spawn_test_server(ProbeIgnoringUnaryService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "client_compressed_unary").await;
    assert!(
        res.is_err(),
        "expected client_compressed_unary to fail when the probe is ignored"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("probe want INVALID_ARGUMENT got ok"),
        "expected error about ignored probe, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn client_compressed_streaming_fails_when_probe_ignored() {
    let (addr, _guard) = spawn_test_server(ProbeIgnoringStreamingInputService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "client_compressed_streaming").await;
    assert!(
        res.is_err(),
        "expected client_compressed_streaming to fail when the probe is ignored"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("probe want INVALID_ARGUMENT got ok"),
        "expected error about ignored probe, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn client_compressed_streaming_fails_on_wrong_aggregated_size() {
    let (addr, _guard) = spawn_test_server(WrongAggCompressedStreamingService {
        calls: std::sync::atomic::AtomicUsize::new(0),
    })
    .await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "client_compressed_streaming").await;
    assert!(
        res.is_err(),
        "expected client_compressed_streaming to fail on wrong aggregated size"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("want 73086"),
        "expected error mentioning 73086, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_compressed_streaming_fails_on_inverted_flags() {
    let (addr, _guard) = spawn_test_server(InvertedFlagsCompressedStreamingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_compressed_streaming").await;
    assert!(
        res.is_err(),
        "expected server_compressed_streaming to fail on inverted flags"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("compressed flags"),
        "expected error about compressed flags, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_compressed_streaming_fails_on_extra_message() {
    let (addr, _guard) = spawn_test_server(ExtraMessageCompressedStreamingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_compressed_streaming").await;
    assert!(
        res.is_err(),
        "expected server_compressed_streaming to fail on extra message"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("got 3 replies"),
        "expected error about reply count, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn server_compressed_unary_fails_when_uncompressed_leg_compressed() {
    let (addr, _guard) = spawn_test_server(AlwaysCompressedUnaryService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "server_compressed_unary").await;
    assert!(
        res.is_err(),
        "expected server_compressed_unary to fail when the uncompressed leg is compressed"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("compressed flag true want false"),
        "expected error about compressed flag, got: {:?}",
        err.message()
    );
}

struct CorrectUnaryWrongDuplexInitialService;

impl TestService for CorrectUnaryWrongDuplexInitialService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        if let Some(init) = request.metadata().get("x-grpc-test-echo-initial") {
            resp.metadata_mut()
                .insert("x-grpc-test-echo-initial", init)
                .ok();
        }
        if let Some(tb) = request.metadata().get_bin("x-grpc-test-echo-trailing-bin") {
            resp.trailers_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &tb)
                .ok();
        }
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        Ok(resp)
    }

    async fn full_duplex_call(
        &self,
        request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            while let Ok(Some(_)) = inbound.message().await {}
            let mut msg = StreamingOutputCallResponse::new();
            let mut p = Payload::new();
            p.set_body(vec![0u8; 314159]);
            msg.set_payload(p);
            tx.send(msg).await.ok();
        });
        let mut resp = Response::new(stream);
        resp.metadata_mut()
            .insert("x-grpc-test-echo-initial", "wrong value")
            .ok();
        Ok(resp)
    }
}

struct CorrectUnaryMissingDuplexTrailingService;

impl TestService for CorrectUnaryMissingDuplexTrailingService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        if let Some(init) = request.metadata().get("x-grpc-test-echo-initial") {
            resp.metadata_mut()
                .insert("x-grpc-test-echo-initial", init)
                .ok();
        }
        if let Some(tb) = request.metadata().get_bin("x-grpc-test-echo-trailing-bin") {
            resp.trailers_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &tb)
                .ok();
        }
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        Ok(resp)
    }

    async fn full_duplex_call(
        &self,
        request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        tokio::spawn(async move {
            while let Ok(Some(_)) = inbound.message().await {}
            let mut msg = StreamingOutputCallResponse::new();
            let mut p = Payload::new();
            p.set_body(vec![0u8; 314159]);
            msg.set_payload(p);
            tx.send(msg).await.ok();
        });
        let mut resp = Response::new(stream);
        resp.metadata_mut()
            .insert("x-grpc-test-echo-initial", "test_initial_metadata_value")
            .ok();
        Ok(resp)
    }
}

struct LeakedInitialMetadataService;

impl TestService for LeakedInitialMetadataService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let size = usize::try_from(request.get_ref().response_size()).unwrap_or(0);
        let mut resp = Response::new(SimpleResponse::new());
        if let Some(init) = request.metadata().get("x-grpc-test-echo-initial") {
            resp.metadata_mut()
                .insert("x-grpc-test-echo-initial", init)
                .ok();
            resp.trailers_mut()
                .insert("x-grpc-test-echo-initial", init)
                .ok();
        }
        if let Some(tb) = request.metadata().get_bin("x-grpc-test-echo-trailing-bin") {
            resp.trailers_mut()
                .insert_bin("x-grpc-test-echo-trailing-bin", &tb)
                .ok();
        }
        let mut p = Payload::new();
        p.set_body(vec![0u8; size]);
        resp.get_mut().set_payload(p);
        Ok(resp)
    }
}

struct DuplexWrongStatusService;

impl TestService for DuplexWrongStatusService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let inner = request.into_inner();
        if inner.has_response_status() {
            let st = inner.response_status();
            return Err(Status::new(
                Code::from_i32(st.code()),
                st.message().to_string(),
            ));
        }
        Ok(Response::new(SimpleResponse::new()))
    }

    async fn full_duplex_call(
        &self,
        _request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        Err(Status::not_found("nope"))
    }
}

struct DuplexMissingStatusService;

impl TestService for DuplexMissingStatusService {
    async fn unary_call(
        &self,
        request: Request<SimpleRequest>,
    ) -> Result<Response<SimpleResponse>, Status> {
        let inner = request.into_inner();
        if inner.has_response_status() {
            let st = inner.response_status();
            return Err(Status::new(
                Code::from_i32(st.code()),
                st.message().to_string(),
            ));
        }
        Ok(Response::new(SimpleResponse::new()))
    }

    async fn full_duplex_call(
        &self,
        _request: Request<Streaming<StreamingOutputCallRequest>>,
    ) -> Result<Response<Streaming<StreamingOutputCallResponse>>, Status> {
        let (_tx, stream) = Streaming::channel(8);
        Ok(Response::new(stream))
    }
}

#[tokio::test]
async fn custom_metadata_duplex_fails_on_wrong_initial_value() {
    let (addr, _guard) = spawn_test_server(CorrectUnaryWrongDuplexInitialService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "custom_metadata").await;
    assert!(
        res.is_err(),
        "expected custom_metadata duplex to fail on wrong initial value"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("missing initial metadata"),
        "expected error about initial metadata, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn custom_metadata_duplex_fails_when_trailing_missing() {
    let (addr, _guard) = spawn_test_server(CorrectUnaryMissingDuplexTrailingService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "custom_metadata").await;
    assert!(
        res.is_err(),
        "expected custom_metadata duplex to fail when trailing is missing"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("missing trailing-bin trailers"),
        "expected error about missing trailing-bin, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn custom_metadata_fails_when_initial_metadata_leaked_into_trailers() {
    let (addr, _guard) = spawn_test_server(LeakedInitialMetadataService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "custom_metadata").await;
    assert!(
        res.is_err(),
        "expected custom_metadata to fail when initial metadata leaks into trailers"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message()
            .contains("initial metadata leaked into trailers"),
        "expected error about leaked initial metadata, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn status_code_and_message_duplex_fails_on_wrong_status() {
    let (addr, _guard) = spawn_test_server(DuplexWrongStatusService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "status_code_and_message").await;
    assert!(
        res.is_err(),
        "expected status_code_and_message to fail when duplex returns the wrong status"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("status code mismatch"),
        "expected error about status code mismatch, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn status_code_and_message_duplex_fails_when_status_missing() {
    let (addr, _guard) = spawn_test_server(DuplexMissingStatusService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "status_code_and_message").await;
    assert!(
        res.is_err(),
        "expected status_code_and_message to fail when duplex status is missing"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("duplex status missing"),
        "expected error about missing duplex status, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn special_status_message_fails_on_wrong_code() {
    let (addr, _guard) = spawn_test_server(WrongStatusCodeService).await;
    let client = connect_client(addr).await;
    let res = run_case(&client, "special_status_message").await;
    assert!(
        res.is_err(),
        "expected failure on wrong special status code"
    );
    let err = res.unwrap_err();
    assert_eq!(err.code(), Code::Internal);
    assert!(
        err.message().contains("status code mismatch"),
        "expected error about status code mismatch, got: {:?}",
        err.message()
    );
}

#[tokio::test]
async fn interop_sample_rejects_negative_and_oversize_response_bodies() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, _guard) = spawn_test_server(InteropTestService).await;
        let client = connect_client(addr).await;
        let cap =
            i32::try_from(pbrs_grpc::DEFAULT_MAX_DECODING_MESSAGE_SIZE).expect("4 MiB fits i32");

        for (size, code) in [
            (-1, Code::InvalidArgument),
            (i32::MIN, Code::InvalidArgument),
            (cap + 1, Code::ResourceExhausted),
            (i32::MAX, Code::ResourceExhausted),
        ] {
            let mut request = SimpleRequest::new();
            request.set_response_size(size);
            let err = client
                .unary_call(Request::new(request))
                .await
                .expect_err("invalid unary response size must fail");
            assert_eq!(err.code(), code, "{size}: {err}");

            let err = client
                .streaming_output_call(output_request(&[size]))
                .await
                .expect_err("invalid first streamed size must fail");
            assert_eq!(err.code(), code, "{size}: {err}");
        }

        let mut cacheable = SimpleRequest::new();
        cacheable.set_response_size(-1);
        let err = client
            .cacheable_unary_call(Request::new(cacheable))
            .await
            .expect_err("cacheable unary uses the same validation");
        assert_eq!(err.code(), Code::InvalidArgument);

        let mut valid = SimpleRequest::new();
        valid.set_response_size(314159);
        let reply = client
            .unary_call(Request::new(valid))
            .await
            .expect("official response size remains valid");
        assert_eq!(reply.get_ref().payload().body().len(), 314159);
    })
    .await
    .expect("bounded invalid-size TestService case");
}

#[tokio::test]
async fn interop_sample_preserves_prior_replies_then_sends_error_trailers() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, _guard) = spawn_test_server(InteropTestService).await;
        let client = connect_client(addr).await;
        let cap =
            i32::try_from(pbrs_grpc::DEFAULT_MAX_DECODING_MESSAGE_SIZE).expect("4 MiB fits i32");

        for (size, code) in [
            (-1, Code::InvalidArgument),
            (cap + 1, Code::ResourceExhausted),
        ] {
            let response = client
                .streaming_output_call(output_request(&[8, size]))
                .await
                .expect("valid first reply opens stream");
            let mut stream = response.into_inner();
            let first = stream
                .message()
                .await
                .expect("first reply")
                .expect("valid reply before error");
            assert_eq!(first.payload().body().len(), 8);
            let err = stream
                .message()
                .await
                .expect_err("later invalid size must produce non-OK trailers");
            assert_eq!(err.code(), code, "{size}: {err}");
        }

        let (tx, call) = client.full_duplex_call(Request::new(()));
        tx.send(output_request(&[8]).into_inner())
            .await
            .expect("first request");
        tx.send(output_request(&[-1]).into_inner())
            .await
            .expect("invalid second request reaches service");
        tx.close();
        let response = call.await.expect("duplex response headers");
        let mut stream = response.into_inner();
        let first = stream
            .message()
            .await
            .expect("first duplex reply")
            .expect("valid duplex reply");
        assert_eq!(first.payload().body().len(), 8);
        let err = stream
            .message()
            .await
            .expect_err("invalid later duplex request must reach trailers");
        assert_eq!(err.code(), Code::InvalidArgument);
    })
    .await
    .expect("bounded partial-stream TestService case");
}

#[tokio::test]
async fn interop_sample_aggregates_valid_input_without_saturation() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, _guard) = spawn_test_server(InteropTestService).await;
        let client = connect_client(addr).await;
        let (tx, call) = client.streaming_input_call(Request::new(()));
        for size in [7, 11] {
            let mut request = StreamingInputCallRequest::new();
            let mut payload = Payload::new();
            payload.set_body(vec![0u8; size]);
            request.set_payload(payload);
            tx.send(request).await.expect("streamed input");
        }
        tx.close();
        let reply = call.await.expect("aggregate response");
        assert_eq!(reply.get_ref().aggregated_payload_size(), 18);
    })
    .await
    .expect("bounded streaming-input TestService case");
}

#[tokio::test]
async fn all_cases_succeed_against_reference_interop_server() {
    let (addr, _guard) = spawn_test_server(InteropTestService).await;
    let client = connect_client(addr).await;
    let cases = [
        "empty_unary",
        "large_unary",
        "client_streaming",
        "server_streaming",
        "ping_pong",
        "empty_stream",
        "cancel_after_begin",
        "cancel_after_first_response",
        "timeout_on_sleeping_server",
        "custom_metadata",
        "status_code_and_message",
        "special_status_message",
        "unimplemented_method",
        "unimplemented_service",
        "client_compressed_unary",
        "server_compressed_unary",
        "client_compressed_streaming",
        "server_compressed_streaming",
    ];
    for c in cases {
        let res = run_case(&client, c).await;
        assert!(
            res.is_ok(),
            "expected case {c} to succeed against InteropTestService, got: {res:?}"
        );
    }
}
