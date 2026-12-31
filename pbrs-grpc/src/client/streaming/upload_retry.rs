//! Sequential A6 retries for native uploads. Replacements send retained
//! envelopes first, then resume the same live sender for either response shape.

use super::{
    AttemptGuard, AttemptLabels, ByteBudgetTracker, BytePermit, Bytes, CallGuard, CallLogger,
    CancellationReason, Code, CodecMessage, HeaderValue, OutBatch, PolicyDecision,
    PolicyRetryDispatch, RejectionReason, ResetSend, Response, SegFrame, Status, Wire, backend,
    cancel_attempt, charge_upload_failure, checked_budget_frame_len, finish_attempt, finish_unary,
    first_of, note_client_stream_end, policy_retry_delay, prefer_deadline, reject_attempt,
    remaining_timeout, response_commits, retry_exhausted, upload_failure_status, upload_timed_out,
};
use crate::client::call::meter_attempt;
use crate::client::{
    Channel,
    call::Opened,
    retry::{POLICY_REPLAY_BYTES, PolicyAttempt, RetryWindow},
};
use crate::codec::HEADER_LEN;
use crate::rpc_cancel::RpcCancel;
use crate::service_config::{CallRetryThrottle, RetryPolicy, RetryThrottler};
use crate::stream::{Item, Streaming};
use crate::telemetry::OwnedCallLabels;
use crate::transport::SendStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::time::Instant;

// Separate from the send budget. Holding a send permit while sleeping could
// starve unrelated calls, or deny the very first send when storage is full.
const SHARED_REPLAY_BYTES: usize = 16 * 1024 * 1024;

struct Stored {
    bytes: Bytes,
    send_charge: usize,
}

struct Replay {
    frames: Vec<Stored>,
    // Preclosed input must be fully recorded. Live input can resume its
    // original receiver after replaying every consumed message.
    count: Option<usize>,
    remaining: usize,
    permit: BytePermit,
}

impl Replay {
    fn new(count: Option<usize>, limit: Option<usize>, shared: &ByteBudgetTracker) -> Option<Self> {
        let slots = count.unwrap_or(0).checked_mul(size_of::<Stored>())?;
        let permit = shared.try_acquire(slots).ok()?;
        let mut frames = Vec::new();
        frames.try_reserve_exact(count.unwrap_or(0)).ok()?;
        Some(Self {
            frames,
            count,
            remaining: limit.unwrap_or(POLICY_REPLAY_BYTES),
            permit,
        })
    }

    fn retain(
        &mut self,
        frame: &SegFrame,
        send_charge: usize,
        shared: &ByteBudgetTracker,
    ) -> Option<()> {
        self.retain_segments(
            frame.total_len(),
            frame.segments().map(AsRef::as_ref),
            send_charge,
            shared,
        )
    }

    fn retain_segments<'a>(
        &mut self,
        len: usize,
        segments: impl Iterator<Item = &'a [u8]>,
        send_charge: usize,
        shared: &ByteBudgetTracker,
    ) -> Option<()> {
        // Payload limits exclude *each* prefix. The shared budget includes
        // prefixes and slots, so empty messages still consume storage.
        self.remaining = self.remaining.checked_sub(len.checked_sub(HEADER_LEN)?)?;
        if self.frames.len() == self.frames.capacity() {
            // Unknown-length inputs grow geometrically. Charge spare slots
            // before reserving them, including for empty messages.
            let extra = self.frames.len().max(1);
            let slots = extra.checked_mul(size_of::<Stored>())?;
            shared.acquire_into(&mut self.permit, slots).ok()?;
            self.frames.try_reserve_exact(extra).ok()?;
        }
        shared.acquire_into(&mut self.permit, len).ok()?;
        // Compact shared slices: a few wire bytes could pin a much larger
        // caller allocation throughout backoff.
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).ok()?;
        for segment in segments {
            bytes.extend_from_slice(segment);
        }
        self.frames.push(Stored {
            bytes: bytes.into(),
            send_charge,
        });
        Some(())
    }
}

// A bidi writer can run on a different task. The response can commit
// while a write waits for HTTP/2 window credit. No guard spans an await.
type Buffer = tokio::sync::Mutex<Option<Arc<Replay>>>;

// Before a retry, the client-streaming writer is dropped in place and
// the bidi writer is joined. Only one writer ever consumes this queue.
// The response path never needs the producer lock.
struct Producer<Req> {
    rx: Streaming<Req>,
    pending: Vec<Item<Req>>,
}

