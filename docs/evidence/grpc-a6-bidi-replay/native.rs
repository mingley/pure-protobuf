// Public pbrs-grpc consumer. The separate socket acknowledges application observations.
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Status};
use std::{net::SocketAddr, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn request(name: &str) -> HelloRequest {
    let mut message = HelloRequest::new();
    message.set_name(name);
    message
}

fn terminal(status: Status) {
    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(status.message(), "scripted");
    println!("UNAVAILABLE");
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let channel = Channel::connect(args[1].parse::<SocketAddr>().unwrap())
        .await
        .unwrap()
        .service_config(&args[4])
        .unwrap();
    let mut gate = tokio::net::TcpStream::connect(&args[2]).await.unwrap();
    let mut req = Request::new(());
    req.set_timeout(Duration::from_secs(8));
    let (sender, call) = channel.bidi::<HelloRequest, HelloReply>("/oracle.Input/Bidi", req);
    let pending = tokio::spawn(call);
    sender.send(request("a")).await.unwrap();
    assert_eq!(gate.read_u8().await.unwrap(), b'B');
    sender.send(request("b")).await.unwrap();
    let held = match args[3].as_str() {
        "closed" => {
            sender.close();
            None
        }
        "open" => Some(sender),
        _ => panic!("unexpected producer"),
    };

    match pending.await.unwrap() {
        Err(status) => {
            println!("call-error");
            terminal(status);
        }
        Ok(response) => {
            println!("stream-returned");
            if let Some(stage) = response.metadata().get("x-stage") {
                assert_eq!(stage, "open");
                println!("headers");
                gate.write_all(b"H").await.unwrap();
            }
            let mut stream = response.into_inner();
            loop {
                match stream.message().await {
                    Ok(Some(reply)) => {
                        let value = reply.message().to_str().unwrap();
                        println!("{value}");
                        if value == "early" {
                            gate.write_all(b"M").await.unwrap();
                        }
                    }
                    Ok(None) => {
                        println!("OK");
                        break;
                    }
                    Err(status) => {
                        terminal(status);
                        break;
                    }
                }
            }
        }
    }
    drop(held);
}
