//! Observe official gRPC retry counts inside generated native service handlers.

use pbrs_grpc::hello::{Greeter, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{Pushback, Request, Response, Status, Streaming};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

#[derive(Default)]
struct Peer {
    unary: AtomicU32,
    stream: AtomicU32,
}

fn refuse(request: &Request<HelloRequest>, calls: &AtomicU32, method: &str) -> Status {
    assert_eq!(request.get_ref().name().to_str().unwrap(), "x");
    let previous = request.metadata().previous_rpc_attempts();
    let attempt = calls.fetch_add(1, Ordering::Relaxed) + 1;
    println!("{method} {attempt} {previous:?}");
    let status = Status::unavailable("scripted");
    if attempt == 2 {
        status.with_retry_pushback(Pushback::Delay(Duration::from_millis(25)))
    } else {
        status
    }
}

impl Greeter for Peer {
    async fn say_hello(&self, req: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Err(refuse(&req, &self.unary, "unary"))
    }

    async fn server_hello(
        &self,
        req: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        Err(refuse(&req, &self.stream, "server-stream"))
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("{}", listener.local_addr().unwrap());
    GreeterServer::new(Peer::default())
        .serve_listener(listener)
        .await
        .unwrap();
}
