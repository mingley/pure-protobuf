//! Native client side of the A8 check in tests/interop/go/keepalive.

use pbrs_grpc::{Channel, ChannelConfig, Empty, Request, TestServiceClient};
use std::net::SocketAddr;
use std::time::Duration;

#[tokio::test]
#[ignore = "run (cd tests/interop/go && go run -mod=readonly ./keepalive)"]
async fn slows_down_when_told_to() -> Result<(), Box<dyn std::error::Error>> {
    let address: SocketAddr = std::env::var("PBRS_GO_KEEPALIVE_ADDR")?.parse()?;
    assert!(address.ip().is_loopback());
    let config = ChannelConfig::new()
        .keep_alive_interval(Duration::from_millis(400))
        .keep_alive_while_idle(true);
    let client = TestServiceClient::new(Channel::connect_with(address, config).await?);
    // The peer allows one PING a second and counts connections. It forgives
    // PINGs after each call, so leave time for four between calls.
    for _ in 0..6 {
        client.empty_call(Request::new(Empty::new())).await?;
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    client.empty_call(Request::new(Empty::new())).await?;
    println!("A8 native client assertions passed");
    Ok(())
}