impl<Req> Producer<Req> {
    // Peek at most one queued item after backoff. Leave ordinary input
    // behind the saved prefix and never wait for the next message.
    fn queued_failure(&mut self, tap: Option<&CallLogger>) -> Option<Status> {
        if self.pending.is_empty() {
            self.rx.try_recv_many(&mut self.pending, 1);
        }
        let index = self.pending.iter().position(Result::is_err)?;
        let error = self.pending.remove(index).err()?;
        Some(upload_failure_status(*error, tap, false))
    }
}

type SharedProducer<Req> = Arc<tokio::sync::Mutex<Producer<Req>>>;

enum Input<Req> {
    Original(Vec<Item<Req>>),
    Retry(Arc<Replay>),
    Resumable(SharedProducer<Req>, Option<Arc<Replay>>),
}

enum UploadEnd {
    Sent,
    Reset,
    WriteFailed(Status),
}

struct Attempt<'a> {
    wire: Wire,
    deadline: Option<Instant>,
    cancel: &'a RpcCancel,
    tap: Option<&'a CallLogger>,
    send_budget: &'a ByteBudgetTracker,
    shared: &'a ByteBudgetTracker,
    closing: Option<&'a AtomicBool>,
    socket: Option<crate::channelz::SocketId>,
}

impl Attempt<'_> {
    async fn send_live<Req: CodecMessage>(
        &self,
        send: &mut backend::SendStream,
        producer: SharedProducer<Req>,
        replay: &Buffer,
    ) -> Result<UploadEnd, Status> {
        let mut producer = producer.lock().await;
        let Producer { rx, pending } = &mut *producer;
        let mut recording = true;
        let end = super::pump_outbound_budget(
            send,
            rx,
            Some(pending),
            super::CallSignals {
                cancel: self.cancel,
                deadline: self.deadline,
            },
            self.wire,
            self.send_budget,
            self.tap,
            self.socket,
            self.closing,
            |batch, item, hint| {
                if !recording {
                    return batch.encode_measured(item, hint);
                }
                let len = hint.encoded_len;
                batch.encode_observed(item, hint, |wire_len, segments| {
                    // The pump already checked the uncompressed send charge.
                    // Never stall a first send for optional retry storage.
                    recording = replay.try_lock().ok().is_some_and(|mut guard| {
                        let Some(r) = guard.as_mut().and_then(Arc::get_mut) else {
                            // A retained prefix is only usable if every newly
                            // consumed message can extend it.
                            *guard = None;
                            return false;
                        };
                        if r.retain_segments(wire_len, segments, len + HEADER_LEN, self.shared)
                            .is_none()
                        {
                            *guard = None;
                            return false;
                        }
                        true
                    });
                })
            },
        )
        .await;
        match end {
            super::PumpEnd::HalfClosed => {
                if !recording {
                    replay.lock().await.take();
                }
                Ok(UploadEnd::Sent)
            }
            super::PumpEnd::Failed(status) => Err(status),
            super::PumpEnd::Reset => Ok(UploadEnd::Reset),
        }
    }

    async fn send<Req: CodecMessage>(
        &self,
        send: &mut backend::SendStream,
        input: Input<Req>,
        replay: &Buffer,
    ) -> Result<UploadEnd, Status> {
        let (original, saved, producer) = match input {
            Input::Resumable(producer, None) => {
                return self.send_live(send, producer, replay).await;
            }
            Input::Original(items) => (items, None, None),
            Input::Retry(saved) => (Vec::new(), Some(saved), None),
            Input::Resumable(producer, saved) => (Vec::new(), saved, Some(producer)),
        };
        let entry = self.socket.and_then(crate::channelz::socket_entry);
        let mut batch = OutBatch::new_closed_upload(self.wire);
        // A live input may be much larger than its send budget. Release
        // each replayed message's send permit once HTTP/2 accepts it.
        let live_retry = saved.as_ref().is_some_and(|r| r.count.is_none());
        let mut frames = saved.as_ref().map(|r| r.frames.iter());
        let mut original = original.into_iter();
        let mut permit = BytePermit::empty();
        let mut queued = Vec::new();
        let mut queued_bytes = 0usize;
        let signals = super::CallSignals {
            cancel: self.cancel,
            deadline: self.deadline,
        };
        loop {
            signals.check()?;
            let (frame, last) = if let Some(sending) = frames.as_mut() {
                let Some(stored) = sending.next() else {
                    break;
                };
                self.send_budget
                    .acquire_into(&mut permit, stored.send_charge)?;
                (SegFrame::single(stored.bytes.clone()), sending.len() == 0)
            } else {
                let Some(item) = original.next() else { break };
                let item = item.map_err(|error| upload_failure_status(*error, self.tap, false))?;
                let len = item.message.encoded_len();
                signals.check()?;
                let charge = checked_budget_frame_len(len, self.wire.limits)?;
                self.send_budget.acquire_into(&mut permit, charge)?;
                let hint = signals.measure(&item, len, 1)?;
                batch
                    .encode_measured(item, hint)
                    .map_err(Status::into_application_error)?;
                signals.check()?;
                let frame = batch
                    .take_frame()
                    .ok_or_else(|| Status::internal("missing upload frame"))?;
                let mut retained = replay.lock().await;
                // Only the first attempt appends. Once complete, all retries
                // borrow the same immutable frames and their shared charge.
                if let Some(r) = retained.as_mut().and_then(Arc::get_mut) {
                    if r.retain(&frame, charge, self.shared).is_none() {
                        // Commit without interrupting the first transmission.
                        *retained = None;
                    }
                }
                (frame, original.len() == 0)
            };
            // The original encoder logged each saved frame. New messages
            // from a resumed producer still go through the live encoder.
            if let Some(tap) = self.tap {
                tap.note_sent(frame.total_len());
                if saved.is_none() {
                    tap.log_written_frame(&frame);
                }
            }
            if let Some(entry) = &entry {
                entry.add_messages(true, 1);
            }
            queued_bytes = queued_bytes.saturating_add(frame.total_len());
            queued.push(frame);
            // Match the no-deadline closed upload's aggregate admission and
            // the deadline pump's byte-bounded batches.
            if last
                || live_retry
                || (self.deadline.is_some()
                    && queued_bytes >= crate::wire::encode::STREAM_BATCH_BYTES)
            {
                for frame in queued.drain(..) {
                    signals.check()?;
                    if let Err(status) =
                        crate::wire::send::send_frame(send, frame, false, self.wire.send_buffer)
                            .await
                    {
                        return Ok(UploadEnd::WriteFailed(status));
                    }
                }
                permit = BytePermit::empty();
                queued_bytes = 0;
            }
        }
        if let Some(producer) = producer {
            // Release the writer's replay reference before recording new
            // frames. Even an empty channel is not EOF while a sender lives.
            drop(saved);
            return self.send_live(send, producer, replay).await;
        }
        if let Err(status) = super::half_close_upload(send, self.tap, self.closing) {
            return Ok(UploadEnd::WriteFailed(status));
        }
        Ok(UploadEnd::Sent)
    }

    async fn run<Req: CodecMessage + Send, Resp: CodecMessage + Send>(
        &self,
        send: backend::SendStream,
        response: backend::ResponseFuture,
        input: Input<Req>,
        replay: &Buffer,
    ) -> (Result<Response<Resp>, Status>, bool) {
        let live = matches!(input, Input::Resumable(..));
        let mut send = ResetSend::new(send);
        let mut eligible = false;
        let mut sent = false;
        let exchange = async {
            let receive = async {
                let head = response.await.map_err(Status::from_h2_post_dispatch)?;
                eligible = !response_commits(&head);
                if !eligible {
                    replay.lock().await.take();
                }
                finish_unary::<Resp>(head, &self.wire, self.tap, self.cancel).await
            };
            tokio::pin!(receive);
            let write = self.send(send.stream_mut(), input, replay);
            tokio::pin!(write);
            tokio::select! {
                biased;
                result = &mut write => match result? {
                    UploadEnd::Sent => {
                        sent = true;
                        receive.await
                    }
                    UploadEnd::Reset => receive.await,
                    UploadEnd::WriteFailed(status) => {
                        // NO_ERROR can follow a valid early response. Unlike
                        // a producer/codec error, it must not mask that result.
                        let peer_finished = std::error::Error::source(&status)
                            .and_then(|e| e.downcast_ref::<crate::transport::Error>())
                            .is_some_and(|e| e.is_remote() && e.is_reset()
                                && e.reason() == Some(crate::transport::Reason::NO_ERROR));
                        if peer_finished {
                            receive.await
                        } else {
                            super::poll_now(receive.as_mut()).unwrap_or(Err(status))
                        }
                    }
                },
                result = &mut receive => result,
            }
        };
        let result = first_of(exchange, self.cancel, self.deadline).await;
        let result = prefer_deadline(result, self.deadline);
        send.live = !sent
            || result
                .as_ref()
                .is_err_and(|s| matches!(s.code(), Code::Cancelled | Code::DeadlineExceeded));
        if live && result.is_err() {
            if let Some(tap) = self.tap {
                tap.log_pending_streaming_sender_failure();
            }
        }
        note_client_stream_end(self.socket, &result);
        // A trailers-only rejection can interrupt the writer. Dropping the
        // exchange returns the unencoded tail to the retained producer.
        // Only reset cleanup depends on the request half-close.
        (result, eligible)
    }
}

