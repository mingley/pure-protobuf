//! Native kernel message-size caps: oversize is RESOURCE_EXHAUSTED.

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

use common::{Echo, name_of, req};
use pbrs_grpc::hello::{GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Status};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

const SAY_HELLO: &str = "/helloworld.Greeter/SayHello";
const OVERSIZE: &str = "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";
const LIMIT: usize = 8;
const UNDER: usize = 1024;

async fn spawn(
    server_max_dec: Option<usize>,
    server_max_enc: Option<usize>,
) -> Result<(SocketAddr, Channel), Status> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .map_err(|e| Status::unavailable(e.to_string()))?;
    let addr = listener
        .local_addr()
        .map_err(|e| Status::unavailable(e.to_string()))?;
    drop(tokio::spawn(async move {
        let mut srv = GreeterServer::new(Echo);
        if let Some(n) = server_max_dec {
            srv = srv.max_decoding_message_size(n);
        }
        if let Some(n) = server_max_enc {
            srv = srv.max_encoding_message_size(n);
        }
        srv.serve_listener(listener).await.ok();
    }));
    let mut last = Status::unavailable("connect");
    for _ in 0..80 {
        match Channel::connect(addr).await {
            Ok(ch) => return Ok((addr, ch)),
            Err(e) => {
                last = e;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    Err(last)
}

fn assert_exhausted(err: &Status) {
    assert_eq!(err.code(), Code::ResourceExhausted, "{err}");
}

async fn echo_under(client: &GreeterClient) {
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
    assert!(stream.message().await.expect("end").is_none());

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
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
}

async fn oversize_unary(client: &GreeterClient) {
    match client.say_hello(Request::new(req(OVERSIZE))).await {
        Err(err) => assert_exhausted(&err),
        Ok(_) => panic!("oversize unary must fail"),
    }
}

async fn oversize_server_stream(client: &GreeterClient) {
    match client.server_hello(Request::new(req(OVERSIZE))).await {
        Err(err) => assert_exhausted(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_exhausted(&err),
            Ok(_) => panic!("oversize server-stream must fail"),
        },
    }
}

async fn oversize_client_stream_send(client: &GreeterClient) {
    let (tx, call) = client.client_hello(Request::new(()));
    let err = tx.send(req(OVERSIZE)).await.expect_err("send");
    assert_exhausted(&err);
    drop(call);
}

async fn oversize_client_stream_call(client: &GreeterClient) {
    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req(OVERSIZE)).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_exhausted(&err),
        Ok(_) => panic!("oversize client-stream call must fail"),
    }
}

async fn oversize_bidi_send(client: &GreeterClient) {
    let (tx, call) = client.stream_hello(Request::new(()));
    let err = tx.send(req(OVERSIZE)).await.expect_err("send");
    assert_exhausted(&err);
    drop(call);
}

async fn oversize_bidi_call_or_item(client: &GreeterClient) {
    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req(OVERSIZE)).await.expect("send");
    tx.close();
    match call.await {
        Err(err) => assert_exhausted(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_exhausted(&err),
            Ok(_) => panic!("oversize bidi must fail"),
        },
    }
}

async fn oversize_outbound_every_shape(client: &GreeterClient) {
    oversize_unary(client).await;
    oversize_server_stream(client).await;
    oversize_client_stream_send(client).await;
    oversize_bidi_send(client).await;
}

async fn oversize_after_send_every_shape(client: &GreeterClient) {
    oversize_unary(client).await;
    oversize_server_stream(client).await;
    oversize_client_stream_call(client).await;
    oversize_bidi_call_or_item(client).await;
}

#[tokio::test]
async fn under_limit_unary_still_works() {
    let (_addr, ch) = spawn(None, None).await.expect("spawn");
    let client = GreeterClient::new(ch)
        .max_decoding_message_size(UNDER)
        .max_encoding_message_size(UNDER);
    echo_under(&client).await;
}

#[tokio::test]
async fn oversize_outbound_is_resource_exhausted() {
    let (_addr, ch) = spawn(None, None).await.expect("spawn");
    let client = GreeterClient::new(ch).max_encoding_message_size(LIMIT);
    oversize_outbound_every_shape(&client).await;
}

