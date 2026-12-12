//! Shared A6 replay storage, pushback and throttling on one HTTP/2 connection.
#![allow(
    clippy::expect_used,
    reason = "in-memory HTTP/2 peer and test assertions"
)]

use super::{ByteBudgetTracker, Code, Duration, HEADER_LEN, Stored, UploadAttempt, upload_peer};
use crate::{HelloReply, HelloRequest, Request, RetryStats, StreamSender};
use bytes::Bytes;

const CAPACITY: usize = size_of::<Stored>() + HEADER_LEN + 3;

async fn read_prefix(
    (mut request, peer): UploadAttempt,
    sender: Option<&StreamSender<HelloRequest>>,
    name: u8,
) -> UploadAttempt {
    let mut previous = request
        .headers()
        .get_all("grpc-previous-rpc-attempts")
        .iter();
    if let Some(sender) = sender {
        assert!(previous.next().is_none());
        let mut message = HelloRequest::new();
        message.set_name(char::from(name).to_string());
        sender.send(message).await.expect("first send");
    } else {
        assert_eq!(previous.next().expect("retry number"), "1");
        assert!(previous.next().is_none());
    }
    let expected = [0, 0, 0, 0, 3, 10, 1, name];
    let mut data = Vec::new();
    let body = request.body_mut();
    while data.len() < expected.len() {
        let chunk = body.data().await.expect("open upload").expect("DATA");
        data.extend_from_slice(&chunk);
        body.flow_control()
            .release_capacity(chunk.len())
            .expect("credit");
    }
    assert_eq!(data, expected);
    assert!(!body.is_end_stream());
    (request, peer)
}

// Keep the receive half alive after the early reply. A live sender must
// release the old stream without sending more request DATA.
async fn assert_reset(mut request: http::Request<h2::RecvStream>) {
    let reset = request
        .body_mut()
        .data()
        .await
        .expect("reset before request EOF")
        .expect_err("extra request DATA");
    assert!(reset.is_remote() && reset.is_reset());
    assert_eq!(reset.reason(), Some(h2::Reason::CANCEL));
}

async fn reject((request, mut peer): UploadAttempt, delay: &'static str) {
    let head = http::Response::builder()
        .header("content-type", "application/grpc")
        .header("grpc-status", "14")
        .header("grpc-retry-pushback-ms", delay)
        .body(())
        .expect("rejection");
    peer.send_response(head, true).expect("trailers only");
    assert_reset(request).await;
}

async fn accept((request, mut peer): UploadAttempt) {
    let head = http::Response::builder()
        .header("content-type", "application/grpc")
        .body(())
        .expect("success headers");
    let mut reply = peer.send_response(head, false).expect("commit");
    reply
        .send_data(Bytes::from_static(&[0; HEADER_LEN]), false)
        .expect("one empty reply");
    let mut trailers = http::HeaderMap::new();
    trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
    reply.send_trailers(trailers).expect("OK");
    assert_reset(request).await;
}