/// Inputs selected once, before the first attempt opens a connection.
pub(super) struct Prepared<'a> {
    pub channel: &'a Channel,
    pub path: &'static str,
    pub md: &'a crate::metadata::Metadata,
    pub user_agent: &'a HeaderValue,
    pub wait: bool,
    pub compress: bool,
    pub wire: Wire,
    pub timeout: Option<Duration>,
    pub deadline: Option<Instant>,
    pub cancel: &'a RpcCancel,
    pub policy: &'a RetryPolicy,
    pub throttler: Option<&'a RetryThrottler>,
    pub throttle: Option<CallRetryThrottle>,
}

// The retry loop owns attempt lifetimes, dispatch and accounting. Only the
// exchange and ownership of the successful response differ by RPC shape.
trait ResponseMode {
    type Body<T>;
    const STREAMING: bool;

    fn exchange<Req: CodecMessage + Send + 'static, Resp: CodecMessage + Send + 'static>(
        &mut self,
        attempt: &Attempt<'_>,
        opened: Opened,
        input: Input<Req>,
        replay: &mut Buffer,
    ) -> impl Future<Output = (Result<Response<Self::Body<Resp>>, Status>, bool)> + Send;

    fn commit<Resp>(
        response: Response<Self::Body<Resp>>,
        throttle: Option<CallRetryThrottle>,
        cancel_log: Option<crate::rpc_cancel::UnaryCancelLog>,
        attempt: &mut Option<AttemptGuard>,
    ) -> Response<Self::Body<Resp>>;
}

