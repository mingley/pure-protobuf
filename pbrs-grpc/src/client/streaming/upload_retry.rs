//! Sequential A6 retries for native client uploads. The first attempt
//! consumes the producer once. Replacements only see complete envelopes.

use super::{
    AttemptGuard, AttemptLabels, ByteBudgetTracker, BytePermit, Bytes, CallGuard, CallLogger,
    CancellationReason, Code, CodecMessage, HeaderValue, OutBatch, PolicyDecision,
    PolicyRetryDispatch, RejectionReason, ResetSend, Response, SegFrame, Status, Wire, backend,
    cancel_attempt, charge_attempt_failure, checked_budget_frame_len, finish_attempt, finish_unary,
    first_of, note_client_stream_end, policy_retry_delay, prefer_deadline, reject_attempt,
    remaining_timeout, response_commits, retry_exhausted, upload_failure_status,
};
use crate::client::{Channel, call::Opened, retry::POLICY_REPLAY_BYTES};
use crate::codec::HEADER_LEN;
use crate::rpc_cancel::RpcCancel;
use crate::service_config::{CallRetryThrottle, RetryPolicy, RetryThrottler};
use crate::stream::{Item, Streaming};
use crate::telemetry::OwnedCallLabels;
use crate::transport::SendStream;
use std::sync::Arc;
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
    // Preclosed inputs have a known size. Live inputs require an observed
    // end of stream, even if the currently retained prefix fits.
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

// The two futures are polled by the same task. The response can commit
// while a write waits for HTTP/2 window credit. No guard spans an await.
type Buffer = tokio::sync::Mutex<Option<Arc<Replay>>>;

enum Input<Req> {
    Original(Vec<Item<Req>>),
    Live(Streaming<Req>),
    Retry(Arc<Replay>),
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
    socket: Option<crate::channelz::SocketId>,
}

