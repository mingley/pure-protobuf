//! Call a greeter through an xDS control plane.
//!
//! ```text
//! GRPC_XDS_BOOTSTRAP=bootstrap.json \
//!   cargo run -p pbrs-grpc --features xds --example xds_client -- xds:///greeter.example
//! ```

use pbrs_grpc::resolver::ResolverConfig;
use pbrs_grpc::{Channel, GreeterClient, HelloRequest, Request};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "xds:///greeter.example".to_owned());
    // The bootstrap document comes from the environment.
    let channel = Channel::connect_uri(&target, ResolverConfig::static_only()).await?;
    let client = GreeterClient::new(channel);
    for _ in 0..10 {
        let mut request = Request::new(HelloRequest::new());
        request.set_timeout(Duration::from_secs(5));
        match client.say_hello(request).await {
            Ok(reply) => println!("{}", reply.get_ref().message()),
            Err(status) => println!("{status}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}
