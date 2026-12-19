//! A reset must retire only its own response writer on a shared HTTP/2 connection.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "bounded independent h2 peer and exact lifecycle assertions"
)]

use bytes::Bytes;
use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};
use pbrs_grpc::telemetry::{CallLabels, CancellationEvent, CancellationReason, LifecycleObserver};
use pbrs_grpc::{
    ByteBudgetTracker, Code, HelloReply, HelloRequest, Request, Response, Rpc, Server, Service,
    Status, StreamSender, Streaming,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

struct Replies(UnboundedSender<StreamSender<HelloReply>>);

impl Service for Replies {
    const NAME: &'static str = "reset.Replies";

    async fn call(&self, rpc: Rpc) {
        rpc.server_streaming(|_: Request<HelloRequest>| async {
            let (tx, stream) = Streaming::channel(1);
            self.0.send(tx).unwrap();
            Ok::<_, Status>(Response::new(stream))
        })
        .await;
    }
}

#[derive(Debug, PartialEq)]
enum Event {
    Cancel(String, CancellationReason),
    End(String, Code),
}

struct Observe(UnboundedSender<Event>);

impl LifecycleObserver for Observe {
    fn on_cancellation(&self, event: &CancellationEvent<'_>) {
        self.0
            .send(Event::Cancel(event.call.method().into(), event.reason))
            .unwrap();
    }

    fn on_server_call_end(&self, call: &CallLabels<'_>, status: &Status, _: Duration) {
        self.0
            .send(Event::End(call.method().into(), status.code()))
            .unwrap();
    }
}

async fn open(
    client: &h2::client::SendRequest<Bytes>,
    method: &str,
) -> (h2::SendStream<Bytes>, http::Response<h2::RecvStream>) {
    let timeout = if method == "Sibling" { "10S" } else { "1S" };
    let request = http::Request::post(format!("http://local/reset.Replies/{method}"))
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .header("grpc-timeout", timeout)
        .body(())
        .unwrap();
    let mut client = client.clone().ready().await.unwrap();
    let (response, mut send) = client.send_request(request, false).unwrap();
    send.send_data(Bytes::from_static(&[0; 5]), true).unwrap();
    (send, response.await.expect("response headers"))
}

async fn check_trailers(body: &mut h2::RecvStream, expected: &str) {
    assert!(body.data().await.is_none());
    let trailers = body.trailers().await.unwrap().expect("gRPC trailers");
    assert_eq!(trailers.get("grpc-status").unwrap(), expected);
}

#[tokio::test(start_paused = true)]
async fn peer_resets_release_only_their_own_stream() {
    tokio::time::timeout(Duration::from_secs(5), check_siblings())
        .await
        .expect("multiplexed calls must finish before the sibling deadline");
}

async fn check_siblings() {
    use CancellationReason::{DeadlineExceeded, PeerReset};
    use Event::{Cancel, End};
    let (sender, mut producers) = unbounded_channel();
    let (observer, mut events) = unbounded_channel();
    let budget = ByteBudgetTracker::with_limit(128);
    let sink = Arc::new(VecSink::new());
    let server = Server::new(Replies(sender))
        .max_concurrent_rpcs(2)
        .max_send_buffer_size(5)
        .with_byte_budget_tracker(budget.clone())
        .observer(Observe(observer))
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ));
    let (peer, io) = tokio::io::duplex(4096);
    let server = tokio::spawn(server.serve_connection(io));
    let (client, connection) = h2::client::Builder::new()
        .initial_window_size(5)
        .handshake(peer)
        .await
        .unwrap();
    let driver = tokio::spawn(connection);

    // Hold one complete empty reply without returning stream credit.
    let (sibling, response) = open(&client, "Sibling").await;
    let mut body = response.into_body();
    let live = producers.recv().await.unwrap();
    live.send(HelloReply::new()).await.unwrap();
    assert_eq!(body.data().await.unwrap().unwrap().as_ref(), &[0; 5]);

    // Each next call must reuse the slot just released, while Sibling is live.
    for (method, reset) in [
        ("Blocked", Some(h2::Reason::CANCEL)),
        ("Waiting", Some(h2::Reason::PROTOCOL_ERROR)),
        ("Expire", None),
    ] {
        let (mut send, response) = open(&client, method).await;
        let mut target = response.into_body();
        let tx = producers.recv().await.expect("released RPC slot");
        let mut reply = HelloReply::new();
        if method == "Blocked" {
            // Larger than the HTTP/2 window plus the local send buffer.
            reply.set_message("unfinished");
        }
        tx.send(reply).await.unwrap();
        assert_eq!(target.data().await.unwrap().unwrap().len(), 5);
        if method == "Blocked" {
            assert!(budget.allocated() > 0, "DATA writer holds its byte permit");
            assert!(budget.active_byte_permit_tokens() > 0);
            let (_, full) = open(&client, "Full").await;
            assert_eq!(full.headers().get("grpc-status").unwrap(), "8");
        } else {
            assert!(budget.is_quiescent(), "waiting for another reply");
        }
        if let Some(reason) = reset {
            send.send_reset(reason);
        } else {
            // Also cross the deadlines of both previously reset calls.
            tokio::time::advance(Duration::from_secs(2)).await;
            check_trailers(&mut target, "4").await;
        }
        tx.closed().await;
        assert!(!live.is_closed());
        assert!(budget.is_quiescent());
        assert_eq!(budget.active_byte_permit_tokens(), 0);
    }

    body.flow_control().release_capacity(5).unwrap();
    live.send(HelloReply::new()).await.unwrap();
    live.close();
    assert_eq!(body.data().await.unwrap().unwrap().as_ref(), &[0; 5]);
    check_trailers(&mut body, "0").await;
    drop((body, sibling, client));
    driver.await.unwrap().unwrap();
    server.await.unwrap().unwrap();
    assert!(budget.is_quiescent());
    assert_eq!(budget.active_byte_permit_tokens(), 0);

    // A failed streaming write keeps UNAVAILABLE. A writer waiting on the
    // producer maps the reset reason. Both must report the remote origin.
    let observed: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    assert_eq!(
        observed,
        [
            End("Full".into(), Code::ResourceExhausted),
            Cancel("Blocked".into(), PeerReset),
            End("Blocked".into(), Code::Unavailable),
            Cancel("Waiting".into(), PeerReset),
            End("Waiting".into(), Code::Internal),
            Cancel("Expire".into(), DeadlineExceeded),
            End("Expire".into(), Code::DeadlineExceeded),
            End("Sibling".into(), Code::Ok),
        ]
    );
    check_binary_log(&sink);
}

fn check_binary_log(sink: &VecSink) {
    let mut calls = std::collections::HashMap::new();
    let mut cancelled = Vec::new();
    for record in sink.records() {
        let entry = record.entry;
        if let Some(Payload::ClientHeader(header)) = entry.payload {
            calls.insert(entry.call_id, header.method_name);
        }
        if entry.event == EventType::Cancel {
            cancelled.push(
                calls
                    .remove(&entry.call_id)
                    .expect("one cancellation per call"),
            );
        }
    }
    assert_eq!(
        cancelled,
        ["/reset.Replies/Blocked", "/reset.Replies/Waiting"]
    );
}
