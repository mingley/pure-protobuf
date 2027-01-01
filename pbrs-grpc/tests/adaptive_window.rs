//! Opt-in adaptive HTTP/2 receive-window coverage.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests"
)]

use pbrs_grpc::{
    Channel, ChannelConfig, InteropTestService, Payload, Request, ResponseParameters, ServerConfig,
    SimpleRequest, SizedInteropTestService, StreamingInputCallRequest, StreamingOutputCallRequest,
    TestServiceClient, TestServiceServer,
};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

const ONE_MIB: usize = 1024 * 1024;
const ONE_MIB_U32: u32 = 1024 * 1024;
const ONE_MIB_I32: i32 = 1024 * 1024;

struct ServerGuard(tokio::task::JoinHandle<()>);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn spawn(config: ServerConfig) -> (SocketAddr, ServerGuard) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        TestServiceServer::new(SizedInteropTestService::new(2 * ONE_MIB))
            .config(config)
            .serve_listener(listener)
            .await
            .ok();
    });
    (addr, ServerGuard(handle))
}

async fn connect(addr: SocketAddr, config: ChannelConfig) -> TestServiceClient {
    let mut last = None;
    for _ in 0..80 {
        match Channel::connect_with(addr, config).await {
            Ok(channel) => return TestServiceClient::new(channel),
            Err(status) => {
                last = Some(status);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("connect failed: {last:?}");
}

fn adaptive_server_config() -> ServerConfig {
    ServerConfig::new()
        .adaptive_window(true)
        .adaptive_window_max_size(ONE_MIB_U32)
        .keep_alive_interval(Duration::from_millis(20))
        .keep_alive_timeout(Duration::from_secs(2))
}

fn adaptive_channel_config() -> ChannelConfig {
    ChannelConfig::new()
        .adaptive_window(true)
        .adaptive_window_max_size(ONE_MIB_U32)
        .keep_alive_interval(Duration::from_millis(20))
        .keep_alive_timeout(Duration::from_secs(2))
}

fn unary_request(req_bytes: usize, resp_bytes: i32) -> SimpleRequest {
    let mut request = SimpleRequest::new();
    request.set_response_size(resp_bytes);
    if req_bytes > 0 {
        let mut payload = Payload::new();
        payload.set_body(vec![0u8; req_bytes]);
        request.set_payload(payload);
    }
    request
}

fn output_request(msgs: usize, resp_bytes: i32) -> StreamingOutputCallRequest {
    let mut request = StreamingOutputCallRequest::new();
    for _ in 0..msgs {
        let mut param = ResponseParameters::new();
        param.set_size(resp_bytes);
        request.response_parameters_mut().push(param);
    }
    request
}

fn input_request(req_bytes: usize) -> StreamingInputCallRequest {
    let mut request = StreamingInputCallRequest::new();
    let mut payload = Payload::new();
    payload.set_body(vec![0u8; req_bytes]);
    request.set_payload(payload);
    request
}

#[tokio::test]
async fn adaptive_client_and_server_handle_large_unary_with_keepalive() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, _guard) = spawn(adaptive_server_config()).await;
        let client = connect(addr, adaptive_channel_config()).await;
        let response = client
            .unary_call(Request::new(unary_request(ONE_MIB, ONE_MIB_I32)))
            .await
            .expect("large unary");
        assert_eq!(response.get_ref().payload().body().len(), ONE_MIB);
    })
    .await
    .expect("adaptive large unary timed out");
}

#[tokio::test]
async fn adaptive_client_and_server_handle_large_streaming_with_keepalive() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let (addr, _guard) = spawn(adaptive_server_config()).await;
        let client = connect(addr, adaptive_channel_config()).await;

        let mut inbound = client
            .streaming_output_call(Request::new(output_request(4, ONE_MIB_I32 / 4)))
            .await
            .expect("server stream")
            .into_inner();
        let mut received = 0usize;
        while let Some(message) = inbound.message().await.expect("stream item") {
            received += message.payload().body().len();
        }
        assert_eq!(received, ONE_MIB);

        let (tx, call) = client.streaming_input_call(Request::new(()));
        for _ in 0..4 {
            tx.send(input_request(ONE_MIB / 4)).await.expect("send");
        }
        tx.close();
        let response = call.await.expect("client stream");
        assert_eq!(response.get_ref().aggregated_payload_size(), ONE_MIB_I32);
    })
    .await
    .expect("adaptive streaming timed out");
}

#[tokio::test]
async fn adaptive_window_is_opt_in() {
    let fixed = ServerConfig::new();
    let adaptive = ServerConfig::new().adaptive_window(true);
    assert!(!fixed.adaptive_window_enabled());
    assert!(adaptive.adaptive_window_enabled());

    let fixed = ChannelConfig::new();
    let adaptive = ChannelConfig::new().adaptive_window(true);
    assert!(!fixed.adaptive_window_enabled());
    assert!(adaptive.adaptive_window_enabled());
}

