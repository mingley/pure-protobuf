//! Hold the first response log entry until the peer sees a reset from the live upload.
use super::*;
use pbrs_grpc::binlog::{LogRecord, Sink};

#[derive(Debug, Default)]
struct MessageGate {
    captured: VecSink,
    entered: Notify,
    release: Notify,
}

impl Sink for MessageGate {
    fn emit(&self, record: &LogRecord) {
        self.captured.emit(record);
        if record.entry.event == EventType::ServerMessage {
            self.entered.notify_one();
            // Only the reader waits. The writer must still progress and log
            // into this same sink on a different runtime worker.
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(bounded(self.release.notified()));
            });
        }
    }
}

#[derive(Debug)]
enum Upload {
    Empty,
    FailEncoding(Arc<AtomicUsize>),
}

impl pbrs_grpc::CodecMessage for Upload {
    fn encoded_len(&self) -> usize {
        0
    }

    fn encode_payload<W: pbrs::WireOut>(&self, _: &mut W) -> Result<(), Status> {
        if let Self::FailEncoding(count) = self {
            count.fetch_add(1, Ordering::SeqCst);
            return Err(Status::internal("request encoder failed"));
        }
        Ok(())
    }

    fn empty() -> Self {
        Self::Empty
    }

    fn decode_payload(_: Bytes) -> Result<Self, Status> {
        Err(Status::internal("upload only"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Sender,
    Encoder,
    Handle,
}

async fn check(stop: Stop, scope: RetryScope, at_threshold: bool, foreign: &Status) {
    let reply = Reply {
        terminal: Terminal::ReplyDuringUpload,
        ..Reply::ok(BIDI)
    };
    let (channel, peer) = budget_peer(reply, at_threshold, scope).await;
    let sink = Arc::new(MessageGate::default());
    let channel = channel
        .max_concurrent_rpcs(1)
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("helloworld.Greeter/StreamHello").expect("bidi filter"),
            sink.clone(),
        ));
    let before = channel.retry_stats();
    let (sender, call) = channel.bidi::<Upload, HelloReply>(BIDI, Request::new(()));
    let handle = call.handle();
    sender.send(Upload::Empty).await.expect("first request");
    peer.observed.release_headers.notify_one();
    let mut stream = call.await.expect("response headers").into_inner();
    let read = tokio::spawn(async move {
        let first = stream.message().await;
        (first, stream)
    });
    sink.entered.notified().await;
    assert!(!sender.is_closed());
    let errors = Arc::new(AtomicUsize::new(0));
    match stop {
        Stop::Sender => sender.clone().fail(foreign.clone()).await,
        Stop::Encoder => sender
            .send(Upload::FailEncoding(errors.clone()))
            .await
            .expect("queue failed encode"),
        Stop::Handle => handle.cancel(),
    }
    // Enqueueing the failure alone does not prove that the pump reached it.
    sender.closed().await;
    peer.observed.reset_after_reply.notified().await;
    sink.release.notify_one();
    let (first, mut stream) = read.await.expect("reader task");
    let error = if stop == Stop::Handle {
        first.expect_err("handle cancellation preempts the logged message")
    } else {
        assert_reply(first.expect("read").expect("first reply"), "reply");
        stream.message().await.expect_err("reset after headers")
    };
    assert_eq!(error.code(), Code::Cancelled);
    assert_eq!(error.retry_pushback(), None);
    assert!(stream.message().await.expect("fused").is_none());
    assert_eq!(handle.is_cancelled(), stop == Stop::Handle);
    assert_eq!(
        errors.load(Ordering::SeqCst),
        usize::from(stop == Stop::Encoder)
    );

    let closed = sender.send(Upload::Empty).await.expect_err("upload closed");
    assert_eq!(closed.code(), Code::Cancelled);
    // Release the RPC slot before probing the retry budget. Retain the
    // sender and handle so neither can account for the observed reset.
    drop(stream);
    let mut expected = vec![
        EventType::ClientHeader,
        EventType::ClientMessage,
        EventType::ServerHeader,
        EventType::ServerMessage,
    ];
    if stop != Stop::Encoder {
        expected.push(EventType::Cancel);
    }
    let records = sink.captured.records();
    assert_eq!(
        records.len(),
        expected.len(),
        "{stop:?} {scope:?}: {records:?}"
    );
    let call_id = records.first().expect("logged call").entry.call_id;
    for (i, (record, event)) in records.iter().zip(expected).enumerate() {
        assert_eq!(record.entry.call_id, call_id);
        assert_eq!(record.entry.sequence_id_within_call, i as u64 + 1);
        assert_eq!(record.entry.event, event);
    }
    let after = channel.retry_stats();
    assert_eq!(after.pushback_refusals, before.pushback_refusals);
    assert_eq!(after.policy_retries, before.policy_retries);
    assert_upload_probe(&channel, &peer, at_threshold, !at_threshold).await;
    let attempts = if at_threshold { 4 } else { 3 };
    peer.finish_counts(attempts, attempts - 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bidi_upload_during_response_logging() {
    let foreign = foreign_refusal().await;
    for stop in [Stop::Sender, Stop::Encoder, Stop::Handle] {
        for scope in [RetryScope::All, RetryScope::ProbeOnly] {
            for at_threshold in [false, true] {
                bounded(check(stop, scope, at_threshold, &foreign)).await;
            }
        }
    }
}

#[tokio::test]
async fn completed_bidi_response_holds_its_slot_until_drop() {
    let (channel, peer) = Peer::start(vec![Reply::ok(BIDI), Reply::ok(UNARY)]).await;
    let channel = channel.max_concurrent_rpcs(1);
    let client = pbrs_grpc::hello::GreeterClient::new(channel.clone());
    let (sender, call) = client.stream_hello(Request::new(()));
    sender.close();
    let mut stream = bounded(call).await.expect("bidi headers").into_inner();
    assert_reply(
        bounded(stream.message())
            .await
            .expect("read")
            .expect("reply"),
        "reply",
    );
    assert!(bounded(stream.message()).await.expect("EOF").is_none());
    let status = bounded(unary_call(&channel, UNARY))
        .await
        .expect_err("the response still owns the one slot");
    assert_eq!(status.code(), Code::ResourceExhausted);
    drop(stream);
    let reply = bounded(unary_call(&channel, UNARY))
        .await
        .expect("slot released");
    assert_reply(reply.into_inner(), "reply");
    peer.finish(2).await;
}
