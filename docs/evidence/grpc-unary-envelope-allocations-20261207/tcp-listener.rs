const LOAD_MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
#[path = "probe_payload.rs"]
mod payload;
pub mod prost_gen {
    include!("probe_message.rs");
}
pub mod native_prost_gen {
    pub use crate::prost_gen::*;
    include!("probe_stub.rs");
}
use std::sync::atomic::{AtomicUsize, Ordering};
static MAPPED: AtomicUsize = AtomicUsize::new(0);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static SIZES: AtomicUsize = AtomicUsize::new(0);
fn record_map(n: usize, b: usize) {
    ALLOCS.fetch_add(n, Ordering::Relaxed);
    SIZES.fetch_add(b, Ordering::Relaxed);
    MAPPED.fetch_add(1, Ordering::Relaxed);
}

struct TestUnary(bool);
impl native_prost_gen::TestService for TestUnary {
    async fn unary_call(
        &self,
        request: Request<prost_gen::SimpleRequest>,
    ) -> Result<Response<prost_gen::SimpleResponse>, Status> {
        if self.0 {
            let info = request
                .extensions()
                .get::<TcpConnectInfo>()
                .expect("TCP peer");
            assert_eq!(info.remote_addr(), request.remote_addr());
            assert_eq!(info.local_addr(), request.local_addr());
        }
        let request = request.into_inner();
        payload::validate_request(request.payload.as_ref().map_or(&[], |p| p.body.as_slice()))
            .map_err(Status::invalid_argument)?;
        let n = usize::try_from(request.response_size.max(0)).unwrap_or(0);
        drop(request);
        if MAPPED.load(Ordering::Relaxed) == 104 {
            println!(
                "MAPPED {} {} {}",
                MAPPED.load(Ordering::Relaxed),
                ALLOCS.load(Ordering::Relaxed),
                SIZES.load(Ordering::Relaxed)
            );
        }
        Ok(Response::new(prost_gen::SimpleResponse {
            payload: Some(prost_gen::Payload {
                body: payload::response_body(n).map_err(Status::invalid_argument)?,
                ..Default::default()
            }),
            ..Default::default()
        }))
    }
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    payload::configure(payload::Pattern::Noise, 7, 1024, 1024).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("READY addr={}", listener.local_addr().unwrap());
    Server::new(native_prost_gen::TestServiceServer::new(TestUnary(
        std::env::args().any(|arg| arg == "read"),
    )))
    .serve_listener(listener)
    .await
    .unwrap()
}
