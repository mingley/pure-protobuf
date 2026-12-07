//! Public request-streaming client against the grpcio loopback server.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Status};
use std::{net::SocketAddr, time::Duration};
use tokio::io::AsyncReadExt;

fn msg(name: &str) -> HelloRequest {
    let mut msg = HelloRequest::new();
    msg.set_name(name.to_owned());
    msg
}
fn req<T>(value: T) -> Request<T> {
    let mut request = Request::new(value);
    request.set_timeout(Duration::from_secs(12));
    request
}
fn reply(value: &HelloReply) {
    assert_eq!(value.message().to_str().unwrap(), "ok");
}
async fn fail_unary(channel: &Channel, path: &'static str) {
    let err = channel
        .unary::<_, HelloReply>(path, req(msg("u")))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::Unavailable);
    assert_eq!(err.message(), "scripted");
}
async fn opened(address: SocketAddr) {
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    assert_eq!(socket.read_u8().await.unwrap(), b'R');
}
fn terminal(status: Status, mode: &str) {
    let code = if mode.ends_with("qualifying") {
        Code::Unavailable
    } else {
        Code::InvalidArgument
    };
    assert_eq!(status.code(), code);
    assert_eq!(status.message(), "stream-terminal");
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let addr: SocketAddr = args[1].parse().unwrap();
    let sync: SocketAddr = args[2].parse().unwrap();
    let shape = args[3].as_str();
    let mode = args[4].as_str();
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .service_config(&args[5])
        .unwrap();
    let held = mode == "held";
    let cancel = mode == "cancel";
    for _ in 0..args[6].parse::<usize>().unwrap() {
        fail_unary(&channel, "/oracle.Input/Prime").await;
    }
    if shape == "Upload" {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>("/oracle.Input/Upload", req(()));
        let cancellation = call.handle();
        let future = tokio::spawn(call);
        for value in ["a", "b"] {
            sender.send(msg(value)).await.unwrap();
        }
        sender.close();
        if held || cancel {
            opened(sync).await;
            if held {
                fail_unary(&channel, "/oracle.Input/Probe").await;
            }
            cancellation.cancel();
            assert_eq!(future.await.unwrap().unwrap_err().code(), Code::Cancelled);
        } else {
            match future.await.unwrap() {
                Ok(response) => {
                    assert!(mode.ends_with("ok"));
                    reply(response.get_ref());
                }
                Err(status) => {
                    assert!(!mode.ends_with("ok"));
                    terminal(status, mode);
                }
            }
        }
    } else {
        let (sender, call) =
            channel.bidi::<HelloRequest, HelloReply>("/oracle.Input/Bidi", req(()));
        let future = tokio::spawn(call);
        for value in ["a", "b"] {
            sender.send(msg(value)).await.unwrap();
        }
        sender.close();
        let response = future.await.unwrap();
        if mode.starts_with("trailers-") && mode.ends_with("ok") {
            let mut stream = response.unwrap().into_inner();
            assert!(stream.message().await.unwrap().is_none());
            assert!(stream.message().await.unwrap().is_none());
            fail_unary(&channel, "/oracle.Input/Probe").await;
            return;
        }
        if mode.starts_with("trailers-") {
            let status = match response {
                Err(status) => status,
                Ok(response) => response.into_inner().message().await.err().unwrap(),
            };
            terminal(status, mode);
            fail_unary(&channel, "/oracle.Input/Probe").await;
            return;
        }
        let mut stream = response.unwrap().into_inner();
        reply(&stream.message().await.unwrap().unwrap());
        if held || cancel {
            opened(sync).await;
            if held {
                fail_unary(&channel, "/oracle.Input/Probe").await;
            }
            drop(stream);
        } else if mode.ends_with("ok") {
            assert!(stream.message().await.unwrap().is_none());
            assert!(stream.message().await.unwrap().is_none());
        } else {
            terminal(stream.message().await.err().unwrap(), mode);
        }
    }
    if !held {
        fail_unary(&channel, "/oracle.Input/Probe").await;
    }
}
