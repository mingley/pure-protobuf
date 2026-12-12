//! Log one A16 request and response without hiding the two A6 attempt outcomes.

use super::{BUDGET, PATH, common};
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::codec::CodecMessage;
use pbrs_grpc::hello::GreeterClient;
use pbrs_grpc::{AttemptLabels, ChannelConfig, Code, Endpoint, LifecycleObserver, Request, Status};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const POLICY: &str = r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{
    "maxAttempts":2,"hedgingDelay":"0s","nonFatalStatusCodes":["UNAVAILABLE"]}}]}"#;

struct Outcomes(mpsc::UnboundedSender<(u32, Code)>);

impl LifecycleObserver for Outcomes {
    fn on_attempt_end(&self, attempt: &AttemptLabels<'_>, status: &Status, _: Duration) {
        let _ = self.0.send((attempt.attempt(), status.code()));
    }
}

type Respond = h2::server::SendResponse<bytes::Bytes>;

// Keep driving each connection while the test independently gates its response.
async fn backend() -> (
    SocketAddr,
    impl Future<Output = (u32, h2::RecvStream, Respond)>,
    common::ServerGuard,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let (tx, rx) = oneshot::channel();
    let guard = common::ServerGuard(tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        let mut conn = h2::server::handshake(socket).await.expect("handshake");
        let _ = tx.send(conn.accept().await.expect("request").expect("headers"));
        let _ = conn.accept().await;
    }));
    let received = async move {
        let (request, respond) = rx.await.expect("hedged request");
        assert_eq!(request.uri().path(), PATH);
        let attempt = match request.headers().get("grpc-previous-rpc-attempts") {
            None => 1,
            Some(value) => {
                assert_eq!(value, "1");
                2
            }
        };
        (attempt, request.into_body(), respond)
    };
    (addr, received, guard)
}

async fn complete(
    (attempt, mut body, respond): (u32, h2::RecvStream, Respond),
    expected: &[u8],
) -> (u32, Respond) {
    let mut data = Vec::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.expect("request DATA");
        data.extend_from_slice(&chunk);
        body.flow_control()
            .release_capacity(chunk.len())
            .expect("credit");
    }
    assert_eq!(data.len(), expected.len());
    assert!(data == expected, "wrong request bytes");
    (attempt, respond)
}

fn reject(respond: &mut Respond, http_status: u16, code: Code, marker: &'static str) {
    let response = http::Response::builder()
        .status(http_status)
        .header("content-type", "application/grpc")
        .header("grpc-status", (code as u32).to_string())
        .header("grpc-message", marker)
        .header(
            "grpc-status-details-bin",
            if marker == "selected" { "AQID" } else { "CQ==" },
        )
        .header("x-terminal", marker)
        .header("x-token", "secret")
        .header("grpc-trace-bin", "BAUG")
        .body(())
        .expect("trailers only");
    respond.send_response(response, true).expect("rejection");
}