struct Unary;

impl ResponseMode for Unary {
    type Body<T> = T;
    const STREAMING: bool = false;

    async fn exchange<Req: CodecMessage + Send + 'static, Resp: CodecMessage + Send + 'static>(
        &mut self,
        attempt: &Attempt<'_>,
        mut opened: Opened,
        input: Input<Req>,
        replay: &mut Buffer,
    ) -> (Result<Response<Resp>, Status>, bool) {
        let (response, eligible) = attempt
            .run(opened.send, opened.resp_fut, input, replay)
            .await;
        opened
            .load
            .finish(response.as_ref().map(Response::trailers));
        (response, eligible)
    }

    fn commit<Resp>(
        response: Response<Resp>,
        throttle: Option<CallRetryThrottle>,
        _cancel_log: Option<crate::rpc_cancel::UnaryCancelLog>,
        attempt: &mut Option<AttemptGuard>,
    ) -> Response<Resp> {
        finish_attempt(attempt, &Status::ok());
        if let Some(bucket) = throttle {
            bucket.success();
        }
        response
    }
}

struct Bidi {
    permit: Option<crate::client::call::RpcPermit>,
}

// For preclosed input, snapshot the first flag on receipt of the head
// and check the second after the failed writer exits. Live input keeps
// its receiver and can resume without either flag.
struct BidiRecording {
    buffer: Buffer,
    closing: AtomicBool,
    sent: AtomicBool,
}

/// Owned by the independent send task. A replacement already owns its
/// immutable frames, so a concurrent header cannot truncate that write.
pub(super) struct BidiInput<Req> {
    input: Input<Req>,
    recording: Arc<BidiRecording>,
    budget: ByteBudgetTracker,
    shared: ByteBudgetTracker,
}

impl<Req: CodecMessage + Send> BidiInput<Req> {
    pub(super) async fn pump(
        self,
        send: &mut backend::SendStream,
        cancel: &RpcCancel,
        wire: Wire,
        tap: Option<&CallLogger>,
        deadline: Option<Instant>,
        socket: Option<crate::channelz::SocketId>,
    ) -> super::PumpEnd {
        let attempt = Attempt {
            wire,
            deadline,
            cancel,
            tap,
            send_budget: &self.budget,
            shared: &self.shared,
            closing: Some(&self.recording.closing),
            socket,
        };
        match attempt.send(send, self.input, &self.recording.buffer).await {
            Ok(UploadEnd::Sent) => {
                self.recording.sent.store(true, Ordering::Release);
                super::PumpEnd::HalfClosed
            }
            Ok(UploadEnd::Reset) => super::PumpEnd::Reset,
            Ok(UploadEnd::WriteFailed(_)) => {
                send.send_reset(crate::transport::Reason::INTERNAL_ERROR);
                super::PumpEnd::Reset
            }
            Err(status) => {
                // A local input, codec or admission failure makes the prefix
                // unusable even when a peer rejection wins the response race.
                // Clear the recording synchronously. Only a committed
                // response can be taking the buffer before this writer exits.
                if let Ok(mut buffer) = self.recording.buffer.try_lock() {
                    *buffer = None;
                }
                super::PumpEnd::Failed(status)
            }
        }
    }
}

impl ResponseMode for Bidi {
    type Body<T> = Streaming<T>;
    const STREAMING: bool = true;

