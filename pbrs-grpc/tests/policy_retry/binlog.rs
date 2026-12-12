//! A16 records application messages once, even when A6 replays the wire bytes.

use super::{
    CALL_BUDGET, assert_previous_attempts, name_of, read_first_upload, reject_upload, req,
    respond_upload_ok, upload_body,
};
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::hello::{GreeterClient, HelloReply, HelloRequest};
use pbrs_grpc::{
    Channel, ChannelConfig, Code, Endpoint, Request, Response, Status, StreamSender, Streaming,
};
use std::sync::Arc;
use tokio::sync::Notify;

const POLICY: &str = r#"{"methodConfig":[{
    "name":[{"service":"helloworld.Greeter"}],
    "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#;

pub(super) fn with_log(channel: Channel) -> (Channel, Arc<VecSink>) {
    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
    (channel.binary_logger(logger), sink)
}

pub(super) fn assert_request(sink: &VecSink, messages: usize) {
    use EventType::{ClientHalfClose, ClientHeader, ClientMessage};
    let records = sink.records();
    let mut request = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let entry = &record.entry;
        assert_eq!(entry.call_id, records[0].entry.call_id);
        assert_eq!(entry.sequence_id_within_call, index as u64 + 1);
        if matches!(entry.event, ClientHeader | ClientMessage | ClientHalfClose) {
            request.push(entry.event);
        }
    }
    let mut expected = vec![ClientHeader];
    expected.extend(std::iter::repeat_n(ClientMessage, messages));
    expected.push(ClientHalfClose);
    assert_eq!(request, expected);
}

#[derive(Clone, Copy)]
enum Rpc {
    Unary,
    ServerStream,
    ClientStream,
    Bidi,
}

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    FirstSuccess,
    RetrySuccess,
    Exhausted,
    Committed,
}

async fn upload<T>(
    (sender, call): (
        StreamSender<HelloRequest>,
        impl Future<Output = Result<Response<T>, Status>>,
    ),
    replayed: Option<&Notify>,
) -> Result<T, Status> {
    sender.send(req("a")).await.unwrap();
    if let Some(replayed) = replayed {
        let (response, ()) = tokio::join!(call, async {
            replayed.notified().await;
            // A new write with identical bytes must still appear in the log.
            sender.send(req("a")).await.unwrap();
            sender.close();
        });
        response.map(Response::into_inner)
    } else {
        sender.close();
        call.await.map(Response::into_inner)
    }
}

async fn read_reply(mut stream: Streaming<HelloReply>) -> Result<HelloReply, Status> {
    let reply = stream.message().await?.unwrap();
    assert!(stream.message().await?.is_none());
    Ok(reply)
}

async fn peer(
    send: tokio::sync::mpsc::UnboundedSender<(std::net::SocketAddr, super::UploadAttempt)>,
) -> (std::net::SocketAddr, super::common::ServerGuard) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let guard = super::common::ServerGuard(tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut conn = h2::server::handshake(socket).await.unwrap();
        while let Some(Ok(request)) = conn.accept().await {
            if send.send((addr, request)).is_err() {
                break;
            }
        }
    }));
    (addr, guard)
}

