use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, Payload, VecSink};
use pbrs_grpc::hello::{GreeterClient, HelloRequest};
use pbrs_grpc::{ChannelConfig, Endpoint, Request};
use std::sync::Arc;
use std::time::Duration;

const POLICY: &str = r#"{"methodConfig":[{
    "name":[{"service":"helloworld.Greeter"}],
    "hedgingPolicy":{"maxAttempts":2,"hedgingDelay":"0.500s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let first = args.next().unwrap().parse::<u16>().unwrap();
    let second = args.next().unwrap().parse::<u16>().unwrap();
    let sink = Arc::new(VecSink::new());
    let endpoints =
        [first, second].map(|p| Endpoint::from_shared(format!("http://127.0.0.1:{p}")).unwrap());
    let channel = Endpoint::balance_list(endpoints, ChannelConfig::new())
        .await
        .unwrap()
        .service_config(POLICY)
        .unwrap()
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ));
    let client = GreeterClient::new(channel);
    let mut message = HelloRequest::new();
    message.set_name("hello");
    let mut request = Request::new(message);
    request.set_timeout(Duration::from_secs(5));
    let reply = client.say_hello(request).await.unwrap().into_inner();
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
    let peers = records
        .iter()
        .filter_map(|r| {
            r.entry.peer.as_ref().map(|a| {
                (
                    r.entry.event,
                    if a.ip_port == u32::from(first) {
                        "first"
                    } else if a.ip_port == u32::from(second) {
                        "second"
                    } else {
                        "unknown"
                    },
                )
            })
        })
        .collect::<Vec<_>>();
    println!("peers={peers:?} trailers={trailers:?} events={events:?}");
}
