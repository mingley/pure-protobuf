//! Hold the first response log entry until the peer sees a reset from the live upload.
use super::*;
use live_upload::{TrailerBlock, TrailerOrder};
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

fn check_log(sink: &VecSink, stop: Stop, selected: Option<Code>, marker: &str) {
    let mut expected = vec![
        EventType::ClientHeader,
        EventType::ClientMessage,
        EventType::ServerHeader,
        EventType::ServerMessage,
    ];
    if stop != Stop::Encoder {
        expected.push(EventType::Cancel);
    }
    if selected.is_some() {
        expected.push(EventType::ServerTrailer);
    }
    let records = sink.records();
    assert_eq!(
        records.len(),
        expected.len(),
        "{stop:?} {selected:?}: {records:?}"
    );
    let call_id = records.first().expect("logged call").entry.call_id;
    for (i, (record, event)) in records.iter().zip(expected).enumerate() {
        assert_eq!(record.entry.call_id, call_id);
        assert_eq!(record.entry.sequence_id_within_call, i as u64 + 1);
        assert_eq!(record.entry.event, event);
        if event == EventType::ServerTrailer {
            let Some(Payload::Trailer(trailer)) = &record.entry.payload else {
                panic!("expected peer trailer");
            };
            assert_eq!(trailer.status_code, selected.expect("selected peer") as u32);
            assert!(!record.entry.payload_truncated);
            assert_eq!(trailer.metadata.len(), 1);
            let (key, value) = trailer.metadata.first().expect("peer marker");
            assert_eq!(key, "x-source");
            assert!(value == marker.as_bytes(), "incomplete logged trailer");
        }
    }
}

// The probe spends one token before deciding whether it may retry.
// Test both sides of that decision for each possible accounting error.
#[derive(Clone, Copy, Debug)]
enum Budget {
    Full,
    Half,
    SingleCredit,
    SingleDebit,
}

