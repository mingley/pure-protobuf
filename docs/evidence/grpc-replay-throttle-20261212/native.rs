//! Send one request above the default replay cap, then probe on the same channel.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request};
use std::{net::SocketAddr, time::Duration};

fn request(size: usize) -> Request<HelloRequest> {
    let mut message = HelloRequest::new();
    message.set_name("x".repeat(size));
    let mut request = Request::new(message);
    request.set_timeout(Duration::from_secs(5));
    request
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let channel = Channel::connect(args[1].parse::<SocketAddr>().unwrap())
        .await
        .unwrap()
        .service_config(&args[2])
        .unwrap();
    let channel = if args[4] == "fits" {
        channel.max_encoding_message_size(8 * 1024 * 1024)
    } else {
        channel
    };
    // A one-byte tag and a four-byte length give a payload of 4 MiB + 1.
    let first = request(4 * 1024 * 1024 - 4);
    let status = match args[3].as_str() {
        "Prime" => channel
            .unary::<_, HelloReply>("/oracle.End/Prime", first)
            .await
            .unwrap_err(),
        "Stream" => channel
            .server_streaming::<_, HelloReply>("/oracle.End/Stream", first)
            .await
            .unwrap_err(),
        _ => panic!("unexpected method"),
    };
    assert_eq!(status.message(), "scripted");
    let probe = channel
        .unary::<_, HelloReply>("/oracle.End/Probe", request(1))
        .await
        .unwrap_err();
    assert_eq!(probe.code(), Code::Unavailable);
    assert_eq!(probe.message(), "probe");
    println!("{}", status.code() as i32);
}
