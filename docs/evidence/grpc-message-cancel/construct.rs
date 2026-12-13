//! Count allocations while constructing and dropping unpolled client calls.
use pbrs_grpc::hello::{GreeterClient, HelloRequest};
use pbrs_grpc::{Channel, Request};
use std::hint::black_box;
#[path = "../reflection-person-20261207/pool-reuse/meter.rs"]
mod meter;

fn check<T>(name: &str, make: impl Fn() -> T) {
    let run = || drop(black_box(make()));
    for _ in 0..32 {
        run();
    }
    let (calls, bytes, returned) = meter::batch(|| {
        for _ in 0..64 {
            run();
        }
    });
    assert_eq!(bytes, returned);
    assert_eq!(bytes % 64 + calls % 64, 0);
    println!("construct {name} {} {}", calls / 64, bytes / 64);
}

fn main() {
    let channel = Channel::connect_lazy("127.0.0.1:9").unwrap();
    let client = GreeterClient::new(channel);
    check("unary", || {
        client.say_hello(Request::new(HelloRequest::new()))
    });
    check("server", || {
        client.server_hello(Request::new(HelloRequest::new()))
    });
    check("upload", || client.client_hello(Request::new(())));
    check("bidi", || client.stream_hello(Request::new(())));
}