    async fn exchange<Req: CodecMessage + Send + 'static, Resp: CodecMessage + Send + 'static>(
        &mut self,
        attempt: &Attempt<'_>,
        mut opened: Opened,
        input: Input<Req>,
        replay: &mut Buffer,
    ) -> (Result<Response<Streaming<Resp>>, Status>, bool) {
        let recording = Arc::new(BidiRecording {
            buffer: std::mem::take(replay),
            closing: AtomicBool::new(false),
            sent: AtomicBool::new(false),
        });
        let resumable = matches!(input, Input::Resumable(..));
        let upload = BidiInput {
            input,
            recording: Arc::clone(&recording),
            budget: attempt.send_budget.clone(),
            shared: attempt.shared.clone(),
        };
        let mut eligible = false;
        let result = super::run_bidi_live(
            opened.resp_fut,
            opened.send,
            super::BidiUpload::Policy(Box::new(upload)),
            |head| {
                // Only a retained receiver can supply input that has
                // not yet been encoded when this response arrives.
                eligible = !response_commits(head)
                    && (resumable || recording.closing.load(Ordering::Acquire));
            },
            attempt.cancel.clone(),
            attempt.wire,
            attempt.tap.cloned(),
            attempt.deadline,
            attempt.socket,
        )
        .await;
        opened.load.observe_headers(&result);
        // Release saved bytes even when a successful response is returned
        // while the original producer remains open.
        let retained = recording.buffer.lock().await.take();
        eligible &= resumable || recording.sent.load(Ordering::Acquire);
        if eligible {
            *replay.get_mut() = retained;
        }
        let response = result.map(|response| {
            super::pool::attach_conn(
                response,
                opened.lease,
                opened.driver,
                Some(attempt.cancel.clone()),
                self.permit.take(),
                attempt.socket,
                opened.load,
            )
        });
        (response, eligible)
    }

    fn commit<Resp>(
        mut response: Response<Streaming<Resp>>,
        throttle: Option<CallRetryThrottle>,
        cancel_log: Option<crate::rpc_cancel::UnaryCancelLog>,
        attempt: &mut Option<AttemptGuard>,
    ) -> Response<Streaming<Resp>> {
        // The final stream result, not receipt of headers, settles the bucket.
        if let Some(bucket) = throttle {
            response.get_mut().bind_retry_throttle(bucket);
        }
        response.map(|stream| {
            stream
                .bind_cancel_log(cancel_log)
                .bind_telemetry(None, attempt.take())
        })
    }
}

pub(super) async fn execute<
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
>(
    prepared: Prepared<'_>,
    labels: Option<Box<OwnedCallLabels>>,
    call: &mut CallGuard,
    rx: Streaming<Req>,
) -> Result<Response<Resp>, Status> {
    execute_with::<Req, Resp, Unary>(prepared, labels, call, rx, Unary).await
}

pub(super) async fn execute_bidi<
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
>(
    prepared: Prepared<'_>,
    labels: Option<Box<OwnedCallLabels>>,
    call: &mut CallGuard,
    rx: Streaming<Req>,
    permit: Option<crate::client::call::RpcPermit>,
) -> Result<Response<Streaming<Resp>>, Status> {
    execute_with::<Req, Resp, Bidi>(prepared, labels, call, rx, Bidi { permit }).await
}

// Check Send while the response mode is generic. Otherwise the compiler
// must prove it through the lifetime-dependent exchange of each upload.
fn execute_with<Req, Resp, M>(
    prepared: Prepared<'_>,
    labels: Option<Box<OwnedCallLabels>>,
    call: &mut CallGuard,
    rx: Streaming<Req>,
    mode: M,
) -> impl Future<Output = Result<Response<M::Body<Resp>>, Status>> + Send
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
    M: ResponseMode + Send,
    M::Body<Resp>: Send,
{
    retry_loop::<Req, Resp, M>(prepared, labels, call, rx, mode)
}