fn check_log(
    sink: &VecSink,
    selected: SocketAddr,
    code: Code,
    filter: &str,
    request: Option<&[u8]>,
) {
    use EventType::{
        ClientHalfClose, ClientHeader, ClientMessage, ServerHeader, ServerMessage, ServerTrailer,
    };
    let records = sink.records();
    let mut events = Vec::new();
    let mut peers = Vec::new();
    for (index, record) in records.iter().enumerate() {
        let entry = &record.entry;
        assert_eq!(entry.call_id, records[0].entry.call_id);
        assert_eq!(entry.sequence_id_within_call, index as u64 + 1);
        if let Some(peer) = &entry.peer {
            peers.push((entry.event, peer.address.as_str(), peer.ip_port));
        }
        events.push(entry.event);
    }
    let mut expected = vec![ClientHeader];
    if request.is_some() {
        expected.extend([ClientMessage, ClientHalfClose]);
    }
    if code == Code::Ok {
        expected.extend([ServerHeader, ServerMessage]);
    }
    expected.push(ServerTrailer);
    match filter {
        "*{h}" => expected.retain(|e| !matches!(*e, ClientMessage | ServerMessage)),
        "*{m}" => {
            expected.retain(|e| matches!(*e, ClientMessage | ClientHalfClose | ServerMessage))
        }
        _ => {}
    }
    assert_eq!(events, expected, "filter {filter}");
    if filter == "*{m}" {
        assert!(peers.is_empty());
    } else {
        let first = if code == Code::Ok {
            ServerHeader
        } else {
            ServerTrailer
        };
        assert_eq!(peers, [(first, "127.0.0.1", u32::from(selected.port()))]);
    }
    for record in &records {
        let entry = &record.entry;
        match (entry.event, &entry.payload) {
            (ClientHeader, Some(Payload::ClientHeader(h))) => assert_eq!(h.method_name, PATH),
            (ClientMessage, Some(Payload::Message(m))) => {
                let payload = request.expect("complete send");
                assert_eq!(m.length as usize, payload.len());
                assert!(
                    m.data == payload,
                    "logged request differs from wire payload"
                );
            }
            (ClientHalfClose, None) => {}
            (ServerHeader, Some(Payload::ServerHeader(h))) => {
                assert!(
                    h.metadata
                        .contains(&("x-initial".into(), b"selected".to_vec()))
                );
            }
            (ServerMessage, Some(Payload::Message(m))) => assert_eq!(m.data, b"\x0a\x02ok"),
            (ServerTrailer, Some(Payload::Trailer(t))) => {
                assert_eq!(t.status_code, code as u32);
                assert!(
                    t.metadata
                        .contains(&("x-terminal".into(), b"selected".to_vec()))
                );
                if code != Code::Ok {
                    assert_eq!(t.status_message, "selected");
                    assert_eq!(t.status_details, [1, 2, 3]);
                    assert!(
                        t.metadata
                            .contains(&("x-token".into(), b"[REDACTED]".to_vec()))
                    );
                    assert!(
                        t.metadata
                            .contains(&("grpc-trace-bin".into(), vec![4, 5, 6]))
                    );
                }
            }
            _ => panic!("unexpected log record: {entry:?}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum First {
    Rejected,
    InFlight,
    Partial,
}

async fn check(code: Code, first_send: First, filter: &str) {
    let (a, first, _first) = backend().await;
    let (b, second, _second) = backend().await;
    let (tx, mut ended) = mpsc::unbounded_channel();
    let sink = Arc::new(VecSink::new());
    let (config, policy, message) = if first_send == First::Partial {
        // The rejection advances the second attempt before the hedge timer.
        (
            ChannelConfig::new().max_send_buffer_size(1024),
            POLICY.replace(r#""0s""#, r#""60s""#),
            common::req(&"a".repeat(128 * 1024)),
        )
    } else {
        (ChannelConfig::new(), POLICY.to_owned(), common::req("a"))
    };
    let channel = Endpoint::balance_list(
        [a, b].map(|addr| Endpoint::from_shared(format!("http://{addr}")).expect("endpoint")),
        config,
    )
    .await
    .expect("balance")
    .service_config(&policy)
    .expect("hedging")
    .observer(Outcomes(tx))
    .binary_logger(BinaryLogger::new(
        BinaryLogFilter::parse(filter).expect("filter"),
        sink.clone(),
    ));
    let client = GreeterClient::new(channel.clone());
    let payload = message.encode_to_vec().expect("payload");
    let frame = pbrs_grpc::codec::encode(&payload, false).expect("frame");
    let call = tokio::spawn(async move { client.say_hello(Request::new(message)).await });
    let (loser, mut first) = if first_send == First::Partial {
        let (attempt, mut body, mut respond) = first.await;
        assert_eq!(attempt, 1);
        let part = body.data().await.expect("partial request").expect("DATA");
        assert!(!part.is_empty() && frame.starts_with(&part) && !body.is_end_stream());
        // No more receive credit. The replacement must log the first complete write.
        reject(&mut respond, 200, Code::Unavailable, "discarded");
        assert_eq!(ended.recv().await, Some((attempt, Code::Unavailable)));
        let records = sink.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].entry.event, EventType::ClientHeader);
        (attempt, respond)
    } else {
        complete(first.await, &frame).await
    };
    let (winner, mut second) = complete(second.await, &frame).await;
    // Do not assume a spawn order for zero-delay hedges.
    assert_ne!(loser, winner);
    if first_send == First::Rejected {
        reject(&mut first, 200, Code::Unavailable, "discarded");
        assert_eq!(ended.recv().await, Some((loser, Code::Unavailable)));
    }
    if code == Code::Ok {
        let head = http::Response::builder()
            .header("content-type", "application/grpc")
            .header("x-initial", "selected")
            .body(())
            .expect("headers");
        let mut send = second.send_response(head, false).expect("initial metadata");
        if first_send == First::InFlight {
            // Headers alone must cancel the sibling before we release the reply.
            let reset = std::future::poll_fn(|cx| first.poll_reset(cx))
                .await
                .expect("loser reset");
            assert_eq!(reset, h2::Reason::CANCEL);
            assert_eq!(ended.recv().await, Some((loser, Code::Cancelled)));
        }
        let frame = pbrs_grpc::codec::encode(b"\x0a\x02ok", false).expect("frame");
        send.send_data(frame, false).expect("reply");
        let mut trailers = http::HeaderMap::new();
        trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
        trailers.insert("x-terminal", http::HeaderValue::from_static("selected"));
        send.send_trailers(trailers).expect("trailers");
    } else {
        reject(&mut second, 200, code, "selected");
    }
    let result = call.await.expect("client task");
    if code == Code::Ok {
        let response = result.expect("selected success");
        assert_eq!(response.metadata().get("x-initial"), Some("selected"));
        assert_eq!(common::name_of(response.get_ref()), "ok");
        assert_eq!(response.trailers().get("x-terminal"), Some("selected"));
    } else {
        let error = result.expect_err("selected rejection");
        assert_eq!(error.code(), code);
        assert_eq!(error.message(), "selected");
        assert_eq!(error.details(), [1, 2, 3]);
        assert_eq!(error.metadata().get("x-terminal"), Some("selected"));
    }
    assert_eq!(ended.recv().await, Some((winner, code)));
    assert!(ended.try_recv().is_err());
    assert_eq!(channel.retry_stats().hedged_sends, 1);
    check_log(&sink, b, code, filter, Some(&payload));
}

#[tokio::test]
async fn recovery() {
    tokio::time::timeout(BUDGET, check(Code::Ok, First::Rejected, "*"))
        .await
        .expect("recovery");
}

#[tokio::test]
async fn first_complete_write_after_partial_rejection() {
    tokio::time::timeout(BUDGET, check(Code::Ok, First::Partial, "*"))
        .await
        .expect("replacement after partial upload");
}

#[tokio::test]
async fn filtered_hedge_logs() {
    for filter in ["*{m}", "*{h}"] {
        tokio::time::timeout(BUDGET, check(Code::Ok, First::Rejected, filter))
            .await
            .expect("filtered recovery");
    }
}

#[tokio::test]
async fn exhausted_nonfatal() {
    tokio::time::timeout(BUDGET, check(Code::Unavailable, First::Rejected, "*"))
        .await
        .expect("exhaustion");
}

#[tokio::test]
async fn fatal_rejection() {
    tokio::time::timeout(BUDGET, check(Code::PermissionDenied, First::Rejected, "*"))
        .await
        .expect("fatal rejection");
}

#[tokio::test]
async fn overlapping_loser() {
    tokio::time::timeout(BUDGET, check(Code::Ok, First::InFlight, "*"))
        .await
        .expect("overlap");
}

async fn blocked_upload(http_status: u16, code: Code) {
    let (addr, pending, _guard) = backend().await;
    let sink = Arc::new(VecSink::new());
    let channel =
        pbrs_grpc::Channel::connect_with(addr, ChannelConfig::new().max_send_buffer_size(1024))
            .await
            .expect("connect")
            .service_config(&POLICY.replace(r#""0s""#, r#""60s""#))
            .expect("hedging")
            .binary_logger(BinaryLogger::new(
                BinaryLogFilter::parse("*").expect("filter"),
                sink.clone(),
            ));
    let client = GreeterClient::new(channel.clone());
    let request = Request::new(common::req(&"a".repeat(128 * 1024)));
    let call = tokio::spawn(async move { client.say_hello(request).await });
    let (attempt, mut body, mut respond) = pending.await;
    assert_eq!(attempt, 1);
    // Keep the upload open without releasing HTTP/2 flow credit.
    let part = body.data().await.expect("partial request").expect("DATA");
    assert!(!part.is_empty() && !body.is_end_stream());
    reject(&mut respond, http_status, code, "selected");
    let status = call.await.expect("call").expect_err("early rejection");
    assert_eq!(status.code(), code);
    assert_eq!(status.message(), "selected");
    assert_eq!(channel.retry_stats().hedged_sends, 0);
    check_log(&sink, addr, code, "*", None);
}

#[tokio::test]
async fn peer_rejection_during_upload() {
    for code in [
        Code::Cancelled,
        Code::DeadlineExceeded,
        Code::PermissionDenied,
    ] {
        tokio::time::timeout(BUDGET, blocked_upload(200, code))
            .await
            .expect("peer rejection");
    }
}

#[tokio::test]
async fn committed_http_error_during_upload() {
    // HTTP 503 commits even when the gRPC status is in nonFatalStatusCodes.
    tokio::time::timeout(BUDGET, blocked_upload(503, Code::Unavailable))
        .await
        .expect("HTTP rejection");
}