async fn competing_uploads(cancel: bool) {
    let (channel, mut requests, server) = upload_peer().await;
    let channel = channel
        .byte_budget(1024)
        .max_concurrent_rpcs(2)
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
            "maxAttempts":2,"initialBackoff":"0.1s","maxBackoff":"1s",
            "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}],
            "retryThrottling":{"maxTokens":6,"tokenRatio":3}}"#,
        )
        .expect("policy");
    let storage = ByteBudgetTracker::with_limit(CAPACITY);
    assert!(channel.inner.upload_replay.set(storage.clone()).is_ok());
    let slots = channel.local.rpc_slots.as_ref().expect("RPC limit");
    let state = channel.local.service_config.get().expect("config");
    let bucket = state.throttler.as_ref().expect("throttling");
    let start = |request| {
        let (sender, call) =
            channel.client_streaming::<HelloRequest, HelloReply>("/test/Upload", request);
        (sender, call.handle(), tokio::spawn(call))
    };
    let mut next = async || requests.recv().await.expect("peer request");

    // Overlap two open streams, but do not let B encode until A is in backoff.
    let mut request = Request::new(());
    request.set_timeout(Duration::from_secs(2));
    let (a, handle, first) = start(request);
    let peer_a = read_prefix(next().await, Some(&a), b'a').await;
    let (b, call) = channel
        .clone()
        .bidi::<HelloRequest, HelloReply>("/test/Bidi", Request::new(()));
    let second = tokio::spawn(call);
    let open_b = next().await;
    assert_eq!(slots.available_permits(), 0);
    reject(peer_a, "60000").await;
    assert_eq!(bucket.tokens().await, 5.0);
    assert_eq!(slots.available_permits(), 0);
    assert_eq!(storage.available(), Some(0));
    assert!(channel.is_byte_budget_quiescent());

    // B can send but cannot replay. Four tokens would still permit a retry.
    reject(read_prefix(open_b, Some(&b), b'b').await, "0").await;
    let err = second.await.expect("B").expect_err("no storage");
    assert_eq!(err.code(), Code::Unavailable);
    assert!(b.is_closed());
    assert_eq!(slots.available_permits(), 1);
    assert_eq!(bucket.tokens().await, 4.0);
    assert_eq!(channel.retry_stats().throttled, 0);
    assert_eq!(storage.available(), Some(0));
    assert!(!a.is_closed());
    assert!(!first.is_finished());
    if cancel {
        handle.cancel();
    }
    let status = tokio::time::timeout(Duration::from_secs(3), first)
        .await
        .expect("interrupted before pushback elapsed")
        .expect("A")
        .expect_err("interrupted pushback");
    assert_eq!(
        status.code(),
        if cancel {
            Code::Cancelled
        } else {
            Code::DeadlineExceeded
        }
    );
    assert!(a.is_closed());
    assert_eq!(slots.available_permits(), 2);
    assert_eq!(bucket.tokens().await, 4.0);
    assert_eq!(storage.available(), Some(CAPACITY));
    assert!(channel.is_byte_budget_quiescent());

    // C fits, but its own failure takes the bucket to half capacity.
    let (c, _, probe) = start(Request::new(()));
    let peer_c = read_prefix(next().await, Some(&c), b'c').await;
    assert_eq!(storage.available(), Some(0));
    reject(peer_c, "0").await;
    assert_eq!(
        probe.await.expect("C").expect_err("throttled").code(),
        Code::Unavailable
    );
    assert_eq!(bucket.tokens().await, 3.0);
    assert_eq!(channel.retry_stats().throttled, 1);
    assert!(storage.is_quiescent());

    // A first attempt still runs. Its success allows E to replay exactly once.
    let (d, _, refill) = start(Request::new(()));
    accept(read_prefix(next().await, Some(&d), b'd').await).await;
    refill.await.expect("D").expect("refill");
    assert_eq!(bucket.tokens().await, 6.0);
    let (e, _, recovery) = start(Request::new(()));
    reject(read_prefix(next().await, Some(&e), b'e').await, "0").await;
    let retry = read_prefix(next().await, None, b'e').await;
    assert_eq!(bucket.tokens().await, 5.0);
    accept(retry).await;
    recovery.await.expect("E").expect("recovered");
    assert_eq!(bucket.tokens().await, 6.0);
    assert!(storage.is_quiescent());
    assert!(channel.is_byte_budget_quiescent());
    assert_eq!(slots.available_permits(), 2);

    // The paused clock passes A's original retry time without a late send.
    assert!(
        tokio::time::timeout(Duration::from_secs(61), requests.recv())
            .await
            .is_err()
    );
    assert_eq!(
        channel.retry_stats(),
        RetryStats {
            calls: 5,
            policy_retries: 1,
            throttled: 1,
            pushback_delays: 1,
            committed_ok: 2,
            committed_err: 3,
            ..RetryStats::default()
        }
    );
    server.abort();
}

#[tokio::test(start_paused = true)]
async fn live_upload_contention_during_pushback() {
    for cancel in [true, false] {
        tokio::time::timeout(Duration::from_secs(75), competing_uploads(cancel))
            .await
            .expect("unexpected retry or stalled call");
    }
}