async fn retry_loop<Req, Resp, M>(
    prepared: Prepared<'_>,
    labels: Option<Box<OwnedCallLabels>>,
    call: &mut CallGuard,
    mut rx: Streaming<Req>,
    mut mode: M,
) -> Result<Response<M::Body<Resp>>, Status>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
    M: ResponseMode,
{
    let Prepared {
        channel,
        path,
        md,
        user_agent,
        wait,
        compress,
        wire,
        timeout,
        deadline,
        cancel,
        policy,
        throttler,
        throttle,
    } = prepared;
    let stats = &channel.local.retry_stats;
    stats.record_call();
    let observer = &channel.local.observer;
    let tap = channel
        .local
        .binlog
        .as_ref()
        .and_then(|binlog| binlog.start_call(path, crate::binlog::Logger::Client));
    if let Some(log) = &tap {
        log.defer_retry_trailers();
    }
    let cancel_log = tap
        .as_ref()
        .map(|logger| cancel.observe_unary_cancel(logger));
    let shared = channel
        .inner
        .upload_replay
        .get_or_init(|| ByteBudgetTracker::with_limit(SHARED_REPLAY_BYTES));
    let mut live = None;
    let (mut input, count) = match rx.drain_closed_channel() {
        Some(items) => {
            let count = items.len();
            (Input::Original(items), Some(count))
        }
        None => {
            let producer = Arc::new(tokio::sync::Mutex::new(Producer {
                rx,
                pending: Vec::new(),
            }));
            live = Some(Arc::clone(&producer));
            (Input::Resumable(producer, None), None)
        }
    };
    let mut replay =
        Buffer::new(Replay::new(count, wire.limits.max_encoding(), shared).map(Arc::new));
    let mut attempts = 1;
    let mut backoff = 0;
    let mut dispatch = PolicyRetryDispatch::new(stats);
    let result = loop {
        if cancel.is_cancelled() {
            break Err(Status::cancelled());
        }
        if let Err(status) = remaining_timeout(deadline) {
            break Err(status);
        }
        let mut guard = observer
            .as_ref()
            .zip(labels.as_deref())
            .map(|(obs, labels)| {
                obs.on_attempt_start(&AttemptLabels::new(labels.as_borrowed(), attempts));
                AttemptGuard::new(
                    observer.clone(),
                    Some(Box::new(labels.clone())),
                    attempts,
                    std::time::Instant::now(),
                )
            });
        let attempt_tap = meter_attempt(guard.as_ref(), tap.as_ref());
        let queued = observer.as_ref().map(|_| Instant::now());
        let opened = channel
            .open_retrying_in::<crate::rt::TokioRuntime>(
                cancel.clone(),
                timeout,
                deadline,
                wait,
                path,
                md,
                compress,
                user_agent,
                tap.as_ref(),
                attempts - 1,
            )
            .await;
        let opened = match opened {
            Ok(opened) => opened,
            Err(status) => {
                if cancel.is_cancelled() {
                    cancel_attempt(&mut guard, CancellationReason::CallerCancelled);
                } else if status.code() == Code::DeadlineExceeded {
                    cancel_attempt(&mut guard, CancellationReason::DeadlineExceeded);
                } else {
                    reject_attempt(&mut guard, RejectionReason::SetupFailed, &status);
                    call.reject(RejectionReason::SetupFailed, &status);
                }
                finish_attempt(&mut guard, &status);
                break Err(status);
            }
        };
        dispatch.on_headers_opened();
        if let (Some(obs), Some(labels), Some(queued)) = (observer, labels.as_deref(), queued) {
            obs.on_queue_wait(&labels.as_borrowed(), queued.elapsed());
        }
        let attempt = Attempt {
            wire,
            deadline,
            cancel,
            tap: attempt_tap.as_ref(),
            send_budget: &channel.local.byte_budget,
            shared,
            closing: None,
            socket: opened.channelz_socket,
        };
        let (response, trailers_only) = mode
            .exchange::<Req, Resp>(&attempt, opened, input, &mut replay)
            .await;
        let status = match response {
            Ok(response) => {
                let result = channel
                    .apply_response_hooks(path, response)
                    .map(|response| {
                        if !M::STREAMING {
                            if let (Some(obs), Some(labels)) = (observer, labels.as_deref()) {
                                obs.on_bytes_received(&labels.as_borrowed(), 0);
                            }
                        }
                        M::commit(response, throttle, cancel_log, &mut guard)
                    });
                if let Err(status) = &result {
                    finish_attempt(&mut guard, status);
                }
                break result;
            }
            Err(status) => status,
        };
        // Expiry during logging can rule out another attempt without
        // cancelling the response already selected.
        let window = RetryWindow::current(cancel, deadline);
        if cancel.is_cancelled() {
            cancel_attempt(&mut guard, CancellationReason::CallerCancelled);
        } else if upload_timed_out(&status, deadline) {
            cancel_attempt(&mut guard, CancellationReason::DeadlineExceeded);
        }
        finish_attempt(&mut guard, &status);
        // A live producer supplies the remainder after the retained prefix.
        // A preclosed request must already be fully represented.
        let Some(retained) = replay.get_mut().as_ref().filter(|r| {
            trailers_only
                && status.is_peer_or_transport_error()
                && r.count.is_none_or(|n| r.frames.len() == n)
        }) else {
            charge_upload_failure(throttle.as_ref(), &status, cancel, deadline);
            break Err(status);
        };
        // policy_retry_delay already accounts for qualifying failures, even
        // on the last attempt. Do not also charge the single-send path.
        match policy_retry_delay(
            throttler,
            Some(policy),
            &status,
            PolicyAttempt::Retained(attempts),
            &mut backoff,
            false,
            window,
        ) {
            PolicyDecision::Proceed {
                delay,
                via_pushback,
            } => {
                if let Some(log) = &tap {
                    log.resolve_retry_trailer(None);
                }
                let sleep = async {
                    tokio::time::sleep(delay).await;
                    Ok(())
                };
                if let Err(status) = first_of(sleep, cancel, deadline).await {
                    break Err(status);
                }
                // Take the writer's reference before racing with headers.
                // Even an immediate commitment cannot truncate this send.
                input = match &live {
                    Some(producer) => {
                        if let Some(status) = producer.lock().await.queued_failure(tap.as_ref()) {
                            break Err(status);
                        }
                        Input::Resumable(Arc::clone(producer), Some(Arc::clone(retained)))
                    }
                    None => Input::Retry(Arc::clone(retained)),
                };
                call.note_retry(|r| {
                    r.retries += 1;
                    r.delay += delay;
                });
                dispatch.arm(via_pushback, false);
                attempts += 1;
                continue;
            }
            PolicyDecision::Throttled => stats.record_throttled(),
            PolicyDecision::PushbackRefused => stats.record_pushback_refusal(),
            PolicyDecision::Declined => {
                if retry_exhausted(Some(policy), &status, attempts, false, window) {
                    stats.record_exhausted();
                }
            }
        }
        break Err(status);
    };
    if let (Some(log), Err(status)) = (&tap, &result) {
        log.resolve_retry_trailer(Some(status));
    }
    if cancel.is_cancelled() {
        call.cancel(CancellationReason::CallerCancelled);
    } else if result
        .as_ref()
        .is_err_and(|status| upload_timed_out(status, deadline))
    {
        call.cancel(CancellationReason::DeadlineExceeded);
    }
    stats.record_committed(result.is_ok());
    match &result {
        // The response stream reports the call once it ends.
        Ok(_) if M::STREAMING => {}
        Ok(_) => call.finish(&Status::ok()),
        Err(status) => call.finish(status),
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    mod contention;

    type UploadAttempt = (
        http::Request<h2::RecvStream>,
        h2::server::SendResponse<Bytes>,
    );

    #[allow(clippy::expect_used, reason = "in-memory HTTP/2 peer")]
    async fn upload_peer() -> (
        Channel,
        tokio::sync::mpsc::UnboundedReceiver<UploadAttempt>,
        tokio::task::JoinHandle<()>,
    ) {
        let (client, peer) = tokio::io::duplex(64 * 1024);
        let (tx, requests) = tokio::sync::mpsc::unbounded_channel();
        let server = tokio::spawn(async move {
            let mut conn = h2::server::handshake(peer).await.expect("handshake");
            while let Some(open) = conn.accept().await {
                if tx.send(open.expect("request headers")).is_err() {
                    break;
                }
            }
        });
        let channel = Channel::from_io(client, "localhost")
            .await
            .expect("channel");
        (channel, requests, server)
    }

    #[tokio::test]
    #[allow(
        clippy::expect_used,
        reason = "in-memory HTTP/2 peer and test assertions"
    )]
    async fn live_replays_share_storage_until_ordinary_headers() {
        use crate::{HelloReply, HelloRequest, Request};
        tokio::time::timeout(Duration::from_secs(15), async {
            let (channel, mut requests, server) = upload_peer().await;
            let channel = channel
                .service_config(
                    r#"{"methodConfig":[{"name":[{}],"retryPolicy":{
                    "maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
                    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
                )
                .expect("upload policy");
            // Give both calls together room for just one empty message.
            let storage = ByteBudgetTracker::with_limit(size_of::<Stored>() + HEADER_LEN);
            assert!(channel.inner.upload_replay.set(storage.clone()).is_ok());
            let mut begin = async |channel: Channel| {
                let (sender, call) = channel
                    .client_streaming::<HelloRequest, HelloReply>("/test/Upload", Request::new(()));
                let pending = tokio::spawn(call);
                let (request, respond) = requests.recv().await.expect("open upload");
                sender.send(HelloRequest::new()).await.expect("first send");
                sender.close();
                let mut body = request.into_body();
                let mut len = 0;
                while let Some(chunk) = body.data().await {
                    len += chunk.expect("request DATA").len();
                }
                assert_eq!(len, HEADER_LEN);
                (pending, respond)
            };
            let (first, mut first_peer) = begin(channel.clone()).await;
            assert_eq!(storage.available(), Some(0));
            let (second, mut second_peer) = begin(channel.clone()).await;
            let head = || http::Response::builder().header("content-type", "application/grpc");
            second_peer
                .send_response(
                    head()
                        .header("grpc-status", "14")
                        .body(())
                        .expect("headers"),
                    true,
                )
                .expect("reject second");
            assert_eq!(
                second
                    .await
                    .expect("second task")
                    .expect_err("no room for replay")
                    .code(),
                Code::Unavailable
            );
            assert_eq!(storage.available(), Some(0));
            let mut reply = first_peer
                .send_response(head().body(()).expect("headers"), false)
                .expect("commit");
            while !storage.is_quiescent() {
                tokio::task::yield_now().await;
            }
            assert!(
                !first.is_finished(),
                "replay storage must release before trailers"
            );
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", HeaderValue::from_static("14"));
            reply.send_trailers(trailers).expect("reject first");
            assert_eq!(
                first
                    .await
                    .expect("first task")
                    .expect_err("ordinary headers commit")
                    .code(),
                Code::Unavailable
            );
            // Bidi publishes headers before the sender closes. Release
            // storage then and keep sending without retaining a new prefix.
            let (sender, call) =
                channel.bidi::<HelloRequest, HelloReply>("/test/Bidi", Request::new(()));
            let pending = tokio::spawn(call);
            let (request, mut peer) = requests.recv().await.expect("open bidi");
            let mut body = request.into_body();
            sender
                .send(HelloRequest::new())
                .await
                .expect("before headers");
            assert_eq!(
                body.data().await.expect("first").expect("DATA").len(),
                HEADER_LEN
            );
            assert_eq!(storage.available(), Some(0));
            let mut reply = peer
                .send_response(head().body(()).expect("headers"), false)
                .expect("commit bidi");
            let mut stream = pending
                .await
                .expect("bidi task")
                .expect("response")
                .into_inner();
            assert!(storage.is_quiescent());
            sender
                .send(HelloRequest::new())
                .await
                .expect("after headers");
            sender.close();
            let mut remaining = 0;
            while let Some(chunk) = body.data().await {
                remaining += chunk.expect("remaining DATA").len();
            }
            assert_eq!(remaining, HEADER_LEN);
            assert!(storage.is_quiescent());
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", HeaderValue::from_static("0"));
            reply.send_trailers(trailers).expect("finish bidi");
            assert!(stream.message().await.expect("clean end").is_none());
            assert_eq!(channel.retry_stats().policy_retries, 0);
            assert!(channel.is_byte_budget_quiescent());
            server.abort();
        })
        .await
        .expect("blocked on storage, stalled commit or unexpected retry");
    }

    #[test]
    fn live_replay_charges_spare_slots_and_releases_them_on_overflow() {
        let slot = size_of::<Stored>();
        let budget = ByteBudgetTracker::with_limit(4 * slot + 3 * HEADER_LEN);
        let empty = SegFrame::single(Bytes::from_static(&[0; HEADER_LEN]));
        let mut live = Replay::new(None, Some(0), &budget);
        for _ in 0..3 {
            assert!(
                live.as_mut()
                    .and_then(|r| r.retain(&empty, HEADER_LEN, &budget))
                    .is_some()
            );
        }
        // Three frames have paid for the fourth slot, but its prefix
        // would exceed the channel limit even though the payload is empty.
        assert_eq!(budget.available(), Some(0));
        assert!(
            live.as_mut()
                .and_then(|r| r.retain(&empty, HEADER_LEN, &budget))
                .is_none()
        );
        drop(live);
        assert!(budget.is_quiescent());
    }

    #[test]
    fn concurrent_replays_charge_slots_and_empty_envelopes_until_release() {
        let one = size_of::<Stored>() + HEADER_LEN;
        let shared = ByteBudgetTracker::with_limit(2 * one);
        let empty = SegFrame::single(Bytes::from_static(&[0; HEADER_LEN]));
        let reserve = || {
            let mut replay = Replay::new(Some(1), Some(0), &shared)?;
            replay.retain(&empty, HEADER_LEN, &shared)?;
            Some(replay)
        };
        let first = reserve();
        let second = reserve();
        assert!(first.is_some() && second.is_some());
        assert_eq!(shared.allocated(), 2 * one);
        assert!(reserve().is_none());
        drop(first);
        let replacement = reserve();
        assert!(replacement.is_some());
        drop((second, replacement));
        assert!(shared.is_quiescent());

        // A slot can fit even if its envelope exceeds the remaining space.
        let mut too_large = Replay::new(Some(1), None, &shared);
        let frame = SegFrame::single(Bytes::from(vec![0; one + HEADER_LEN + 1]));
        assert!(too_large.is_some());
        assert!(
            too_large
                .as_mut()
                .and_then(|r| r.retain(&frame, frame.total_len(), &shared))
                .is_none()
        );
        drop(too_large);
        assert!(shared.is_quiescent());
    }
}