async fn check(
    stop: Stop,
    scope: RetryScope,
    budget: Budget,
    foreign: &Status,
    trailers: Option<(Code, TrailerOrder)>,
    block: TrailerBlock,
) {
    let reply = Reply {
        terminal: trailers.map_or(Terminal::ReplyDuringUpload, |(code, order)| {
            Terminal::UploadTrailers(code, order, block)
        }),
        ..Reply::ok(BIDI)
    };
    let (at_threshold, credit, limit) = match budget {
        Budget::Full => (false, 4, 4),
        Budget::Half => (true, 4, 4),
        Budget::SingleCredit => (true, 1, 4),
        Budget::SingleDebit => (false, 4, 6),
    };
    let (channel, peer) = budget_peer_with_limit(reply, at_threshold, scope, credit, limit).await;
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
    if matches!(trailers, Some((_, TrailerOrder::BeforeRead))) {
        peer.observed.queued.acknowledged.notified().await;
    }
    let read = tokio::spawn(async move {
        let first = stream.message().await;
        (first, stream)
    });
    sink.entered.notified().await;
    let queued = &peer.observed.queued;
    match trailers {
        Some((_, TrailerOrder::DuringLog)) => {
            queued.release.notify_one();
            queued.acknowledged.notified().await;
        }
        Some((_, TrailerOrder::InFlight | TrailerOrder::BeforeContinuation)) => {
            queued.release.notify_one();
            queued.in_flight.notified().await;
        }
        _ => {}
    }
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
    let marker = block.marker();
    let selected = match trailers {
        None
        | Some((
            _,
            TrailerOrder::InFlight | TrailerOrder::BeforeContinuation | TrailerOrder::AfterReset,
        )) => None,
        Some((_, _)) if stop == Stop::Handle => None,
        Some((code, _)) => Some(code),
    };
    if stop == Stop::Handle {
        let error = first.expect_err("handle cancellation preempts the logged message");
        assert_eq!(error.code(), Code::Cancelled);
        assert_eq!(error.metadata().get("x-source"), None);
        assert_eq!(error.retry_pushback(), None);
    } else {
        assert_reply(first.expect("read").expect("first reply"), "reply");
        let end = stream.message().await;
        if selected == Some(Code::Ok) {
            assert!(end.expect("peer OK").is_none());
            assert_eq!(
                stream.trailers().await.expect("trailers").get("x-source"),
                Some(marker)
            );
        } else {
            let error = end.expect_err("reset or peer rejection after headers");
            assert_eq!(error.code(), selected.unwrap_or(Code::Cancelled));
            assert_eq!(error.metadata().get("x-source"), selected.map(|_| marker));
            let refusal = (selected == Some(Code::InvalidArgument))
                .then_some(pbrs_grpc::Pushback::DoNotRetry);
            assert_eq!(error.retry_pushback(), refusal);
        }
    }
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
    check_log(&sink.captured, stop, selected, marker);
    let after = channel.retry_stats();
    assert_eq!(after.pushback_refusals, before.pushback_refusals);
    assert_eq!(after.policy_retries, before.policy_retries);
    let retries = match budget {
        // A qualifying peer error or refusal takes 4 -> 3 before the probe.
        Budget::Full => match selected {
            None | Some(Code::Ok) => true,
            Some(Code::InvalidArgument) => false,
            Some(_) => matches!(scope, RetryScope::ProbeOnly),
        },
        Budget::Half => selected == Some(Code::Ok),
        // Two credits from half would allow an extra attempt.
        Budget::SingleCredit => false,
        // Two debits from six would block the extra attempt.
        Budget::SingleDebit => true,
    };
    assert_upload_probe(&channel, &peer, at_threshold, retries).await;
    let attempts = 2 + 2 * usize::from(at_threshold) + usize::from(retries);
    peer.finish_counts(attempts, attempts - 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bidi_upload_during_response_logging() {
    let foreign = foreign_refusal().await;
    for stop in [Stop::Sender, Stop::Encoder, Stop::Handle] {
        for scope in [RetryScope::All, RetryScope::ProbeOnly] {
            for budget in [Budget::Full, Budget::Half] {
                bounded(check(
                    stop,
                    scope,
                    budget,
                    &foreign,
                    None,
                    TrailerBlock::Single,
                ))
                .await;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn buffered_trailers_during_response_logging() {
    check_trailers(TrailerOrder::BeforeRead, TrailerBlock::Single).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn final_write_during_log_before_upload_reset() {
    check_trailers(TrailerOrder::DuringLog, TrailerBlock::Single).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn final_write_during_log_in_flight_at_upload_reset() {
    check_trailers(TrailerOrder::InFlight, TrailerBlock::Single).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn final_write_during_log_is_rejected_after_upload_reset() {
    check_trailers(TrailerOrder::AfterReset, TrailerBlock::Single).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn split_trailers_across_an_upload_reset() {
    // AfterReset rejects the send before any frame can be written.
    for order in [
        TrailerOrder::BeforeRead,
        TrailerOrder::DuringLog,
        TrailerOrder::InFlight,
    ] {
        check_trailers(order, TrailerBlock::Split).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn split_trailers_reset_before_continuation() {
    check_trailers(TrailerOrder::BeforeContinuation, TrailerBlock::Split).await;
}

async fn check_trailers(order: TrailerOrder, block: TrailerBlock) {
    let foreign = foreign_refusal().await;
    for stop in [Stop::Sender, Stop::Encoder, Stop::Handle] {
        for scope in [RetryScope::All, RetryScope::ProbeOnly] {
            for code in [
                Code::Ok,
                Code::Unavailable,
                Code::Cancelled,
                Code::InvalidArgument,
            ] {
                let boundary = if code == Code::Ok {
                    Budget::SingleCredit
                } else {
                    Budget::SingleDebit
                };
                for budget in [Budget::Full, Budget::Half, boundary] {
                    eprintln!("{stop:?} {scope:?} {code:?} {budget:?} {order:?} {block:?}");
                    bounded(check(
                        stop,
                        scope,
                        budget,
                        &foreign,
                        Some((code, order)),
                        block,
                    ))
                    .await;
                }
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
