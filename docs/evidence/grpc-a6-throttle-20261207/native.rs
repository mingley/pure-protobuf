//! Run a sequence of unary calls sharing one native retry bucket.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request};
use std::{net::SocketAddr, time::Duration};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let addr: SocketAddr = args.next().unwrap().parse().unwrap();
    let cfg = args.next().unwrap();
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .service_config(&cfg)
        .unwrap();
    for (index, method) in args.enumerate() {
        let path = match method.as_str() {
            "Policy" => "/oracle.Throttle/Policy",
            "Plain" => "/oracle.Throttle/Plain",
            "Limit" => "/oracle.Throttle/Limit",
            _ => panic!("unknown method"),
        };
        let mut msg = HelloRequest::new();
        msg.set_name(char::from(b'a' + u8::try_from(index).unwrap()).to_string());
        let mut req = Request::new(msg);
        req.set_timeout(Duration::from_secs(3));
        match channel.unary::<_, HelloReply>(path, req).await {
            Ok(reply) => {
                assert_eq!(reply.get_ref().message().to_str().unwrap(), "ok");
                println!("OK");
            }
            Err(err) if err.message() == "scripted" => match err.code() {
                Code::InvalidArgument => println!("INVALID_ARGUMENT"),
                Code::Unavailable => println!("UNAVAILABLE"),
                code => panic!("unexpected code {code:?}"),
            },
            Err(err) => panic!("unexpected status {err:?}"),
        }
    }
}
