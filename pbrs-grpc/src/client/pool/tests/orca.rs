//! One reused HTTP/2 connection. Every valid report changes the weight, so
//! duplicate observations increment reports_ignored and fail the test.

use super::{AbortBackoffPeer, test_channel};
use crate::lb::{LbPolicy, WeightedRoundRobin};
use crate::orca::{OrcaRecorder, TRAILER, encode_trailer};
use crate::{ChannelConfig, Code, HelloReply, HelloRequest, Request, Status};
use std::time::Duration;
use tokio::net::TcpListener;

const HEADERS: &str = "/test.Report/Headers";
const REJECTED: &str = "/test.Report/Rejected";
const FAILED: &str = "/test.Report/Failed";
const MALFORMED: &str = "/test.Report/Malformed";
const NORMAL: &str = "/test.Report/Normal";

async fn serve(listener: TcpListener) {
    let (socket, _) = listener.accept().await.expect("one connection");
    let mut conn = ::h2::server::handshake(socket).await.expect("handshake");
    let mut calls = tokio::task::JoinSet::new();
    let mut attempt = 0u32;
    while let Some(call) = conn.accept().await {
        let (request, mut send) = call.expect("request");
        attempt += 1;
        calls.spawn(async move {
            let (parts, mut input) = request.into_parts();
            while let Some(data) = input.data().await {
                let Ok(bytes) = data else { return };
                input
                    .flow_control()
                    .release_capacity(bytes.len())
                    .expect("credit");
            }
            let path = parts.uri.path();
            let mut status = if matches!(path, REJECTED | FAILED) {
                Status::internal("peer rejected")
            } else {
                Status::ok()
            };
            let recorder = OrcaRecorder::new();
            recorder.set_application_utilization(0.5);
            recorder.set_rps_fractional(f64::from(attempt));
            let report = if path == MALFORMED {
                vec![0xff]
            } else {
                encode_trailer(&recorder.snapshot()).expect("encode")
            };
            status
                .metadata_mut()
                .set_bin(TRAILER, report)
                .expect("metric");
            let trailers = crate::wire::grpc_trailers(&status).expect("trailers");
            let mut head = http::Response::builder()
                .header("content-type", "application/grpc")
                .body(())
                .expect("head");
            if matches!(path, HEADERS | REJECTED) {
                head.headers_mut().extend(trailers);
                send.send_response(head, true).expect("trailers only");
            } else {
                let mut body = send.send_response(head, false).expect("headers");
                body.send_data(bytes::Bytes::from_static(&[0; 5]), false)
                    .expect("reply");
                body.send_trailers(trailers).expect("terminal status");
            }
        });
    }
}

async fn reports(policy: &WeightedRoundRobin, expected: u64) {
    let stats = policy.stats().await;
    assert_eq!(stats.reports_accepted, expected);
    assert_eq!(stats.reports_ignored, 0, "duplicate report");
}

async fn exercise(config: &'static str) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("address");
    let _server = AbortBackoffPeer(tokio::spawn(serve(listener)));
    let channel = test_channel(addr, ChannelConfig::new(), config, true, "orca")
        .await
        .on_response(|parts: &mut crate::ResponseParts| {
            // Application hooks cannot erase the original wire sample.
            parts.metadata_mut().clear();
            parts.trailers_mut().clear();
            Ok(())
        });
    let super::super::Endpoint::Resolved { picker, .. } = &channel.inner.endpoint else {
        panic!("resolver")
    };
    let picker = picker.borrow().clone().expect("picker");
    let LbPolicy::WeightedRoundRobin(wrr) = &picker.policy else {
        panic!("WRR")
    };
    let start = |path| {
        channel
            .server_streaming::<HelloRequest, HelloReply>(path, Request::new(HelloRequest::new()))
    };

    let mut empty = start(HEADERS).await.expect("trailers only").into_inner();
    reports(wrr, 1).await;
    empty.trailers().await.expect("already settled");
    let error = start(REJECTED).await.expect_err("peer rejection");
    reports(wrr, 2).await;
    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(NORMAL, Request::new(()));
    tx.fail(error).await;
    call.await.expect_err("forwarded input failure");
    reports(wrr, 2).await;

    let mut failed = start(FAILED).await.expect("headers").into_inner();
    assert!(failed.message().await.expect("reply").is_some());
    reports(wrr, 2).await;
    assert_eq!(
        failed.trailers().await.expect_err("terminal error").code(),
        Code::Internal
    );
    reports(wrr, 3).await;

    let call = start(NORMAL);
    let cancel = call.handle();
    let mut stream = call.await.expect("headers").into_inner();
    assert!(stream.message().await.expect("reply").is_some());
    cancel.cancel();
    assert_eq!(
        stream.trailers().await.expect_err("local cancel").code(),
        Code::Cancelled
    );
    drop(start(NORMAL).await.expect("abandoned reply"));
    start(MALFORMED)
        .await
        .expect("headers")
        .into_inner()
        .trailers()
        .await
        .expect("bad metric ignored");
    reports(wrr, 3).await;

    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(NORMAL, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("input");
    drop(tx);
    call.await.expect("client streaming");
    reports(wrr, 4).await;
    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(NORMAL, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("input");
    drop(tx);
    let mut bidi = call.await.expect("bidi").into_inner();
    reports(wrr, 4).await;
    bidi.trailers().await.expect("drain");
    assert!(bidi.message().await.expect("EOF").is_none());
    reports(wrr, 5).await;
}

#[tokio::test]
async fn streaming_reports_follow_peer_status_once_even_on_reused_connections() {
    let plain = r#"{"loadBalancingConfig":[{"weighted_round_robin":{}}]}"#;
    let retry = r#"{"loadBalancingConfig":[{"weighted_round_robin":{}}],
        "methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":2,
        "initialBackoff":"1s","maxBackoff":"1s","backoffMultiplier":1,
        "retryableStatusCodes":["ABORTED"]}}]}"#;
    for config in [plain, retry] {
        tokio::time::timeout(Duration::from_secs(10), exercise(config))
            .await
            .expect("all calls finish without redial");
    }
}
