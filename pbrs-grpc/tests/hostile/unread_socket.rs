//! Peers that grant every HTTP/2 credit, then stop reading their socket.

use super::{
    FLAG_END_HEADERS, FRAME_DATA, FRAME_HEADERS, RawH2, assert_accept_loop_still_serves,
    grpc_block_for, h2_frame, hpack_literal_new,
};
use crate::common::{self, serve};
use pbrs_grpc::hello::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Request, Response, ServerConfig, Status, Streaming};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const FLAG_END_STREAM: u8 = 1;
const FRAME_SETTINGS: u8 = 4;
const FRAME_WINDOW_UPDATE: u8 = 8;
const MAX_WINDOW: u32 = 0x7fff_ffff;

/// Streams replies until the call ends, counting what it sent.
#[derive(Clone, Default)]
struct Endless {
    running: Arc<AtomicUsize>,
    sent: Arc<AtomicUsize>,
}

impl Greeter for Endless {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        common::Echo.say_hello(request).await
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        common::Echo.client_hello(request).await
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let (tx, stream) = Streaming::channel(4);
        let state = self.clone();
        state.running.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(async move {
            let part = "x".repeat(16 * 1024);
            while tx.send(common::reply(part.clone())).await.is_ok() {
                state.sent.fetch_add(1, Ordering::SeqCst);
            }
            state.running.fetch_sub(1, Ordering::SeqCst);
        });
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        common::Echo.stream_hello(request).await
    }
}

impl Endless {
    /// Wait until the socket is full and the producer has stopped.
    async fn blocked(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut last = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let sent = self.sent.load(Ordering::SeqCst);
                if sent > 0 && sent == last {
                    return;
                }
                last = sent;
            }
        })
        .await
        .expect("an unread socket must stop the producer");
        assert_eq!(self.running.load(Ordering::SeqCst), 1);
    }

    async fn finished(&self) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.running.load(Ordering::SeqCst) != 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the producer must stop with its call");
    }
}

async fn unread_call(addr: std::net::SocketAddr, timeout: Option<&[u8]>) -> RawH2 {
    let mut peer = RawH2::connect(addr).await;
    let mut settings = vec![0, 4];
    settings.extend(MAX_WINDOW.to_be_bytes());
    let mut block = grpc_block_for(&addr.to_string(), "/helloworld.Greeter/ServerHello");
    if let Some(timeout) = timeout {
        block.extend(hpack_literal_new("grpc-timeout", timeout));
    }
    let mut wire = h2_frame(FRAME_SETTINGS, 0, 0, &settings);
    let credit = (MAX_WINDOW - 65_535).to_be_bytes();
    wire.extend(h2_frame(FRAME_WINDOW_UPDATE, 0, 0, &credit));
    wire.extend(h2_frame(FRAME_HEADERS, FLAG_END_HEADERS, 1, &block));
    wire.extend(h2_frame(FRAME_DATA, FLAG_END_STREAM, 1, &[0; 5]));
    peer.write_all(&wire).await;
    peer
}

#[tokio::test]
async fn deadline_stops_a_call_blocked_on_an_unread_socket() {
    let service = Endless::default();
    let (addr, _guard) = serve(service.clone(), ServerConfig::new())
        .await
        .expect("serve");
    let _peer = unread_call(addr, Some(b"3S")).await;
    service.blocked().await;
    service.finished().await;
    assert_accept_loop_still_serves(addr).await;
}

#[tokio::test]
async fn disconnect_stops_a_call_blocked_on_an_unread_socket() {
    let service = Endless::default();
    let (addr, _guard) = serve(service.clone(), ServerConfig::new())
        .await
        .expect("serve");
    let peer = unread_call(addr, None).await;
    service.blocked().await;
    drop(peer);
    service.finished().await;
}

#[tokio::test]
async fn shutdown_grace_ends_a_connection_with_an_unread_socket() {
    let service = Endless::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(
        GreeterServer::new(service.clone())
            .max_connection_age_grace(Duration::from_millis(200))
            .serve_with_shutdown(listener, async {
                stopped.await.ok();
            }),
    );
    let _peer = unread_call(addr, None).await;
    service.blocked().await;
    stop.send(()).expect("server is running");
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("the grace period must end the drain")
        .expect("server task")
        .expect("clean shutdown");
    service.finished().await;
}
