//! Binary-log ordering when supervised hedge tasks overlap in their sinks.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::let_underscore_must_use,
    clippy::panic,
    reason = "bounded integration-test synchronization and assertions"
)]

mod common;
#[path = "hedge_binlog_order/response.rs"]
mod response;

use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, LogRecord, Sink, VecSink};
use pbrs_grpc::hello::{Greeter, HelloReply, HelloRequest};
use pbrs_grpc::{AttemptLabels, Channel, Code, LifecycleObserver, Request, Response, Status};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};

const PATH: &str = "/helloworld.Greeter/SayHello";
const BUDGET: Duration = Duration::from_secs(10);

struct Blocker;

impl Greeter for Blocker {
    async fn say_hello(
        &self,
        _request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        std::future::pending().await
    }
}

#[derive(Debug, Default)]
struct Gate {
    open: Mutex<bool>,
    ready: Condvar,
}

impl Gate {
    fn release(&self) {
        *self.open.lock().expect("gate lock") = true;
        self.ready.notify_all();
    }

    fn wait(&self) {
        let open = self.open.lock().expect("gate lock");
        let (open, elapsed) = self
            .ready
            .wait_timeout_while(open, BUDGET, |open| !*open)
            .expect("gate wait");
        assert!(*open && !elapsed.timed_out(), "sink gate was not released");
    }
}

// A failing assertion must not leave synchronous callbacks blocked in the runtime.
struct ReleaseOnDrop([Arc<Gate>; 2]);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        for gate in &self.0 {
            gate.release();
        }
    }
}

#[derive(Debug)]
struct BlockingRequest {
    records: VecSink,
    gates: [Arc<Gate>; 2],
    block_message: bool,
    entered: mpsc::UnboundedSender<EventType>,
    cancelled: Notify,
}

impl Sink for BlockingRequest {
    fn emit(&self, record: &LogRecord) {
        self.records.emit(record);
        match record.entry.event {
            EventType::ClientHeader => {
                self.entered.send(record.entry.event).expect("header");
                self.gates[0].wait();
            }
            EventType::ClientMessage if self.block_message => {
                self.entered.send(record.entry.event).expect("message");
                self.gates[1].wait();
            }
            EventType::ClientHalfClose if !self.block_message => {
                self.entered.send(record.entry.event).expect("half-close");
            }
            EventType::Cancel => self.cancelled.notify_one(),
            _ => {}
        }
    }
}

struct AttemptEnds(mpsc::UnboundedSender<()>);

impl LifecycleObserver for AttemptEnds {
    fn on_attempt_end(&self, _attempt: &AttemptLabels<'_>, _status: &Status, _latency: Duration) {
        let _ = self.0.send(());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Blocked {
    Header,
    HeaderAndMessage,
    MessageOnly,
}

async fn exercise_hedge_callbacks(blocked: Blocked) {
    use EventType::{Cancel, ClientHalfClose, ClientHeader, ClientMessage};
    let block_message = blocked != Blocked::Header;
    let messages_only = blocked == Blocked::MessageOnly;
    let filter = if messages_only { "*{m}" } else { "*" };
    let (addr, _server) = common::serve(Blocker, Default::default())
        .await
        .expect("spawn blocker");
    let gates = [Arc::new(Gate::default()), Arc::new(Gate::default())];
    let _release = ReleaseOnDrop(gates.clone());
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
    let (ended_tx, mut ended_rx) = mpsc::unbounded_channel();
    let sink = Arc::new(BlockingRequest {
        records: VecSink::new(),
        gates: gates.clone(),
        block_message,
        entered: entered_tx,
        cancelled: Notify::new(),
    });
    let logger = BinaryLogger::new(
        BinaryLogFilter::parse(filter).expect("filter"),
        sink.clone(),
    );
    let policy =
        r#"{"methodConfig":[{"name":[{}],"hedgingPolicy":{"maxAttempts":2,"hedgingDelay":"0s"}}]}"#;
    // With no header callback, cancellation can run as soon as the first
    // message enters the sink. Keep the second attempt behind its timer.
    let policy = if messages_only {
        policy.replace("0s", "60s")
    } else {
        policy.to_owned()
    };
    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(AttemptEnds(ended_tx))
        .binary_logger(logger)
        .service_config(&policy)
        .expect("hedging policy");
    let call = channel.unary::<_, HelloReply>(PATH, Request::new(common::req("hedge")));
    let handle = call.handle();
    let task = tokio::spawn(call);
    // A second attempt must send even while the first header is blocked.
    let attempts = if messages_only { 1 } else { 2 };
    let body_event = if block_message {
        ClientMessage
    } else {
        ClientHalfClose
    };
    let mut entered = Vec::new();
    for _ in 0..attempts {
        entered.push(
            tokio::time::timeout(BUDGET, entered_rx.recv())
                .await
                .expect("callback progress")
                .expect("sink event"),
        );
    }
    assert_eq!(entered.contains(&ClientHeader), !messages_only);
    assert!(entered.contains(&body_event), "{entered:?}");

    handle.cancel();
    let status = tokio::time::timeout(BUDGET, task)
        .await
        .expect("coordinator completed while a callback was blocked")
        .expect("call task joined")
        .expect_err("call was cancelled");
    assert_eq!(status.code(), Code::Cancelled);
    let before_release = sink
        .records
        .records()
        .iter()
        .filter(|record| record.entry.event == EventType::Cancel)
        .count();
    assert_eq!(
        before_release,
        usize::from(messages_only),
        "only an actual header callback delays Cancel"
    );

    // A detached handle after the coordinator finishes cannot duplicate Cancel.
    handle.cancel();
    gates[0].release();
    tokio::time::timeout(BUDGET, sink.cancelled.notified())
        .await
        .expect("cancel emitted when no header callback remains");
    gates[1].release();

    for _ in 0..attempts {
        tokio::time::timeout(BUDGET, ended_rx.recv())
            .await
            .expect("hedged task finished")
            .expect("attempt end");
    }
    handle.cancel();
    // A blocked message callback may deliver its half-close after Cancel.
    // Sequence numbers preserve the logical order of the completed send.
    let mut records = sink.records.records();
    records.sort_by_key(|r| r.entry.sequence_id_within_call);
    let events: Vec<_> = records
        .iter()
        .map(|r| (r.entry.sequence_id_within_call, r.entry.event))
        .collect();
    let mut expected = vec![ClientMessage, ClientHalfClose, Cancel];
    if !messages_only {
        expected.insert(0, ClientHeader);
    }
    assert_eq!(events, (1..).zip(expected).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hedged_cancel_survives_coordinator_drop_with_header_and_message_blocked() {
    exercise_hedge_callbacks(Blocked::HeaderAndMessage).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hedged_cancel_waits_for_header_even_after_the_sibling_sent() {
    exercise_hedge_callbacks(Blocked::Header).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hedged_cancel_does_not_wait_for_a_filtered_header() {
    exercise_hedge_callbacks(Blocked::MessageOnly).await;
}
