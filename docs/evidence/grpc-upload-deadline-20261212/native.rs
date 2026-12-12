// Build with the locked A6 consumer. Connect only to the local probe.
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::hello::{GreeterClient, HelloRequest};
use pbrs_grpc::{CancellationEvent, Channel, Code, LifecycleObserver, Request};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counter(Arc<AtomicUsize>);
impl LifecycleObserver for Counter {
    fn on_cancellation(&self, _: &CancellationEvent<'_>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], args[1].parse::<u16>().unwrap()).into();
    let sink = Arc::new(VecSink::new());
    let count = Arc::new(AtomicUsize::new(0));
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
    let channel = Channel::connect(addr)
        .await
        .unwrap()
        .observer(Counter(count.clone()))
        .binary_logger(logger);
    let client = GreeterClient::new(channel);
    let mut message = HelloRequest::new();
    message.set_name("hello");
    let (status, stream) = match args[2].as_str() {
        "ClientHello" => {
            let (tx, call) = client.client_hello(Request::new(()));
            tx.send(message).await.unwrap();
            tx.close();
            (call.await.unwrap_err(), false)
        }
        "StreamHello" => {
            let (tx, call) = client.stream_hello(Request::new(()));
            tx.send(message).await.unwrap();
            tx.close();
            match call.await {
                Ok(response) => (response.into_inner().message().await.unwrap_err(), true),
                Err(status) => (status, false),
            }
        }
        _ => panic!("unknown method"),
    };
    assert_eq!(status.code(), Code::DeadlineExceeded);
    assert_eq!(status.message(), "deadline exceeded");
    let records = sink.records();
    assert!(!records.iter().any(|r| r.entry.event == EventType::Cancel));
    let trailers: Vec<_> = records
        .iter()
        .filter_map(|r| match &r.entry.payload {
            Some(Payload::Trailer(t)) => Some(t.status_code),
            _ => None,
        })
        .collect();
    assert_eq!(trailers, [4]);
    println!(
        "{} {}",
        count.load(Ordering::Relaxed),
        if stream { "stream" } else { "call" }
    );
}
