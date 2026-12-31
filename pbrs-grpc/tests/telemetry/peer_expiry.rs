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
struct ResponseSink {
    captured: VecSink,
    delayed: bool,
    cancel: std::sync::Mutex<Option<(EventType, pbrs_grpc::CallHandle)>>,
}

impl Sink for ResponseSink {
    fn emit(&self, record: &LogRecord) {
        self.captured.emit(record);
        // Cancel may itself emit a log entry. Release the lock before waiting.
        let trigger = self
            .cancel
            .lock()
            .unwrap()
            .take_if(|(event, _)| *event == record.entry.event);
        if let Some((_, handle)) = trigger {
            let (done, wait) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                handle.cancel();
                done.send(()).unwrap();
            });
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        if self.delayed && trailer_code(record).is_some() {
            // The synchronous callback runs after the client has the peer status.
            // Advance the paused clock before returning, without a wall-clock race.
            let mut advance = std::pin::pin!(tokio::time::advance(Duration::from_secs(6)));
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            let _advanced = advance.as_mut().poll(&mut cx);
        }
    }
}

async fn observed_channel(
    client_io: tokio::io::DuplexStream,
    delayed: bool,
    logging: bool,
) -> (Channel, RecordingObserver, Arc<ResponseSink>) {
    let observer = RecordingObserver::new();
    let sink = Arc::new(ResponseSink {
        captured: VecSink::new(),
        delayed,
        cancel: Default::default(),
    });
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .unwrap()
        .observer(observer.clone());
    let channel = if logging {
        channel.binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ))
    } else {
        channel
    };
    (channel, observer, sink)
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

    let (channel, observer, sink) = observed_channel(client_io, delayed, true).await;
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

/// Keep the upload open until the reader has consumed a reply. Only then
/// send a terminal status or leave the response half silent until expiry.
async fn check_stream_end(bidi: bool, trailers: bool, peer: Option<Code>, delayed: bool) {
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (read, first_read) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.unwrap();
        let (_request, mut respond) = conn.accept().await.unwrap().unwrap();
        let headers = http::Response::builder()
            .header("content-type", "application/grpc")
            .body(())
            .unwrap();
        let mut send = respond.send_response(headers, false).unwrap();
        send.send_data(bytes::Bytes::from_static(b"\0\0\0\0\0"), false)
            .unwrap();
        tokio::select! {
            result = first_read => result.unwrap(),
            _ = conn.accept() => panic!("unexpected second request or early disconnect"),
        }
        if let Some(code) = peer {
            let mut end = http::HeaderMap::new();
            end.insert("grpc-status", (code as u32).into());
            end.insert("grpc-message", "peer".parse().unwrap());
            end.insert("x-terminal", "peer".parse().unwrap());
            end.insert("grpc-status-details-bin", "AQID".parse().unwrap());
            send.send_trailers(end).unwrap();
        }
        while conn.accept().await.is_some() {}
    });

    let (channel, observer, sink) = observed_channel(client_io, delayed, true).await;
    let client = GreeterClient::new(channel);
    let timeout = Duration::from_secs(5);
    let start = tokio::time::Instant::now();
    let (sender, mut replies) = if bidi {
        let mut request = Request::new(());
        request.set_timeout(timeout);
        let (tx, call) = client.stream_hello(request);
        tx.send(req("hello")).await.unwrap();
        (Some(tx), call.await.unwrap().into_inner())
    } else {
        let mut request = Request::new(req("hello"));
        request.set_timeout(timeout);
        (
            None,
            client.server_hello(request).await.unwrap().into_inner(),
        )
    };
    replies.message().await.unwrap().expect("first reply");
    assert!(start.elapsed() < timeout);
    assert!(sender.as_ref().is_none_or(|tx| !tx.is_closed()));
    read.send(()).unwrap();
    let status = if trailers {
        replies.trailers().await.unwrap_err()
    } else {
        replies.message().await.unwrap_err()
    };
    assert_eq!(start.elapsed() >= timeout, delayed || peer.is_none());
    assert_eq!(
        status.code(),
        peer.unwrap_or(Code::DeadlineExceeded),
        "bidi={bidi} trailers={trailers} peer={peer:?} delayed={delayed}"
    );
    let records = sink.captured.records();
    let logged: Vec<_> = records.iter().filter_map(trailer_code).collect();
    if let Some(code) = peer {
        assert_eq!(status.message(), "peer");
        assert_eq!(status.metadata().get("x-terminal"), Some("peer"));
        assert_eq!(status.details(), [1, 2, 3]);
        assert_eq!(logged, [code as u32]);
        assert!(!records.iter().any(|r| r.entry.event == EventType::Cancel));
    } else {
        assert!(logged.is_empty());
    }
    // The call and attempt end with the stream and share its status.
    assert_deadline_lifecycle(&observer.events(), status.code(), peer.is_none(), 1);
    if let Some(tx) = sender {
        tokio::time::timeout(timeout, tx.closed()).await.unwrap();
    }
    server.abort();
}

#[tokio::test(start_paused = true)]
async fn logging_a_peer_trailer_after_one_reply_preserves_the_result() {
    for bidi in [false, true] {
        for trailers in [true, false] {
            check_stream_end(bidi, trailers, None, false).await;
            for code in [Code::Unavailable, Code::Cancelled] {
                for delayed in [false, true] {
                    check_stream_end(bidi, trailers, Some(code), delayed).await;
                }
            }
        }
    }
}

#[path = "peer_expiry/throttle.rs"]
mod throttle;
