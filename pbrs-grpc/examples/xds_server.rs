//! Serve a greeter as an xDS control plane directs.
//!
//! The bootstrap document needs `server_listener_resource_name_template`.
//!
//! ```text
//! GRPC_XDS_BOOTSTRAP=bootstrap.json \
//!   cargo run -p pbrs-grpc --features xds --example xds_server -- 0.0.0.0:50051
//! ```

use pbrs_grpc::xds::{ServingMode, XdsServerConfig};
use pbrs_grpc::{
    Greeter, GreeterServer, HelloReply, HelloRequest, Request, Response, Router, Status,
};
use tokio::net::TcpListener;

struct Hello;

impl Greeter for Hello {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut reply = HelloReply::new();
        reply.set_message(format!("Hello {}", request.get_ref().name()));
        Ok(Response::new(reply))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "0.0.0.0:50051".to_owned());
    let listener = TcpListener::bind(address).await?;
    let xds = XdsServerConfig::new().on_mode_change(|address, mode| match mode {
        ServingMode::Serving => println!("{address}: serving"),
        ServingMode::NotServing(why) => println!("{address}: not serving, {}", why.message()),
        _ => {}
    });
    // Replace this with your shutdown signal.
    let stop = std::future::pending();
    Router::new()
        .add_service(GreeterServer::new(Hello))
        .serve_xds(listener, stop, xds)
        .await?;
    Ok(())
}
