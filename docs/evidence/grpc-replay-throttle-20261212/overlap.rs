//! Run the mixed-size replay probe on a single native channel.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request};
use std::{net::SocketAddr, time::Duration};

const CAP: usize = 4 * 1024 * 1024;

fn request(value: String) -> Request<HelloRequest> {
    let mut message = HelloRequest::new();
    message.set_name(value);
    let mut req = Request::new(message);
    req.set_timeout(Duration::from_secs(5));
    req
}

async fn small(channel: &Channel, name: &str, code: Code) {
    let result = channel
        .unary::<_, HelloReply>("/oracle.End/Probe", request(name.into()))
        .await;
    if code == Code::Ok {
        assert_eq!(result.unwrap().get_ref().message().to_str().unwrap(), "ok");
    } else {
        let err = result.unwrap_err();
        assert_eq!(err.code(), code);
        assert_eq!(err.message(), "probe");
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let channel = Channel::connect(args[1].parse::<SocketAddr>().unwrap())
        .await
        .unwrap()
        .service_config(&args[2])
        .unwrap();
    let channel = match args[4].as_str() {
        "local" => channel.max_encoding_message_size(CAP),
        "fits" => channel.max_encoding_message_size(2 * CAP),
        _ => channel,
    };
    let large = async {
        let first = request("x".repeat(CAP - 4));
        match args[3].as_str() {
            "Prime" => channel
                .unary::<_, HelloReply>("/oracle.End/Prime", first)
                .await
                .unwrap_err(),
            "Stream" => channel
                .server_streaming::<_, HelloReply>("/oracle.End/Stream", first)
                .await
                .unwrap_err(),
            _ => panic!("unexpected method"),
        }
    };
    let (status, ()) = tokio::join!(large, small(&channel, "a", Code::Unavailable));
    if args[4] == "local" {
        assert_eq!(status.code(), Code::ResourceExhausted);
    } else {
        assert_eq!(status.message(), "scripted");
    }
    small(&channel, "b", Code::Ok).await;
    small(&channel, "x", Code::Unavailable).await;
    small(&channel, "c", Code::Ok).await;
    small(&channel, "d", Code::Ok).await;
    small(&channel, "e", Code::Unavailable).await;
    println!("{}", status.code() as i32);
}