#[tokio::test]
async fn default_fixed_window_still_serves_small_rpc() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let _guard = ServerGuard(tokio::spawn(async move {
            TestServiceServer::new(InteropTestService)
                .serve_listener(listener)
                .await
                .ok();
        }));
        let client = connect(addr, ChannelConfig::new()).await;
        let response = client
            .unary_call(Request::new(unary_request(0, 0)))
            .await
            .expect("small unary");
        assert_eq!(response.get_ref().payload().body().len(), 0);
    })
    .await
    .expect("default fixed small unary timed out");
}

#[tokio::test]
async fn unread_response_leaves_credit_for_a_sibling() {
    use bytes::Bytes;
    use futures_util::FutureExt;
    use pbrs_grpc::{CodecMessage, HelloReply, HelloRequest, codec};
    use std::future::poll_fn;

    let config = ChannelConfig::new().connections(1);
    let window = config.stream_window() as usize;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, mut calls) = tokio::sync::mpsc::channel(2);
    let _driver = ServerGuard(tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut peer = h2::server::Builder::new()
            .max_send_buffer_size(window + 1)
            .handshake::<_, Bytes>(socket)
            .await
            .unwrap();
        while let Some(Ok(request)) = peer.accept().await {
            tx.send(request).await.unwrap();
        }
    }));
    let headers = || {
        http::Response::builder()
            .header("content-type", "application/grpc")
            .body(())
            .unwrap()
    };

    tokio::time::timeout(Duration::from_secs(15), async {
        let channel = Channel::connect_with(addr, config).await.unwrap();
        let first = tokio::spawn(channel.server_streaming::<HelloRequest, HelloReply>(
            "/test.Flow/Slow",
            Request::new(HelloRequest::new()),
        ));
        let (_request, mut response) = calls.recv().await.unwrap();
        let mut slow = response.send_response(headers(), false).unwrap();

        // Ask the independent HTTP/2 peer for one byte beyond the stream
        // limit. The advertised credit must stop here, even with a larger
        // connection window and send buffer.
        slow.reserve_capacity(window + 1);
        while slow.capacity() < window {
            poll_fn(|cx| slow.poll_capacity(cx)).await.unwrap().unwrap();
        }
        assert_eq!(slow.capacity(), window);
        let mut reply = HelloReply::new();
        reply.set_message("v".repeat(ONE_MIB - 9));
        let data = codec::encode(&reply.encode_to_vec().unwrap(), false).unwrap();
        assert_eq!(data.len(), ONE_MIB);
        for _ in 0..window / ONE_MIB {
            slow.send_data(data.clone(), false).unwrap();
        }
        let mut unread = first.await.unwrap().unwrap().into_inner();
        slow.reserve_capacity(1);
        assert!(
            poll_fn(|cx| slow.poll_capacity(cx))
                .now_or_never()
                .is_none()
        );

        let sibling = tokio::spawn(channel.unary::<HelloRequest, HelloReply>(
            "/test.Flow/Fast",
            Request::new(HelloRequest::new()),
        ));
        let (_request, mut response) = calls.recv().await.unwrap();
        let mut fast = response.send_response(headers(), false).unwrap();
        fast.send_data(codec::encode(&[], false).unwrap(), false)
            .unwrap();
        let mut trailers = http::HeaderMap::new();
        trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
        fast.send_trailers(trailers).unwrap();
        sibling.await.unwrap().unwrap();

        // The slow stream still needs a read to return credit.
        assert!(
            poll_fn(|cx| slow.poll_capacity(cx))
                .now_or_never()
                .is_none()
        );
        for _ in 0..window / ONE_MIB {
            unread.message().await.unwrap().unwrap();
        }
        let returned = poll_fn(|cx| slow.poll_capacity(cx)).await.unwrap().unwrap();
        assert_eq!(returned, 1);
    })
    .await
    .expect("a sibling must finish before consuming the slow response");
}

/// Responses that nobody reads must leave room for other calls.
#[tokio::test]
async fn unread_responses_do_not_stop_other_calls() {
    let (addr, _guard) = spawn(ServerConfig::new()).await;
    let client = connect(addr, ChannelConfig::new().adaptive_window(true)).await;
    let mut unread = Vec::new();
    for _ in 0..3 {
        let request = Request::new(output_request(20, ONE_MIB_I32 / 8));
        let response = client.streaming_output_call(request).await.expect("stream");
        unread.push(response.into_inner());
    }
    for _ in 0..20 {
        let call = client.unary_call(Request::new(unary_request(1000, 10_000)));
        tokio::time::timeout(Duration::from_secs(10), call)
            .await
            .expect("blocked by responses that nobody reads")
            .expect("unary");
    }
    for mut stream in unread {
        let mut messages = 0;
        while stream.message().await.expect("message").is_some() {
            messages += 1;
        }
        assert_eq!(messages, 20);
    }
}