async fn check(rpc: Rpc, outcome: Outcome, live: bool) {
    // Round robin puts a retry on a different backend. Its address must
    // be the one attached to the selected incoming event.
    let (send, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let (first_addr, _first) = peer(send.clone()).await;
    let (second_addr, _second) = peer(send).await;
    let channel = Endpoint::balance_list(
        [first_addr, second_addr]
            .map(|addr| Endpoint::from_shared(format!("http://{addr}")).unwrap()),
        ChannelConfig::new(),
    )
    .await
    .unwrap();
    let (channel, sink) = with_log(channel.service_config(POLICY).unwrap());
    let client = GreeterClient::new(channel.clone());
    let replayed = Notify::new();
    let sent = live.then_some(&replayed);
    let retry = matches!(outcome, Outcome::RetrySuccess | Outcome::Exhausted);
    let selected_addr = if retry { second_addr } else { first_addr };
    let peer = async {
        let frame = b"\0\0\0\0\x03\x0a\x01a";
        if retry {
            let (addr, (mut first, respond)) = requests.recv().await.unwrap();
            assert_eq!(addr, first_addr);
            assert_previous_attempts(first.headers(), None);
            if live {
                read_first_upload(&mut first).await;
            } else {
                assert_eq!(upload_body(first).await, frame);
            }
            reject_upload(respond, "0");
        }
        let (addr, (mut last, mut respond)) = requests.recv().await.unwrap();
        assert_eq!(addr, selected_addr);
        assert_previous_attempts(last.headers(), retry.then_some(1));
        if live {
            read_first_upload(&mut last).await;
            replayed.notify_one();
        }
        assert_eq!(upload_body(last).await, frame);
        if matches!(outcome, Outcome::Exhausted | Outcome::Committed) {
            let head = http::Response::builder().header("content-type", "application/grpc");
            let trailers = http::Response::builder()
                .header("grpc-status", "14")
                .header("grpc-message", "final")
                .header("grpc-status-details-bin", "AQID")
                .header("x-terminal", "selected")
                .header("x-token", "private")
                .header("grpc-trace-bin", "BAUG")
                .body(())
                .unwrap();
            if outcome == Outcome::Committed {
                let mut send = respond
                    .send_response(head.body(()).unwrap(), false)
                    .unwrap();
                send.send_trailers(trailers.into_parts().0.headers).unwrap();
            } else {
                let mut response = head.body(()).unwrap();
                response
                    .headers_mut()
                    .extend(trailers.into_parts().0.headers);
                respond.send_response(response, true).unwrap();
            }
        } else {
            respond_upload_ok(respond);
        }
    };
    let user = async {
        match rpc {
            Rpc::Unary => client
                .say_hello(Request::new(req("a")))
                .await
                .map(Response::into_inner),
            Rpc::ServerStream => {
                read_reply(
                    client
                        .server_hello(Request::new(req("a")))
                        .await?
                        .into_inner(),
                )
                .await
            }
            Rpc::ClientStream => upload(client.client_hello(Request::new(())), sent).await,
            Rpc::Bidi => {
                read_reply(upload(client.stream_hello(Request::new(())), sent).await?).await
            }
        }
    };
    let (result, ()) = tokio::join!(user, peer);
    let rejected = matches!(outcome, Outcome::Exhausted | Outcome::Committed);
    if rejected {
        let status = result.unwrap_err();
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(status.metadata().get("x-terminal"), Some("selected"));
    } else {
        assert_eq!(name_of(&result.unwrap()), "ok");
    }
    assert_eq!(channel.retry_stats().policy_retries, u64::from(retry));
    assert!(channel.is_byte_budget_quiescent());
    assert_request(&sink, if live { 2 } else { 1 });
    let records = sink.records();
    let incoming = if outcome == Outcome::Exhausted {
        EventType::ServerTrailer
    } else {
        EventType::ServerHeader
    };
    let peers: Vec<_> = records
        .iter()
        .filter_map(|r| {
            r.entry
                .peer
                .as_ref()
                .map(|p| (r.entry.event, p.address.as_str(), p.ip_port))
        })
        .collect();
    assert_eq!(
        peers,
        [(incoming, "127.0.0.1", u32::from(selected_addr.port()))]
    );
    let trailers: Vec<_> = records
        .iter()
        .filter_map(|r| match &r.entry.payload {
            Some(Payload::Trailer(t)) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(trailers.len(), 1, "{trailers:?}");
    let trailer = trailers[0];
    if rejected {
        assert_eq!(trailer.status_code, Code::Unavailable as u32);
        assert_eq!(trailer.status_message, "final");
        assert_eq!(trailer.status_details, [1, 2, 3]);
        for (key, expected) in [
            ("x-terminal", "selected".as_bytes()),
            ("x-token", b"[REDACTED]".as_slice()),
            ("grpc-trace-bin", &[4, 5, 6]),
        ] {
            assert!(
                trailer
                    .metadata
                    .iter()
                    .any(|(k, v)| k == key && v == expected),
                "{trailer:?}"
            );
        }
    } else {
        assert_eq!(trailer.status_code, 0);
    }
    for record in records {
        if record.entry.event == EventType::ClientMessage {
            let Some(Payload::Message(message)) = record.entry.payload else {
                panic!("missing message")
            };
            assert_eq!(message.data, b"\x0a\x01a");
        }
    }
}

#[tokio::test]
async fn sequential_replay_logs_one_request() {
    for rpc in [Rpc::Unary, Rpc::ServerStream, Rpc::ClientStream, Rpc::Bidi] {
        for outcome in [
            Outcome::FirstSuccess,
            Outcome::Committed,
            Outcome::RetrySuccess,
            Outcome::Exhausted,
        ] {
            tokio::time::timeout(CALL_BUDGET, check(rpc, outcome, false))
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn live_replay_logs_the_prefix_and_new_writes_once() {
    for rpc in [Rpc::ClientStream, Rpc::Bidi] {
        tokio::time::timeout(CALL_BUDGET, check(rpc, Outcome::RetrySuccess, true))
            .await
            .unwrap();
    }
}
