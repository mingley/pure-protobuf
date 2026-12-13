//! Count allocator requests around a complete generated RPC against a separate grpcio process.
#[path = "support/meter.rs"]
mod meter;

use pbrs_grpc::hello::{GreeterClient, HelloRequest};
use pbrs_grpc::{Channel, Request};
use std::time::Duration;

fn main() {
    let port = std::env::args().nth(1).unwrap().parse::<u16>().unwrap();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for bidi in [false, true] {
        for body in [false, true] {
            for timed in [false, true] {
                let mut channel = runtime.block_on(Channel::connect(addr)).unwrap();
                if timed {
                    channel = channel.timeout(Duration::from_secs(1));
                }
                let client = GreeterClient::new(channel);
                let call = || {
                    runtime.block_on(async {
                        let mut input = HelloRequest::new();
                        input.set_name(if body { "body" } else { "none" });
                        let response = if bidi {
                            let (sender, call) = client.stream_hello(Request::new(()));
                            sender.send(input).await.unwrap();
                            sender.close();
                            call.await
                        } else {
                            client.server_hello(Request::new(input)).await
                        };
                        let mut replies = response.unwrap().into_inner();
                        if body {
                            let reply = replies.message().await.unwrap().unwrap();
                            assert_eq!(reply.message().to_str().unwrap(), "reply");
                        }
                        assert!(replies.message().await.unwrap().is_none());
                    })
                };
                for _ in 0..32 {
                    call();
                }
                for i in 0..128 {
                    let (allocs, bytes, freed) = meter::batch(call);
                    println!("{bidi},{body},{timed},{i},{allocs},{bytes},{freed}");
                }
            }
        }
    }
}