impl Attempt<'_> {
    async fn send_live<Req: CodecMessage>(
        &self,
        send: &mut backend::SendStream,
        rx: Streaming<Req>,
        replay: &Buffer,
    ) -> Result<UploadEnd, Status> {
        let mut recording = true;
        let end = super::pump_outbound_budget(
            send,
            rx,
            self.cancel.clone(),
            self.wire,
            self.send_budget,
            self.tap,
            self.socket,
            |batch, item, len, ready| {
                if !recording {
                    return batch.encode_ready_with_len(item, len, ready);
                }
                batch.encode_observed(item, len, ready, |wire_len, segments| {
                    // The pump already checked the uncompressed send charge.
                    // Never stall a first send for optional retry storage.
                    recording = replay.try_lock().ok().is_some_and(|mut guard| {
                        let Some(r) = guard.as_mut().and_then(Arc::get_mut) else {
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
        let (original, saved) = match input {
            Input::Live(rx) => return self.send_live(send, rx, replay).await,
            Input::Original(items) => (items, None),
            Input::Retry(saved) => (Vec::new(), Some(saved)),
        };
        let entry = self.socket.and_then(crate::channelz::socket_entry);
        let mut batch = OutBatch::new_closed_upload(self.wire);
        // A live input may be much larger than its send budget. Release
        // each replayed message's send permit once HTTP/2 accepts it.
        let live_retry = saved.as_ref().is_some_and(|r| r.count.is_none());
        let mut saved = saved.as_ref().map(|r| r.frames.iter());
        let mut original = original.into_iter();
        let mut permit = BytePermit::empty();
        let mut queued = Vec::new();
        let mut queued_bytes = 0usize;
        loop {
            let (frame, last) = if let Some(sending) = saved.as_mut() {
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
                let charge = checked_budget_frame_len(len, self.wire.limits)?;
                self.send_budget.acquire_into(&mut permit, charge)?;
                batch
                    .encode_ready_with_len(item, len, 1)
                    .map_err(Status::into_application_error)?;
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
            if let Some(tap) = self.tap {
                tap.log_written_frame(&frame);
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
        if let Err(error) = send.send_data(Bytes::new(), true) {
            return Ok(UploadEnd::WriteFailed(Status::from_h2_send(error)));
        }
        if let Some(tap) = self.tap {
            tap.log_half_close();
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
        let live = matches!(input, Input::Live(_));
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
                finish_unary::<Resp>(head, self.wire.limits, self.wire.accept_gzip, self.tap).await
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
        let result = first_of(exchange, self.cancel.clone(), self.deadline).await;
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
        (result, eligible && (!live || sent))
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
    pub throttle: Option<&'a CallRetryThrottle>,
}

pub(super) async fn execute<Req: CodecMessage + Send, Resp: CodecMessage + Send>(
    prepared: Prepared<'_>,
    labels: Option<Box<OwnedCallLabels>>,
    call: &mut CallGuard,
    mut rx: Streaming<Req>,
) -> Result<Response<Resp>, Status> {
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
    let _cancel_log = tap
        .as_ref()
        .map(|logger| cancel.observe_unary_cancel(logger));
    let shared = channel
        .inner
        .upload_replay
        .get_or_init(|| ByteBudgetTracker::with_limit(SHARED_REPLAY_BYTES));
    let (mut input, count) = match rx.drain_closed_channel() {
        Some(items) => {
            let count = items.len();
            (Input::Original(items), Some(count))
        }
        None => (Input::Live(rx), None),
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
        let Opened {
            load,
            lease,
            driver,
            resp_fut,
            send,
            channelz_socket,
        } = opened;
        let attempt = Attempt {
            wire,
            deadline,
            cancel,
            tap: tap.as_ref(),
            send_budget: &channel.local.byte_budget,
            shared,
            socket: channelz_socket,
        };
        let (response, trailers_only) = attempt.run(send, resp_fut, input, &replay).await;
        drop((load, lease, driver));
        let status = match response {
            Ok(response) => {
                let result = channel.apply_response_hooks(path, response);
                if result.is_ok() {
                    if let Some(bucket) = throttle {
                        bucket.success();
                    }
                    if let (Some(obs), Some(labels)) = (observer, labels.as_deref()) {
                        obs.on_bytes_received(&labels.as_borrowed(), 0);
                    }
                }
                finish_attempt(&mut guard, result.as_ref().err().unwrap_or(&Status::ok()));
                break result;
            }
            Err(status) => status,
        };
        let cancelled = cancel.is_cancelled() || remaining_timeout(deadline).is_err();
        if cancel.is_cancelled() {
            cancel_attempt(&mut guard, CancellationReason::CallerCancelled);
        } else if remaining_timeout(deadline).is_err() {
            cancel_attempt(&mut guard, CancellationReason::DeadlineExceeded);
        }
        finish_attempt(&mut guard, &status);
        // A trailers-only rejection may arrive before request credit. The
        // entire input must be encoded. Never replay a partial prefix.
        let Some(complete) = replay.get_mut().as_ref().filter(|r| {
            trailers_only
                && status.is_peer_or_transport_error()
                && r.count.is_none_or(|n| r.frames.len() == n)
        }) else {
            charge_attempt_failure(throttle, &status, cancel, deadline);
            break Err(status);
        };
        // policy_retry_delay already accounts for qualifying failures, even
        // on the last attempt. Do not also charge the single-send path.
        match policy_retry_delay(
            throttler,
            Some(policy),
            &status,
            attempts,
            &mut backoff,
            false,
            cancelled,
        )
        .await
        {
            PolicyDecision::Proceed {
                delay,
                via_pushback,
            } => {
                let sleep = async {
                    tokio::time::sleep(delay).await;
                    Ok(())
                };
                if let Err(status) = first_of(sleep, cancel.clone(), deadline).await {
                    break Err(status);
                }
                // Take the writer's reference before racing with headers.
                // Even an immediate commitment cannot truncate this send.
                input = Input::Retry(Arc::clone(complete));
                dispatch.arm(via_pushback, false);
                attempts += 1;
                continue;
            }
            PolicyDecision::Throttled => stats.record_throttled(),
            PolicyDecision::PushbackRefused => stats.record_pushback_refusal(),
            PolicyDecision::Declined => {
                if retry_exhausted(Some(policy), &status, attempts, false, cancelled) {
                    stats.record_exhausted();
                }
            }
        }
        break Err(status);
    };
    if cancel.is_cancelled() {
        call.cancel(CancellationReason::CallerCancelled);
    } else if result.is_err() && remaining_timeout(deadline).is_err() {
        call.cancel(CancellationReason::DeadlineExceeded);
    }
    stats.record_committed(result.is_ok());
    call.finish(result.as_ref().err().unwrap_or(&Status::ok()));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[allow(
        clippy::expect_used,
        reason = "in-memory HTTP/2 peer and test assertions"
    )]
    async fn live_replays_share_storage_until_ordinary_headers() {
        use crate::{HelloReply, HelloRequest, Request};
        tokio::time::timeout(Duration::from_secs(15), async {
            let (client, peer) = tokio::io::duplex(64 * 1024);
            let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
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
                .expect("channel")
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