#[tokio::test]
async fn oversize_inbound_is_resource_exhausted() {
    let (_addr, ch) = spawn(None, None).await.expect("spawn");
    let client = GreeterClient::new(ch).max_decoding_message_size(LIMIT);
    oversize_after_send_every_shape(&client).await;
}

#[tokio::test]
async fn channel_oversize_outbound_is_resource_exhausted() {
    let (_addr, ch) = spawn(None, None).await.expect("spawn");
    let ch = ch.max_encoding_message_size(LIMIT);
    match ch
        .unary::<HelloRequest, HelloReply>(SAY_HELLO, Request::new(req(OVERSIZE)))
        .await
    {
        Err(err) => assert_exhausted(&err),
        Ok(_) => panic!("channel outbound must fail"),
    }
}

#[tokio::test]
async fn server_oversize_decode_is_resource_exhausted() {
    let (_addr, ch) = spawn(Some(LIMIT), None).await.expect("spawn");
    let client = GreeterClient::new(ch);
    oversize_after_send_every_shape(&client).await;
}

#[tokio::test]
async fn server_oversize_encode_is_resource_exhausted() {
    let (_addr, ch) = spawn(None, Some(LIMIT)).await.expect("spawn");
    let client = GreeterClient::new(ch);
    oversize_after_send_every_shape(&client).await;
}

#[tokio::test]
async fn client_stream_oversize_send_is_resource_exhausted() {
    let (_addr, ch) = spawn(None, None).await.expect("spawn");
    let client = GreeterClient::new(ch).max_encoding_message_size(LIMIT);
    oversize_client_stream_send(&client).await;
}

/// Messages around the DATA frame and send buffer limits arrive intact and in
/// order, while calls share and reuse the connection's buffers.
#[tokio::test]
async fn large_messages_survive_every_way_of_splitting_them() {
    const MIB: usize = 1024 * 1024;
    // Most other implementations take frames of 16 KiB.
    let limits = [
        (100 * 1024, 1 << 20, 3),
        (400 * 1024, 1 << 20, 3),
        (MIB, 1 << 20, 3),
        (MIB, 1 << 14, 3),
        (MIB, 1 << 14, 1),
        (4 * MIB, 100_000, 1),
    ];
    for (send_buffer, frame, calls) in limits {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("address");
        let server = tokio::spawn(
            GreeterServer::new(Echo)
                .max_send_buffer_size(send_buffer)
                .max_frame_size(frame)
                .serve_listener(listener),
        );
        let config = pbrs_grpc::ChannelConfig::new()
            .max_send_buffer_size(send_buffer)
            .max_frame_size(frame);
        let channel = Channel::connect_with(addr, config).await.expect("connect");
        let calls = (0..calls).map(|call| {
            let client = GreeterClient::new(channel.clone());
            async move {
                let sizes = [
                    MIB - 8,
                    MIB,
                    128 * 1024,
                    300 * 1024,
                    MIB + 64 * 1024,
                    3 * MIB + 1,
                    5,
                ];
                let names: Vec<String> = sizes
                    .iter()
                    .enumerate()
                    .map(|(i, size)| {
                        let pattern = format!("{call}-{i}-");
                        pattern.chars().cycle().take(*size).collect()
                    })
                    .collect();
                let (tx, reply) = client.stream_hello(Request::new(()));
                let send = async {
                    for name in &names {
                        tx.send(req(name)).await.expect("send");
                    }
                    tx.close();
                };
                let receive = async {
                    let mut replies = reply.await.expect("bidi").into_inner();
                    for name in &names {
                        let reply = replies.message().await.expect("reply").expect("message");
                        assert!(name_of(&reply) == *name, "{} bytes differ", name.len());
                    }
                    assert!(replies.message().await.expect("end").is_none());
                };
                tokio::join!(send, receive);
            }
        });
        tokio::time::timeout(
            Duration::from_secs(60),
            futures_util::future::join_all(calls),
        )
        .await
        .expect("calls finish");
        server.abort();
    }
}
