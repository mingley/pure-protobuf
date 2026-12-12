use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, Payload, VecSink};
use pbrs_grpc::hello::{GreeterClient, HelloRequest};
use pbrs_grpc::{Channel, Request};
use std::sync::Arc;
use std::time::Duration;

const POLICY: &str = r#"{"methodConfig":[{
    "name":[{"service":"helloworld.Greeter"}],
    "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], args[1].parse::<u16>().unwrap()).into();
    let shape = args[2].parse::<u32>().unwrap();
    let retry = args[3] == "1";
    let sink = Arc::new(VecSink::new());
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .service_config(POLICY)
        .unwrap()
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ));
    let client = GreeterClient::new(channel);
    let mut request = Request::new(());
    request.set_timeout(Duration::from_secs(5));
    let mut message = HelloRequest::new();
    message.set_name("hello");
    let reply = if shape == 0 || shape == 2 {
        if shape == 0 {
            let mut single = Request::new(message);
            single.set_timeout(Duration::from_secs(5));
            client.say_hello(single).await.unwrap().into_inner()
        } else {
            let (tx, call) = client.client_hello(request);
            tx.send(message).await.unwrap();
            tx.close();
            call.await.unwrap().into_inner()
        }
    } else {
        let mut stream = if shape == 1 {
            let mut single = Request::new(message);
            single.set_timeout(Duration::from_secs(5));
            client.server_hello(single).await.unwrap().into_inner()
        } else {
            let (tx, call) = client.stream_hello(request);
            tx.send(message).await.unwrap();
            tx.close();
            call.await.unwrap().into_inner()
        };
        let reply = stream.message().await.unwrap().unwrap();
        assert!(stream.message().await.unwrap().is_none());
        reply
    };
    assert_eq!(reply.message().to_str().unwrap(), "ok");
    let records = sink.records();
    let events = records.iter().map(|r| r.entry.event).collect::<Vec<_>>();
    let trailers = records
        .iter()
        .filter_map(|r| match &r.entry.payload {
            Some(Payload::Trailer(t)) => Some(t.status_code),
            _ => None,
        })
        .collect::<Vec<_>>();
    println!("shape={shape} retry={retry} result=ok trailers={trailers:?} events={events:?}");
}
