//! Infer the shared retry balance from requests seen by the next unary handler.

use super::{Rpc, observed_channel, req};
use bytes::Bytes;
use pbrs_grpc::hello::{GreeterClient, HelloReply};
use pbrs_grpc::{Code, Pushback, Request};
use std::time::Duration;

const PROBE: &str = "/budget.Probe/Check";
const EMPTY: &[u8] = b"\0\0\0\0\0";

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Refusal,
    Unlisted,
    StreamError,
    StreamUnlisted,
    StreamRefusal,
}

impl Outcome {
    fn committed(self) -> bool {
        matches!(
            self,
            Self::StreamError | Self::StreamUnlisted | Self::StreamRefusal
        )
    }

    fn refused(self) -> bool {
        matches!(self, Self::Refusal | Self::StreamRefusal)
    }
}

async fn check(rpc: Rpc, outcome: Outcome, capacity: u32, delayed: bool) -> bool {
    let code = if matches!(outcome, Outcome::StreamUnlisted) {
        Code::InvalidArgument
    } else {
        Code::Unavailable
    };
    let (client, server) = tokio::io::duplex(64 * 1024);
    let (sent, mut attempts) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server).await.unwrap();
        let (request, mut respond) = conn.accept().await.unwrap().unwrap();
        let path = match rpc {
            Rpc::Unary => "/helloworld.Greeter/SayHello",
            Rpc::ServerStream => "/helloworld.Greeter/ServerHello",
            Rpc::ClientStream => "/helloworld.Greeter/ClientHello",
            Rpc::Bidi => "/helloworld.Greeter/StreamHello",
        };
        assert_eq!(request.uri().path(), path);
        let head = http::Response::builder().header("content-type", "application/grpc");
        let mut end = http::HeaderMap::new();
        end.insert("grpc-status", (code as u32).into());
        end.insert("grpc-message", "peer".parse().unwrap());
        if outcome.refused() {
            end.insert("grpc-retry-pushback-ms", "-1".parse().unwrap());
        }
        if outcome.committed() {
            let mut data = respond
                .send_response(head.body(()).unwrap(), false)
                .unwrap();
            data.send_data(Bytes::from_static(EMPTY), false).unwrap();
            data.send_trailers(end).unwrap();
        } else {
            let mut response = head.body(()).unwrap();
            response.headers_mut().extend(end);
            respond.send_response(response, true).unwrap();
        }

        let mut first = true;
        while let Some(Ok((request, mut respond))) = conn.accept().await {
            assert_eq!(request.uri().path(), PROBE);
            sent.send(request.headers().get("grpc-previous-rpc-attempts").cloned())
                .unwrap();
            let head = http::Response::builder().header("content-type", "application/grpc");
            if first {
                first = false;
                respond
                    .send_response(head.header("grpc-status", "14").body(()).unwrap(), true)
                    .unwrap();
            } else {
                let mut send = respond
                    .send_response(head.body(()).unwrap(), false)
                    .unwrap();
                send.send_data(Bytes::from_static(EMPTY), false).unwrap();
                let mut trailers = http::HeaderMap::new();
                trailers.insert("grpc-status", "0".parse().unwrap());
                send.send_trailers(trailers).unwrap();
            }
        }
    });

    let (channel, _, sink) = observed_channel(client, delayed).await;
    // Direct calls have no method policy. A peer refusal alone qualifies.
    // Committed streams use the probe's retryable status list.
    let methods = if outcome.committed() {
        "{}"
    } else {
        r#"{"service":"budget.Probe","method":"Check"}"#
    };
    let config = r#"{"methodConfig":[{"name":[METHODS],"retryPolicy":{
        "maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s","backoffMultiplier":1,
        "retryableStatusCodes":["UNAVAILABLE"]}}],
        "retryThrottling":{"maxTokens":CAPACITY,"tokenRatio":1}}"#
        .replace("CAPACITY", &capacity.to_string())
        .replace("METHODS", methods);
    let channel = channel.service_config(&config).unwrap();
    let client = GreeterClient::new(channel.clone());
    let timeout = Duration::from_secs(5);
    let mut single = Request::new(req("request"));
    let mut upload = Request::new(());
    single.set_timeout(timeout);
    upload.set_timeout(timeout);
    let start = tokio::time::Instant::now();
    let mut keep = None;
    let result = match rpc {
        Rpc::Unary => Err(client.say_hello(single).await.unwrap_err()),
        Rpc::ServerStream => client.server_hello(single).await,
        Rpc::ClientStream => {
            let (tx, call) = client.client_hello(upload);
            tx.send(req("request")).await.unwrap();
            keep = Some(tx);
            Err(call.await.unwrap_err())
        }
        Rpc::Bidi => {
            let (tx, call) = client.stream_hello(upload);
            tx.send(req("request")).await.unwrap();
            keep = Some(tx);
            call.await
        }
    };
    let status = if outcome.committed() && !matches!(rpc, Rpc::ClientStream) {
        let mut replies = result.unwrap().into_inner();
        replies.message().await.unwrap().expect("first reply");
        let status = replies.message().await.unwrap_err();
        assert!(replies.message().await.unwrap().is_none());
        status
    } else {
        result.unwrap_err()
    };
    assert_eq!(status.code(), code);
    assert_eq!(status.message(), "peer");
    assert_eq!(
        status.retry_pushback(),
        outcome.refused().then_some(Pushback::DoNotRetry)
    );
    assert_eq!(start.elapsed() >= timeout, delayed);
    assert_eq!(
        sink.captured
            .records()
            .iter()
            .filter_map(super::trailer_code)
            .collect::<Vec<_>>(),
        [code as u32]
    );
    drop(keep);

    let result = channel
        .unary::<_, HelloReply>(PROBE, Request::new(req("probe")))
        .await;
    let retry = result.is_ok();
    if let Err(status) = result {
        assert_eq!(status.code(), Code::Unavailable);
    }
    assert!(attempts.try_recv().unwrap().is_none());
    if retry {
        assert_eq!(attempts.try_recv().unwrap().unwrap(), "1");
    }
    assert!(attempts.try_recv().is_err());
    assert_eq!(channel.retry_stats().policy_retries, u64::from(retry));
    task.abort();
    retry
}

#[tokio::test(start_paused = true)]
async fn logging_across_expiry_charges_the_peer_result_once() {
    for rpc in [Rpc::Unary, Rpc::ServerStream, Rpc::ClientStream, Rpc::Bidi] {
        for outcome in [
            Outcome::Refusal,
            Outcome::Unlisted,
            Outcome::StreamError,
            Outcome::StreamUnlisted,
            Outcome::StreamRefusal,
        ] {
            if outcome.committed() && matches!(rpc, Rpc::Unary) {
                continue;
            }
            // The probe spends one token and needs more than half left.
            // At 4 a missed debit allows an extra send. At 6 a duplicate
            // blocks the send that should have been allowed.
            for capacity in [4, 6] {
                for delayed in [false, true] {
                    let retry = tokio::time::timeout(
                        Duration::from_secs(30),
                        check(rpc, outcome, capacity, delayed),
                    )
                    .await
                    .unwrap();
                    let expected = matches!(outcome, Outcome::Unlisted | Outcome::StreamUnlisted)
                        || capacity == 6;
                    assert_eq!(
                        retry, expected,
                        "{rpc:?} {outcome:?}, capacity={capacity}, delayed={delayed}"
                    );
                }
            }
        }
    }
}
