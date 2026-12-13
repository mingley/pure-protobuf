//! Read the first copy of the trailers after a previously observed clean end.
use pbrs_grpc::hello::{GreeterClient, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Request};
use protobuf_tonic::ProtobufCodec;
use std::time::Duration;
use tokio::time::Instant;

const LIMIT: Duration = Duration::from_secs(1);

async fn completed(start: Instant, reply: HelloReply) {
    assert_eq!(reply.message().to_str().unwrap(), "reply");
    assert!(start.elapsed() < LIMIT, "did not observe EOF before expiry");
    tokio::time::sleep(LIMIT + Duration::from_millis(50)).await;
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let port = args.next().unwrap().parse::<u16>().unwrap();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let client = args.next().unwrap();
    let method = args.next().unwrap();
    let mut input = HelloRequest::new();
    input.set_name("request");

    if client == "native" {
        let channel = Channel::connect(addr).await.unwrap().timeout(LIMIT);
        let stub = GreeterClient::new(channel);
        let start = Instant::now();
        let response = match method.as_str() {
            "ServerHello" => stub.server_hello(Request::new(input)).await,
            "StreamHello" => {
                let (sender, call) = stub.stream_hello(Request::new(()));
                sender.send(input).await.unwrap();
                sender.close();
                call.await
            }
            _ => panic!("unexpected method"),
        };
        let mut stream = response.unwrap().into_inner();
        let reply = stream.message().await.unwrap().unwrap();
        assert!(stream.message().await.unwrap().is_none());
        completed(start, reply).await;
        let trailers = stream.trailers().await.unwrap();
        assert_eq!(trailers.get("x-terminal"), Some("kept"));
        assert_eq!(trailers.get_bin("x-terminal-bin").unwrap(), [0, 1, 255]);
    } else {
        assert_eq!(client, "tonic");
        let channel = tonic::transport::Endpoint::from_shared(format!("http://{addr}"))
            .unwrap()
            .connect()
            .await
            .unwrap();
        let mut stub = tonic::client::Grpc::new(channel);
        stub.ready().await.unwrap();
        let path = format!("/helloworld.Greeter/{method}").parse().unwrap();
        let codec = ProtobufCodec::<HelloRequest, HelloReply>::new();
        let start = Instant::now();
        let mut request = tonic::Request::new(input);
        request.set_timeout(LIMIT);
        let response = match method.as_str() {
            "ServerHello" => stub.server_streaming(request, path, codec).await,
            "StreamHello" => {
                stub.streaming(request.map(tokio_stream::once), path, codec)
                    .await
            }
            _ => panic!("unexpected method"),
        };
        let mut stream = response.unwrap().into_inner();
        let reply = stream.message().await.unwrap().unwrap();
        assert!(stream.message().await.unwrap().is_none());
        completed(start, reply).await;
        let trailers = stream.trailers().await.unwrap().unwrap();
        assert_eq!(trailers.get("x-terminal").unwrap(), "kept");
        assert_eq!(
            trailers
                .get_bin("x-terminal-bin")
                .unwrap()
                .to_bytes()
                .unwrap()
                .as_ref(),
            &[0, 1, 255]
        );
    }
}
