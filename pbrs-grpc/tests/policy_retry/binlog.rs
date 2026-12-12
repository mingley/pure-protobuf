//! A16 records application messages once, even when A6 replays the wire bytes.

use super::{
    CALL_BUDGET, assert_previous_attempts, name_of, read_first_upload, reject_upload, req,
    respond_upload_ok, upload_body, upload_peer,
};
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::hello::{GreeterClient, HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Code, Request, Response, Status, StreamSender, Streaming};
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

async fn check(rpc: Rpc, outcome: Outcome, live: bool) {
    let (channel, mut requests, _guard) = upload_peer().await;
    let (channel, sink) = with_log(channel.service_config(POLICY).unwrap());
    let client = GreeterClient::new(channel.clone());
    let replayed = Notify::new();
    let sent = live.then_some(&replayed);
    let peer = async {
        let frame = b"\0\0\0\0\x03\x0a\x01a";
        let retry = outcome != Outcome::FirstSuccess;
        if retry {
            let (mut first, respond) = requests.recv().await.unwrap();
            assert_previous_attempts(first.headers(), None);
            if live {
                read_first_upload(&mut first).await;
            } else {
                assert_eq!(upload_body(first).await, frame);
            }
            reject_upload(respond, "0");
        }
        let (mut last, respond) = requests.recv().await.unwrap();
        assert_previous_attempts(last.headers(), retry.then_some(1));
        if live {
            read_first_upload(&mut last).await;
            replayed.notify_one();
        }
        assert_eq!(upload_body(last).await, frame);
        if outcome == Outcome::Exhausted {
            reject_upload(respond, "0");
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
    if outcome == Outcome::Exhausted {
        assert_eq!(result.unwrap_err().code(), Code::Unavailable);
    } else {
        assert_eq!(name_of(&result.unwrap()), "ok");
    }
    assert_eq!(
        channel.retry_stats().policy_retries,
        u64::from(outcome != Outcome::FirstSuccess)
    );
    assert!(channel.is_byte_budget_quiescent());
    assert_request(&sink, if live { 2 } else { 1 });
    for record in sink.records() {
        if record.entry.event == EventType::ClientMessage {
            let Some(Payload::Message(message)) = record.entry.payload else {
                panic!("missing message")
            };
            assert_eq!(message.data, b"\x0a\x01a");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn sequential_replay_logs_one_request() {
    for rpc in [Rpc::Unary, Rpc::ServerStream, Rpc::ClientStream, Rpc::Bidi] {
        for outcome in [
            Outcome::FirstSuccess,
            Outcome::RetrySuccess,
            Outcome::Exhausted,
        ] {
            tokio::time::timeout(CALL_BUDGET, check(rpc, outcome, false))
                .await
                .unwrap();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn live_replay_logs_the_prefix_and_new_writes_once() {
    for rpc in [Rpc::ClientStream, Rpc::Bidi] {
        tokio::time::timeout(CALL_BUDGET, check(rpc, Outcome::RetrySuccess, true))
            .await
            .unwrap();
    }
}
