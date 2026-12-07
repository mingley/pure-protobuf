//! Observe native retry eligibility after distinct server-streaming outcomes.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Status};
use std::{net::SocketAddr, time::Duration};

fn request() -> Request<HelloRequest> {
    let mut value = HelloRequest::new();
    value.set_name("x");
    let mut req = Request::new(value);
    req.set_timeout(Duration::from_secs(5));
    req
}

async fn unary(channel: &Channel, method: &'static str) -> Result<(), Status> {
    let reply = channel.unary::<_, HelloReply>(method, request()).await?;
    assert_eq!(reply.get_ref().message().to_str().unwrap(), "ok");
    Ok(())
}

async fn probe(channel: &Channel) {
    match unary(channel, "/oracle.End/Probe").await {
        Ok(()) => println!("OK"),
        Err(e) if e.code() == Code::Unavailable && e.message() == "scripted" => {
            println!("UNAVAILABLE")
        }
        Err(e) => panic!("unexpected probe status {e}"),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let addr: SocketAddr = args[1].parse().unwrap();
    let mode = args[2].as_str();
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .service_config(&args[3])
        .unwrap();
    for _ in 0..args[4].parse::<usize>().unwrap() {
        assert_eq!(
            unary(&channel, "/oracle.End/Prime")
                .await
                .unwrap_err()
                .code(),
            Code::Unavailable
        );
    }
    if mode == "control" {
        probe(&channel).await;
        return;
    }
    let path = if mode == "plain-ok" {
        "/oracle.End/Plain"
    } else {
        "/oracle.End/Stream"
    };
    let response = channel
        .server_streaming::<_, HelloReply>(path, request())
        .await
        .unwrap();
    assert_eq!(response.metadata().get("x-stage"), Some("opened"));
    let mut stream = response.into_inner();
    let first = stream.message().await.unwrap().unwrap();
    assert_eq!(first.message().to_str().unwrap(), "ok");
    match mode {
        "held" => {
            probe(&channel).await;
            drop(stream);
            return;
        }
        "abandon" => drop(stream),
        "ok" | "plain-ok" | "repeat-eof" => {
            assert!(stream.message().await.unwrap().is_none());
            if mode == "repeat-eof" {
                assert!(stream.message().await.unwrap().is_none());
            }
        }
        "fatal" | "qualifying" | "high-fatal" | "high-qualifying" => {
            let err = match stream.message().await {
                Err(err) => err,
                Ok(_) => panic!("expected terminal stream failure"),
            };
            let code = if mode.ends_with("fatal") {
                Code::InvalidArgument
            } else {
                Code::Unavailable
            };
            assert_eq!(err.code(), code);
            assert_eq!(err.message(), "stream-terminal");
        }
        _ => panic!("unknown mode"),
    }
    probe(&channel).await;
}
