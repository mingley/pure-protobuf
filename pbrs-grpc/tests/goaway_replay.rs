//! Only the peer's GOAWAY can show that a request was not processed. A
//! connection error which the client detects itself says nothing about the
//! calls that the server already received.
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "bounded raw peer regression controls"
)]

mod common;

use common::req;
use pbrs_grpc::hello::GreeterClient;
use pbrs_grpc::{Code, Request, Status};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const DATA: u8 = 0;
const SETTINGS: u8 = 4;
const GOAWAY: u8 = 7;
const END_STREAM: u8 = 1;

/// `DATA` is never valid on stream 0.
const INVALID_FRAME: &[u8] = &[0, 0, 1, DATA, 0, 0, 0, 0, 0, 0];

fn goaway(last_stream: u8, reason: u8) -> Vec<u8> {
    vec![
        0,
        0,
        8,
        GOAWAY,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        last_stream,
        0,
        0,
        0,
        reason,
    ]
}

/// Receive one whole request per connection, then answer with `fault`.
async fn faulty_peer(fault: Vec<u8>, close: bool) -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("address");
    let received = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&received);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (fault, count) = (fault.clone(), Arc::clone(&count));
            tokio::spawn(async move {
                serve_fault(socket, &fault, close, &count).await.ok();
            });
        }
    });
    (addr, received)
}

async fn serve_fault(
    mut socket: TcpStream,
    fault: &[u8],
    close: bool,
    received: &AtomicUsize,
) -> std::io::Result<()> {
    let mut preface = [0; 24];
    socket.read_exact(&mut preface).await?;
    socket
        .write_all(&[0, 0, 0, SETTINGS, 0, 0, 0, 0, 0])
        .await?;
    loop {
        let mut head = [0; 9];
        socket.read_exact(&mut head).await?;
        let length = u32::from_be_bytes([0, head[0], head[1], head[2]]);
        let mut payload = vec![0; usize::try_from(length).expect("frame length")];
        socket.read_exact(&mut payload).await?;
        if head[3] == SETTINGS && head[4] == 0 {
            socket
                .write_all(&[0, 0, 0, SETTINGS, 1, 0, 0, 0, 0])
                .await?;
        }
        if head[3] == DATA && head[4] & END_STREAM != 0 {
            received.fetch_add(1, Ordering::SeqCst);
            socket.write_all(fault).await?;
            if close {
                return socket.shutdown().await;
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Unary,
    ServerStreaming,
    ClientStreaming,
}

const SHAPES: [Shape; 3] = [Shape::Unary, Shape::ServerStreaming, Shape::ClientStreaming];

async fn call(addr: SocketAddr, shape: Shape) -> Status {
    let client = GreeterClient::connect(addr).await.expect("connect");
    let call = async {
        match shape {
            Shape::Unary => client.say_hello(Request::new(req("one"))).await.err(),
            Shape::ServerStreaming => match client.server_hello(Request::new(req("one"))).await {
                Ok(reply) => reply.into_inner().message().await.err(),
                Err(status) => Some(status),
            },
            Shape::ClientStreaming => {
                let (tx, reply) = client.client_hello(Request::new(()));
                tx.send(req("one")).await.expect("queue message");
                drop(tx);
                reply.await.err()
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .expect("the call must end")
        .expect("the peer never replies")
}

#[tokio::test]
async fn a_client_detected_connection_error_never_replays_a_received_call() {
    for shape in SHAPES {
        let (addr, received) = faulty_peer(INVALID_FRAME.to_vec(), false).await;
        let status = call(addr, shape).await;
        assert_eq!(received.load(Ordering::SeqCst), 1, "{shape:?}: {status:?}");
        assert_eq!(status.code(), Code::Unavailable, "{shape:?}: {status:?}");
    }
}

#[tokio::test]
async fn a_goaway_that_covers_the_call_never_replays_it() {
    for shape in SHAPES {
        for reason in [0, 2] {
            let (addr, received) = faulty_peer(goaway(1, reason), true).await;
            let status = call(addr, shape).await;
            assert_eq!(received.load(Ordering::SeqCst), 1, "{shape:?}: {status:?}");
        }
    }
}

/// The control: here the peer says that it ignored the call. Uploads are left
/// out because this client does not replay them after a GOAWAY.
#[tokio::test]
async fn a_goaway_that_excludes_the_call_retries_it_once() {
    for shape in [Shape::Unary, Shape::ServerStreaming] {
        let (addr, received) = faulty_peer(goaway(0, 0), false).await;
        let status = call(addr, shape).await;
        assert_eq!(received.load(Ordering::SeqCst), 2, "{shape:?}: {status:?}");
    }
}
