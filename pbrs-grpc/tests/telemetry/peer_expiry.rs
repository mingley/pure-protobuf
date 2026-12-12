//! A selected response can outlive the deadline during a synchronous logging hook.

use super::{RecordingObserver, assert_deadline_lifecycle, req};
use pbrs_grpc::binlog::{
    BinaryLogFilter, BinaryLogger, EventType, LogRecord, Payload, Sink, VecSink,
};
use pbrs_grpc::hello::GreeterClient;
use pbrs_grpc::{Channel, Code, Request};
use std::{sync::Arc, time::Duration};

#[derive(Debug, Clone, Copy)]
enum Rpc {
    Unary,
    ServerStream,
    ClientStream,
    Bidi,
}

#[derive(Debug, Clone, Copy)]
enum Reply {
    Grpc(Code),
    Http503,
    Silent,
}

#[derive(Debug, Clone, Copy)]
enum Policy {
    Direct,
    RetryInternal,
    RetryUnavailable,
}

impl Policy {
    fn apply(self, channel: Channel) -> Channel {
        let retryable = match self {
            Self::Direct => return channel,
            Self::RetryInternal => "INTERNAL",
            Self::RetryUnavailable => "UNAVAILABLE",
        };
        let config = r#"{"methodConfig":[{
            "name":[{"service":"helloworld.Greeter"}],
            "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
            "backoffMultiplier":1,"retryableStatusCodes":["STATUS"]}}]}"#;
        channel
            .service_config(&config.replace("STATUS", retryable))
            .unwrap()
    }
}

fn trailer_code(record: &LogRecord) -> Option<u32> {
    match &record.entry.payload {
        Some(Payload::Trailer(t)) => Some(t.status_code),
        _ => None,
    }
}

#[derive(Debug)]
struct TrailerSink {
    captured: VecSink,
    delayed: bool,
}

impl Sink for TrailerSink {
    fn emit(&self, record: &LogRecord) {
        self.captured.emit(record);
        if self.delayed && trailer_code(record).is_some() {
            // The synchronous callback runs after the client has the peer status.
            // Advance the paused clock before returning, without a wall-clock race.
            let mut advance = std::pin::pin!(tokio::time::advance(Duration::from_secs(6)));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            let _advanced = advance.as_mut().poll(&mut cx);
        }
    }
}

async fn check(rpc: Rpc, reply: Reply, delayed: bool, policy: Policy, attempts: usize) {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.unwrap();
        if attempts == 2 {
            let (_request, mut respond) = conn.accept().await.unwrap().unwrap();
            let retry = http::Response::builder()
                .header("content-type", "application/grpc")
                .header("grpc-status", "14")
                .header("grpc-message", "retry")
                .body(())
                .unwrap();
            respond.send_response(retry, true).unwrap();
        }
        let (_request, mut respond) = conn.accept().await.unwrap().unwrap();
        let head = http::Response::builder()
            .header("content-type", "application/grpc")
            .header("x-terminal", "peer");
        let head = if matches!(policy, Policy::RetryUnavailable) && attempts == 1 {
            head.header("grpc-retry-pushback-ms", "-1")
        } else {
            head
        };
        let response = match reply {
            Reply::Grpc(code) => Some(
                head.header("grpc-status", code as u32)
                    .header("grpc-message", "peer"),
            ),
            Reply::Http503 => Some(head.status(503)),
            Reply::Silent => None,
        };
        if let Some(head) = response {
            respond.send_response(head.body(()).unwrap(), true).unwrap();
        }
        while conn.accept().await.is_some() {}
    });

    let observer = RecordingObserver::new();
    let sink = Arc::new(TrailerSink {
        captured: VecSink::new(),
        delayed,
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .unwrap()
        .observer(observer.clone())
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ));
    let client = GreeterClient::new(policy.apply(channel));
    let timeout = Duration::from_secs(5);
    let mut single = Request::new(req("hello"));
    single.set_timeout(timeout);
    let mut upload = Request::new(());
    upload.set_timeout(timeout);
    let start = tokio::time::Instant::now();
    let status = match rpc {
        Rpc::Unary => client.say_hello(single).await.unwrap_err(),
        Rpc::ServerStream => client.server_hello(single).await.unwrap_err(),
        Rpc::ClientStream => {
            let (tx, call) = client.client_hello(upload);
            tx.send(req("hello")).await.unwrap();
            tx.close();
            call.await.unwrap_err()
        }
        Rpc::Bidi => {
            let (tx, call) = client.stream_hello(upload);
            tx.send(req("hello")).await.unwrap();
            tx.close();
            call.await.unwrap_err()
        }
    };
    server.abort();
    let (code, message) = match reply {
        Reply::Grpc(code) => (code, "peer"),
        Reply::Http503 => (Code::Unavailable, "http 503 Service Unavailable"),
        Reply::Silent => (Code::DeadlineExceeded, "deadline exceeded"),
    };
    let timer = matches!(reply, Reply::Silent);
    assert_eq!(start.elapsed() >= timeout, timer || delayed);
    assert_eq!(status.code(), code, "{rpc:?} {reply:?} delayed={delayed}");
    assert_eq!(status.message(), message);
    assert_eq!(
        status.metadata().get("x-terminal"),
        (!timer).then_some("peer")
    );

    assert_deadline_lifecycle(&observer.events(), code, timer, attempts);
    let records = sink.captured.records();
    let trailers: Vec<_> = records.iter().filter_map(trailer_code).collect();
    if timer {
        assert!(trailers.is_empty());
    } else {
        assert_eq!(trailers, [code as u32]);
        assert!(!records.iter().any(|r| r.entry.event == EventType::Cancel));
    }
}

async fn check_one_attempt(rpc: Rpc, policy: Policy) {
    for reply in [
        Reply::Grpc(Code::Cancelled),
        Reply::Grpc(Code::Unavailable),
        Reply::Grpc(Code::PermissionDenied),
        Reply::Grpc(Code::DeadlineExceeded),
        Reply::Http503,
    ] {
        check(rpc, reply, false, policy, 1).await;
        check(rpc, reply, true, policy, 1).await;
    }
    check(rpc, Reply::Silent, false, policy, 1).await;
}

#[tokio::test(start_paused = true)]
async fn logging_a_peer_trailer_across_expiry_preserves_the_result() {
    for rpc in [Rpc::Unary, Rpc::ServerStream, Rpc::ClientStream, Rpc::Bidi] {
        check_one_attempt(rpc, Policy::Direct).await;
    }
}

#[tokio::test(start_paused = true)]
async fn logging_a_peer_trailer_with_a_non_retryable_upload_status() {
    for rpc in [Rpc::ClientStream, Rpc::Bidi] {
        check_one_attempt(rpc, Policy::RetryInternal).await;
    }
}

#[tokio::test(start_paused = true)]
async fn logging_a_peer_trailer_at_the_upload_retry_limit() {
    for rpc in [Rpc::ClientStream, Rpc::Bidi] {
        let reply = Reply::Grpc(Code::Unavailable);
        for delayed in [false, true] {
            check(rpc, reply, delayed, Policy::RetryUnavailable, 2).await;
        }
        // Negative pushback selects the first rejection. Its callback can cross
        // expiry, just like the last allowed attempt above.
        check(rpc, reply, true, Policy::RetryUnavailable, 1).await;
    }
}
