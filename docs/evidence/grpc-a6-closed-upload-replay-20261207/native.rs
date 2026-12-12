use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request};
use std::{net::SocketAddr, time::Duration};
use tokio::io::AsyncReadExt;

fn msg(text: &str) -> HelloRequest {
    let mut value = HelloRequest::new();
    value.set_name(text.to_owned());
    value
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let addr: SocketAddr = args[1].parse().unwrap();
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .service_config(&args[4])
        .unwrap();
    let late = args[3] == "upload";
    let channel = if late {
        channel.stream_buffer(1)
    } else {
        channel
    };
    let mut req = Request::new(());
    req.set_timeout(Duration::from_secs(8));
    let (sender, call) =
        channel.client_streaming::<HelloRequest, HelloReply>("/oracle.Input/Upload", req);
    let result = if args[3] == "preclosed" {
        for text in ["a", "b"] {
            sender.send(msg(text)).await.unwrap();
        }
        sender.close();
        call.await
    } else {
        let pending = tokio::spawn(call);
        sender.send(msg("a")).await.unwrap();
        let mut gate = tokio::net::TcpStream::connect(&args[2]).await.unwrap();
        assert_eq!(
            gate.read_u8().await.unwrap(),
            if late { b'B' } else { b'R' }
        );
        sender.send(msg("b")).await.unwrap();
        if late {
            assert_eq!(gate.read_u8().await.unwrap(), b'C');
            match sender.send(msg("c")).await {
                Ok(()) => println!("accepted"),
                Err(status) if status.code() == Code::Cancelled => println!("cancelled"),
                Err(status) => panic!("unexpected third write: {status:?}"),
            }
        }
        sender.close();
        pending.await.unwrap()
    };
    match result {
        Ok(resp) => {
            assert_eq!(resp.get_ref().message().to_str().unwrap(), "ok");
            println!("OK");
        }
        Err(err) => {
            assert_eq!(err.code(), Code::Unavailable);
            assert_eq!(err.message(), "scripted");
            println!("UNAVAILABLE");
        }
    }
}
