use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Status};
use std::{net::SocketAddr, time::Duration};

async fn call(addr: SocketAddr, shape: &str, config: &str) -> Result<(), Status> {
    let channel = Channel::connect(addr).await?.service_config(config)?;
    let mut msg = HelloRequest::new();
    msg.set_name("x");
    let mut req = Request::new(msg);
    req.set_timeout(Duration::from_secs(5));
    let path = "/oracle.Retry/Call";
    let reply = match shape {
        "unary" => channel
            .unary::<_, HelloReply>(path, req)
            .await?
            .into_inner(),
        "server-stream" => {
            let mut stream = channel
                .server_streaming::<_, HelloReply>(path, req)
                .await?
                .into_inner();
            let first = stream.message().await?.expect("one reply");
            assert!(stream.message().await?.is_none());
            first
        }
        _ => panic!("unknown shape"),
    };
    assert_eq!(reply.message().to_str().unwrap(), "ok");
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(call(args[1].parse().unwrap(), &args[2], &args[3]));
    match result {
        Ok(()) => println!("OK"),
        Err(err) if err.code() == Code::Unavailable && err.message() == "scripted" => {
            println!("UNAVAILABLE")
        }
        Err(err) => panic!("unexpected terminal status: {err}"),
    }
}
