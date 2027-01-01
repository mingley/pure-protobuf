//! Streaming call shapes.

mod upload_retry;

use super::call::{
    AttemptCommitment, CallSignals, UploadHead, attempt_metadata, cancel_attempt, finish_attempt,
    first_of, is_direct_cancellation, meter_attempt, open, peer_rejection_with_metadata_from_head,
    place_attempt, poll_now, prefer_deadline, prefer_peer_rejection_with_trailer, reject_attempt,
    reset_send_on_cancel, response_commits, send_request_frame,
};
use super::pool;
use super::retry::{
    PolicyDecision, PolicyRetryDispatch, RequestReplay, RetryWindow, attempt_timed_out,
    charge_upload_failure, local_deadline_exceeded, policy_retry_delay, retry_exhausted,
};
use crate::binlog::CallLogger;
use crate::codec::CodecMessage;
use crate::config::Wire;
use crate::interceptor::AttemptStart;
use crate::limits::{ByteBudgetTracker, BytePermit};
use crate::request::{Call, Request, Response};
use crate::status::{Code, Status};
use crate::stream::{StreamSender, Streaming};
use crate::telemetry::{
    AttemptGuard, CallGuard, CallLabels, CallRole, CancellationReason, LifecycleObserver,
    ObservedCall, RejectionReason,
};
use crate::timeout::{deadline_from, remaining_timeout};
use crate::transport::{Error as TransportError, Reason, SendStream, h2 as backend};
use crate::wire::encode::{FrameBatchHint, checked_budget_frame_len};
use crate::wire::{OutBatch, SegFrame, finish_stream, finish_unary, reset_on_cancel};
use bytes::Bytes;
use http::HeaderValue;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

#[allow(
    clippy::too_many_arguments,
    reason = "single attempt for health and ORCA watches"
)]
pub(crate) async fn run_server_stream<Resp>(
    send_req: backend::SendRequest,
    routing: &impl super::channel::RequestRouting,
    path: &'static str,
    md: &crate::metadata::Metadata,
    timeout: Option<Duration>,
    deadline: Option<tokio::time::Instant>,
    compress: bool,
    frame: SegFrame,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    user_agent: HeaderValue,
    permit: BytePermit,
    tap: Option<&CallLogger>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Streaming<Resp>>, Status>
where
    Resp: CodecMessage + Send + 'static,
{
    run_server_stream_frame(
        send_req, routing, path, md, timeout, deadline, compress, frame, cancel_rx, wire,
        user_agent, permit, tap, socket, 0, None, &mut false,
    )
    .await
}

/// Run one server-streaming attempt. The call's cancellation observer logs
/// local cancellation once across attempts. A peer can also send CANCELLED.
#[allow(
    clippy::too_many_arguments,
    reason = "one transport handle plus request, cancel, limits, buffer, and tap"
)]
async fn run_server_stream_frame<Resp>(
    send_req: backend::SendRequest,
    routing: &impl super::channel::RequestRouting,
    path: &'static str,
    md: &crate::metadata::Metadata,
    timeout: Option<Duration>,
    deadline: Option<tokio::time::Instant>,
    compress: bool,
    frame: SegFrame,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    user_agent: HeaderValue,
    permit: BytePermit,
    tap: Option<&CallLogger>,
    socket: Option<crate::channelz::SocketId>,
    previous_attempts: u32,
    policy_dispatch: Option<&mut PolicyRetryDispatch<'_>>,
    response_committed: &mut bool,
) -> Result<Response<Streaming<Resp>>, Status>
where
    Resp: CodecMessage + Send + 'static,
{
    let mut commitment = AttemptCommitment::Uncommitted;
    if let Some(tap) = tap {
        if let Some(_header) = cancel_rx.begin_unary_header() {
            tap.log_sequential_header(md, path, routing.authority().as_str(), timeout);
        }
    }
    let (mut resp_fut, mut send_stream) = match open(
        send_req,
        routing,
        path,
        md,
        timeout,
        deadline,
        &cancel_rx,
        compress.then_some(wire.send_codec),
        wire.accept_gzip,
        &user_agent,
        previous_attempts,
    )
    .await
    {
        Ok(opened) => opened,
        // HEADERS never went out; the caller retains the encoded frame.
        Err(status) => return Err(commitment.classify(status)),
    };
    if let Some(dispatch) = policy_dispatch {
        dispatch.on_headers_opened();
    }
    commitment = AttemptCommitment::BodyStarted;
    let log_frame = tap
        .is_some_and(|tap| !tap.request_half_closed())
        .then(|| frame.clone());
    let mut received = UploadHead::default();
    let sent = send_request_frame(
        &mut send_stream,
        frame,
        wire.send_buffer,
        &cancel_rx,
        deadline,
        &mut resp_fut,
        &mut received,
    )
    .await;
    drop(permit);
    if sent.is_ok() {
        if let (Some(tap), Some(log_frame)) = (tap, &log_frame) {
            // Server-streaming sends one request with end-of-stream set.
            tap.log_written_frame(log_frame);
            tap.log_sequential_half_close();
        }
    }
    drop(log_frame);
    if let Err(status) = sent {
        // Use the classification saved before reset for a queued head.
        let mut response = std::pin::pin!(resp_fut);
        let mut ready = received.head.or_else(|| poll_now(response.as_mut()));
        let mut response_observed = ready.is_some();
        let mut cached_commitment = received.committed;
        if let Some(Ok(head)) = &ready {
            let committed =
                cached_commitment.unwrap_or_else(|| received.reset || response_commits(head));
            cached_commitment = Some(committed);
            *response_committed = committed;
        }
        if is_direct_cancellation(&status) {
            return Err(status);
        }
        let may_prefer_refusal = status.is_transport()
            || std::error::Error::source(&status).is_some_and(|cause| cause.is::<TransportError>());
        let mut rejection_trailer = None;
        let result = first_of(
            prefer_peer_rejection_with_trailer(
                async {
                    match ready.take() {
                        Some(head) => head,
                        None => {
                            let head = response.as_mut().await;
                            response_observed = true;
                            head
                        }
                    }
                },
                commitment.classify(status),
                response_committed,
                cached_commitment.or(received.reset.then_some(true)),
                &mut rejection_trailer,
            ),
            &cancel_rx,
            deadline,
        )
        .await;
        let mut peer_status = None;
        if !response_observed {
            if let Some(head) = poll_now(response.as_mut()) {
                response_observed = true;
                match head {
                    Ok(head) => {
                        let committed = received.reset || response_commits(&head);
                        *response_committed = committed;
                        if may_prefer_refusal
                            && (!received.reset || head.status() != http::StatusCode::OK)
                        {
                            peer_status =
                                peer_rejection_with_metadata_from_head(&head, Some(committed));
                        }
                    }
                    Err(error)
                        if may_prefer_refusal && error.reason() == Some(Reason::REFUSED_STREAM) =>
                    {
                        peer_status = Some((
                            Status::from_h2_post_dispatch(error),
                            crate::metadata::Metadata::new(),
                        ));
                    }
                    Err(_) => {}
                }
            }
        }
        // A deadline may fire while the queued head is being examined.
        let mut result = prefer_deadline(result, deadline);
        if matches!(&result, Err(status) if !is_direct_cancellation(status)) {
            if let Some((status, trailers)) = peer_status {
                rejection_trailer = (!status.is_transport()).then(|| (trailers, status.clone()));
                result = Err(status);
            }
        }
        let reset = if matches!(
            &result,
            Err(status) if matches!(status.code(), Code::Cancelled | Code::DeadlineExceeded)
        ) || (result.is_err() && !response_observed)
        {
            send_stream.send_reset(Reason::CANCEL);
            let mut post_reset_status = None;
            if !response_observed {
                if let Some(head) = poll_now(response.as_mut()) {
                    match head {
                        // Reset can erase END_STREAM, so do not replay a
                        // response first observed after the reset lock.
                        Ok(head) => {
                            *response_committed = true;
                            if may_prefer_refusal && head.status() != http::StatusCode::OK {
                                post_reset_status =
                                    peer_rejection_with_metadata_from_head(&head, Some(true));
                            }
                        }
                        Err(error)
                            if may_prefer_refusal
                                && error.reason() == Some(Reason::REFUSED_STREAM) =>
                        {
                            post_reset_status = Some((
                                Status::from_h2_post_dispatch(error),
                                crate::metadata::Metadata::new(),
                            ));
                        }
                        Err(_) => {}
                    }
                }
            }
            // Keep deadline precedence if it fired while resetting.
            result = prefer_deadline(result, deadline);
            if matches!(&result, Err(status) if !is_direct_cancellation(status)) {
                if let Some((status, trailers)) = post_reset_status {
                    rejection_trailer =
                        (!status.is_transport()).then(|| (trailers, status.clone()));
                    result = Err(status);
                }
            }
            true
        } else {
            false
        };
        result = prefer_deadline(result, deadline);
        if !reset {
            reset_send_on_cancel(Some(&mut send_stream), &result);
        }
        if matches!(&result, Err(status) if !is_direct_cancellation(status)) {
            if let (Some(tap), Some((trailers, trailer_status))) = (tap, &rejection_trailer) {
                tap.log_trailer_from(trailers, trailer_status, || send_stream.tcp_peer());
            }
        }
        return result;
    }
    // Channelz: the single request message went out (failed sends claim
    // none, like unary).
    if let Some(sock) = socket {
        crate::channelz::Registry::global().note_messages(sock, true, 1);
    }
    // Retain the response future across a timeout or cancellation so queued
    // headers can commit the attempt before the send half is reset.
    let mut response_future = std::pin::pin!(resp_fut);
    let mut ready = received.head;
    let mut response_observed = ready.is_some();
    let cached_commitment = received.committed;
    if let Some(Ok(head)) = &ready {
        *response_committed =
            cached_commitment.unwrap_or_else(|| received.reset || response_commits(head));
    }
    let response = first_of(
        async {
            let response = match ready.take() {
                Some(head) => head,
                None => {
                    let head = response_future.as_mut().await;
                    response_observed = true;
                    head
                }
            }
            .map_err(|e| commitment.classify_h2(e))?;
            *response_committed =
                cached_commitment.unwrap_or_else(|| received.reset || response_commits(&response));
            commitment = AttemptCommitment::ResponseCommitted;
            finish_stream::<Resp>(
                response,
                wire.limits,
                deadline,
                wire.accept_gzip,
                tap.cloned(),
            )
            .map_err(|e| commitment.classify(e))
        },
        &cancel_rx,
        deadline,
    )
    .await;
    if !response_observed {
        if let Some(head) = poll_now(response_future.as_mut()) {
            response_observed = true;
            if let Ok(head) = head {
                *response_committed = received.reset || response_commits(&head);
            }
        }
    }
    let response = prefer_deadline(response, deadline);
    let reset = if !response_observed && response.is_err() {
        send_stream.send_reset(Reason::CANCEL);
        if let Some(Ok(_)) = poll_now(response_future.as_mut()) {
            // A head first observed after reset may have lost END_STREAM.
            *response_committed = true;
        }
        true
    } else if matches!(
        &response,
        Err(status) if matches!(status.code(), Code::Cancelled | Code::DeadlineExceeded)
    ) {
        reset_send_on_cancel(Some(&mut send_stream), &response);
        true
    } else {
        false
    };
    let response = prefer_deadline(response, deadline);
    if !reset {
        reset_send_on_cancel(Some(&mut send_stream), &response);
    }
    // Channelz: count the attempt's stream like unary (started on every
    // post-setup attempt, end on failure now and on success via the bound
    // Streaming's polls/drop). Early `?` exits above never started.
    match response {
        Ok(response) => {
            if let Some(sock) = socket {
                crate::channelz::Registry::global().note_stream_started(sock, true);
            }
            // Half-closed send would otherwise drop here, so
            // RecvStream-last-ref was the only RST after headers and
            // CallHandle was a no-op.
            reset_on_cancel(send_stream, cancel_rx, deadline);
            Ok(response.map(|stream| stream.bind_channelz_socket(socket)))
        }
        Err(status) => {
            if let Some(sock) = socket {
                let global = crate::channelz::Registry::global();
                global.note_stream_started(sock, true);
                global.note_stream_end(sock, false);
            }
            Err(status)
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "response and send halves plus cancel, limits, deadline, and tap"
)]
async fn run_client_stream<Req, Resp>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    rx: Streaming<Req>,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    deadline: Option<tokio::time::Instant>,
    budget: ByteBudgetTracker,
    tap: Option<&CallLogger>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Resp>, Status>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage,
{
    // Keep the send half on this stack and RST it if the Call is dropped
    // mid-wait. Harvesting it from a spawned pump lost the RST: cancel can
    // win the same `select!` as JoinHandle Ready, and RecvStream drop is
    // not a last-ref reset while that task holds SendStream.
    let mut send = ResetSend::new(send_stream);
    let result = {
        let mut failed = false;
        let result = {
            let pump = pump_outbound_budget(
                send.stream_mut(),
                rx,
                None,
                CallSignals {
                    cancel: &cancel_rx,
                    deadline,
                },
                wire,
                &budget,
                tap,
                socket,
                None,
                OutBatch::encode_measured,
            );
            tokio::pin!(pump);
            let fut = async {
                let response = resp_fut.await.map_err(Status::from_h2_post_dispatch)?;
                finish_unary::<Resp>(response, &wire, tap, &cancel_rx).await
            };
            tokio::pin!(fut);
            let until_deadline = async {
                match deadline {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(until_deadline);

            let mut half_closed = false;
            loop {
                tokio::select! {
                    biased;
                    () = &mut until_deadline => break Err(Status::deadline_exceeded()),
                    _ = cancel_rx.wait() => break Err(Status::cancelled()),
                    end = &mut pump, if !half_closed => {
                        match end {
                            PumpEnd::Failed(status) => {
                                failed = true;
                                break Err(status);
                            }
                            PumpEnd::HalfClosed | PumpEnd::Reset => half_closed = true,
                        }
                    }
                    result = &mut fut => break result,
                }
            }
        };
        if failed
            || matches!(
                &result,
                Err(s) if s.code() == Code::Cancelled || s.code() == Code::DeadlineExceeded
            )
        {
            send.stream_mut().send_reset(Reason::CANCEL);
        }
        result
    };
    send.live = false;
    let result = prefer_deadline(result, deadline);
    if let (Some(tap), Err(_)) = (tap, &result) {
        tap.log_pending_streaming_sender_failure();
    }
    // Channelz: the attempt's stream ends here, like unary. Sent messages
    // were claimed by the pump as written; the single response claims one
    // received message on success.
    note_client_stream_end(socket, &result);
    result
}

// Record only a reached native sender failure. The live pump defers the
// callback until its outcome is selected; a closed upload has no competing
// status selection after this synchronous function returns.
#[cold]
fn upload_failure_status(
    error: crate::stream::ItemError,
    tap: Option<&CallLogger>,
    defer: bool,
) -> Status {
    match error {
        crate::stream::ItemError::SenderFailure(status) => {
            if let Some(tap) = tap {
                tap.note_streaming_sender_failure();
                if !defer {
                    tap.log_pending_streaming_sender_failure();
                }
            }
            status
        }
        crate::stream::ItemError::Other(status) => status,
    }
    .into_application_error()
}

fn half_close_upload(
    send: &mut backend::SendStream,
    tap: Option<&CallLogger>,
    closing: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(), Status> {
    // Publish producer EOF before handing END_STREAM to another thread.
    // Eligibility also requires the writer to report a successful send.
    if let Some(closing) = closing {
        closing.store(true, std::sync::atomic::Ordering::Release);
    }
    send.send_data(Bytes::new(), true)
        .map_err(Status::from_h2_send)?;
    if let Some(tap) = tap {
        tap.log_sequential_half_close();
    }
    Ok(())
}

// A live upload retry can interrupt this pump in the middle of a burst.
// The encoded prefix already belongs to replay storage. Return only the
// still-unencoded tail to the same producer, ahead of its channel queue.
struct ReadyBatch<'a, T> {
    items: std::vec::Drain<'a, crate::stream::Item<T>>,
    pending: Option<&'a mut Vec<crate::stream::Item<T>>>,
}

impl<T> Drop for ReadyBatch<'_, T> {
    fn drop(&mut self) {
        if let Some(pending) = &mut self.pending {
            pending.extend(self.items.by_ref());
        }
    }
}

fn upload_batch<T>(
    rx: &Streaming<T>,
    pending: Option<&mut Vec<crate::stream::Item<T>>>,
) -> Vec<crate::stream::Item<T>> {
    // Size fresh scratch to the queue. Keep the full receive limit so a
    // producer refilling the queue can still contribute to this burst.
    pending.filter(|rest| !rest.is_empty()).map_or_else(
        || Vec::with_capacity(rx.initial_batch_capacity(OutBatch::BURST)),
        std::mem::take,
    )
}

/// What the caller still needs to do with the request stream.
enum PumpEnd {
    /// Keep the half-closed send handle available for cancellation.
    HalfClosed,
    /// Cancellation or a write failure already reset the stream.
    Reset,
    /// Deliver the upload error before resetting. Otherwise a transport
    /// error can hide the status supplied by [`crate::StreamSender::fail`].
    Failed(Status),
}

impl PumpEnd {
    fn cancel(send: &mut backend::SendStream) -> Self {
        send.send_reset(Reason::CANCEL);
        Self::Reset
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "share the upload pump and its admission state across encoding strategies"
)]
async fn pump_outbound_budget<T: CodecMessage>(
    send: &mut backend::SendStream,
    mut source: impl std::borrow::BorrowMut<Streaming<T>>,
    mut pending: Option<&mut Vec<crate::stream::Item<T>>>,
    signals: CallSignals<'_>,
    wire: Wire,
    budget: &ByteBudgetTracker,
    tap: Option<&CallLogger>,
    channelz_socket: Option<crate::channelz::SocketId>,
    closing: Option<&std::sync::atomic::AtomicBool>,
    mut encode: impl FnMut(
        &mut OutBatch,
        crate::stream::Framed<T>,
        FrameBatchHint,
    ) -> Result<(), Status>,
) -> PumpEnd {
    let mut batch = OutBatch::new(wire);
    if let Some(tap) = tap {
        batch.set_tap(tap.clone());
    }
    // One map lookup for the whole upload. Each encoded message then
    // touches the entry's atomics.
    let channelz_entry = channelz_socket.and_then(crate::channelz::socket_entry);
    let rx = source.borrow_mut();
    let mut items = upload_batch(rx, pending.as_deref_mut());
    // A channel may refill during encoding and an application stream can
    // stay ready indefinitely. Bound total work across refills and flushes.
    let mut remaining = OutBatch::BURST;
    loop {
        if remaining == 0 {
            tokio::task::yield_now().await;
            remaining = OutBatch::BURST;
        }
        if signals.check().is_err() {
            return PumpEnd::cancel(send);
        }
        // A retry can leave a partial burst in the handoff. Finish it first.
        if items.is_empty() && rx.try_recv_many(&mut items, remaining) == 0 {
            // Each caller watches cancellation around the entire upload,
            // including sends blocked on HTTP/2 flow control.
            let taken = rx.recv_many(&mut items, remaining).await;
            if taken == 0 {
                if signals.check().is_err() {
                    return PumpEnd::cancel(send);
                }
                return match half_close_upload(send, tap, closing) {
                    Ok(()) => PumpEnd::HalfClosed,
                    Err(_) => PumpEnd::Reset,
                };
            }
        }
        let mut batch_permit = crate::limits::BytePermit::empty();
        // A lone message may be waiting for a response before the caller
        // can send again. Only give bulk producers a turn to refill.
        let mut bulk = items.len() > 1;
        let mut yielded = false;
        loop {
            remaining = remaining.saturating_sub(items.len());
            let mut ready = ReadyBatch {
                items: items.drain(..),
                pending: pending.as_deref_mut(),
            };
            // Validate before waiting on the last compressed frame. A sender
            // failure must not wait for the peer to grant more credit.
            while let Some(Ok(item)) = ready.items.as_slice().first() {
                // Length and payload callbacks can cancel the call or consume
                // its remaining time without yielding to the outer select.
                if signals.check().is_err() {
                    return PumpEnd::cancel(send);
                }
                let encoded_len = item.message.encoded_len();
                if signals.check().is_err() {
                    return PumpEnd::cancel(send);
                }
                let frame_len = match checked_budget_frame_len(encoded_len, wire.limits) {
                    Ok(len) => len,
                    Err(status) => return PumpEnd::Failed(status),
                };
                if batch.needs_reclaim_flush()
                    && std::future::poll_fn(|cx| send.poll_send_drained(cx))
                        .await
                        .is_err()
                {
                    return PumpEnd::Reset;
                }
                // The front stays in the drain while waiting. From next()
                // through recording the envelope there is no await.
                let ready_messages = ready.items.len();
                let Some(Ok(item)) = ready.items.next() else {
                    break;
                };
                if let Err(status) = budget.acquire_into(&mut batch_permit, frame_len) {
                    return PumpEnd::Failed(status);
                }
                let Ok(hint) = signals.measure(&item, encoded_len, ready_messages) else {
                    return PumpEnd::cancel(send);
                };
                batch.prepare(encoded_len, send);
                if let Err(status) = encode(&mut batch, item, hint) {
                    return PumpEnd::Failed(status.into_application_error());
                }
                // Channelz: each encoded message counts as sent (a later
                // flush failure can only overcount a doomed stream).
                if let Some(entry) = &channelz_entry {
                    entry.add_messages(true, 1);
                }
                // Flush between queued messages. If the last one fills the
                // batch, the final flush below can also send END_STREAM.
                if ready_messages > 1 && batch.is_full() {
                    if signals.check().is_err() {
                        return PumpEnd::cancel(send);
                    }
                    if batch.flush(send, false).await.is_err() {
                        send.send_reset(Reason::INTERNAL_ERROR);
                        return PumpEnd::Reset;
                    }
                    batch_permit = crate::limits::BytePermit::empty();
                }
            }
            // A queued failure belongs to the next item. Check the
            // preceding successful encode before selecting that failure.
            if signals.check().is_err() {
                return PumpEnd::cancel(send);
            }
            if let Some(Err(error)) = ready.items.next() {
                return PumpEnd::Failed(upload_failure_status(*error, tap, true));
            }
            drop(ready);
            if remaining == 0 || batch.is_full() || rx.producer_finished() {
                break;
            }
            if rx.try_recv_many(&mut items, remaining) > 0 {
                bulk = true;
                continue;
            }
            if bulk && !yielded {
                yielded = true;
                crate::wire::let_producer_catch_up().await;
                if rx.try_recv_many(&mut items, remaining) > 0 {
                    continue;
                }
            }
            break;
        }
        // The last channel item can carry END_STREAM. Retry handoffs
        // publish EOF separately, after recording the complete upload.
        let end = pending.is_none() && rx.channel_drained();
        if batch.flush(send, end).await.is_err() {
            send.send_reset(Reason::INTERNAL_ERROR);
            return PumpEnd::Reset;
        }
        if end {
            drop(batch_permit);
            if let Some(tap) = tap {
                tap.log_sequential_half_close();
            }
            return PumpEnd::HalfClosed;
        }
    }
}

/// `RST_STREAM` a client-streaming send half if the Call is dropped while
/// still waiting for the unary response (including after a clean half-close).
struct ResetSend {
    stream: Option<backend::SendStream>,
    live: bool,
}

impl Drop for ResetSend {
    fn drop(&mut self) {
        if self.live {
            if let Some(stream) = self.stream.as_mut() {
                stream.send_reset(Reason::CANCEL);
            }
        }
    }
}

impl ResetSend {
    fn new(stream: backend::SendStream) -> Self {
        Self {
            stream: Some(stream),
            live: true,
        }
    }

    #[expect(
        clippy::expect_used,
        reason = "send access ends before the guard transfers its stream into the completion holder"
    )]
    fn stream_mut(&mut self) -> &mut backend::SendStream {
        self.stream.as_mut().expect("send half is still held")
    }
}

enum ClosedUpload {
    /// Every request byte and the half-close are queued.
    Sent,
    /// The peer completed its response and stopped accepting the upload with
    /// RST_STREAM(NO_ERROR). Read and validate that response before deciding
    /// the RPC result; a local CANCEL here would discard queued trailers.
    PeerFinished,
    /// A transport write failed; a queued response may explain the failure.
    TransportFailed { status: Status, permit: BytePermit },
    /// A prefix may already be queued. `rest` is the unsent payload, in order.
    Rest(EncodedUpload),
}

/// Encoded transport-owned bytes keep their existing budget charge until
/// accepted by the HTTP/2 send queue or dropped with the RPC.
struct EncodedUpload {
    segments: Vec<Bytes>,
    permit: BytePermit,
}

impl CallSignals<'_> {
    fn measure<T: CodecMessage>(
        &self,
        item: &crate::stream::Framed<T>,
        len: usize,
        ready: usize,
    ) -> Result<FrameBatchHint, Status> {
        let hint = FrameBatchHint::measured(item, len, ready);
        self.check()?;
        Ok(hint)
    }
}

/// Encode a closed request stream and queue it without waiting for window.
///
/// `Err` resets `send`. [`ClosedUpload::Rest`] means at least one segment did
/// not fit in the stream buffer; nothing in `rest` has been queued.
fn write_closed_upload<T: CodecMessage>(
    send: &mut backend::SendStream,
    items: Vec<crate::stream::Item<T>>,
    wire: Wire,
    budget: &ByteBudgetTracker,
    tap: &Option<CallLogger>,
    socket: Option<crate::channelz::SocketId>,
    signals: CallSignals<'_>,
) -> Result<ClosedUpload, Status> {
    let channelz_entry = socket.and_then(crate::channelz::socket_entry);
    let mut batch = OutBatch::new_closed_upload(wire);
    if let Some(tap) = tap {
        batch.set_tap(tap.clone());
    }
    let mut permit = BytePermit::empty();
    let mut queued: Vec<Bytes> = Vec::new();
    let fail = |send: &mut backend::SendStream, status: Status| {
        send.send_reset(Reason::CANCEL);
        status
    };
    let check = |send: &mut backend::SendStream| signals.check().map_err(|error| fail(send, error));
    let mut ready = items.into_iter();
    while let Some(item) = ready.next() {
        check(send)?;
        let ready_messages = ready.len() + 1;
        let item = match item {
            Ok(item) => item,
            Err(error) => {
                send.send_reset(Reason::CANCEL);
                return Err(upload_failure_status(*error, tap.as_ref(), false));
            }
        };
        let encoded_len = item.message.encoded_len();
        check(send)?;
        let frame_len = match checked_budget_frame_len(encoded_len, wire.limits) {
            Ok(len) => len,
            Err(status) => return Err(fail(send, status)),
        };
        if let Err(status) = budget.acquire_into(&mut permit, frame_len) {
            return Err(fail(send, status));
        }
        let hint = signals
            .measure(&item, encoded_len, ready_messages)
            .map_err(|s| fail(send, s))?;
        batch.prepare(encoded_len, send);
        if let Err(status) = batch.encode_measured(item, hint) {
            return Err(fail(send, status.into_application_error()));
        }
        if let Some(entry) = &channelz_entry {
            entry.add_messages(true, 1);
        }
        if batch.is_full() && ready.len() != 0 {
            if let Some(frame) = batch.take_frame() {
                queued.extend(frame.into_segments());
            }
        }
    }
    drop(ready);
    // The common single batch can be sent without flattening its segments
    // into another allocation. Preserve the full upload validation above.
    // Send END_STREAM with the last payload. Only an empty upload needs
    // its own empty DATA frame.
    let last = batch
        .take_frame()
        .unwrap_or_else(|| SegFrame::single(Bytes::new()));
    let mut left = queued.len() + last.seg_count();
    drop(batch);
    let mut remaining = queued.into_iter().chain(last.into_segments()).peekable();
    while let Some(seg) = remaining.next() {
        check(send)?;
        left -= 1;
        let payload =
            remaining.next_if(|next| crate::wire::send::is_large_message_pair(&seg, next.len()));
        left -= usize::from(payload.is_some());
        let len = seg.len() + payload.as_ref().map_or(0, Bytes::len);
        // A per-call limit can be smaller than the connection's queue.
        // Leave oversized messages intact for the flow-controlled writer.
        let sent = if len > wire.send_buffer {
            if wire.send_buffer == 0 {
                return Err(fail(send, crate::wire::send::zero_send_buffer()));
            }
            Err((seg, payload))
        } else if let Some(payload) = payload {
            send.try_send_pair(seg, payload, left == 0)
                .map_err(|(seg, payload)| (seg, Some(payload)))
        } else {
            send.try_send_data(seg, left == 0)
                .map_err(|seg| (seg, None))
        };
        match sent {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                if err.is_remote() && err.is_reset() && err.reason() == Some(Reason::NO_ERROR) {
                    return Ok(ClosedUpload::PeerFinished);
                }
                return Ok(ClosedUpload::TransportFailed {
                    status: Status::from_h2_send(err),
                    permit,
                });
            }
            Err((seg, payload)) => {
                // Rebuild the unsent suffix once, only when the send buffer
                // blocks. Consuming the queued prefix never shifts segments.
                let mut rest = Vec::with_capacity(left + 2);
                rest.push(seg);
                rest.extend(payload);
                rest.extend(remaining);
                return Ok(ClosedUpload::Rest(EncodedUpload {
                    segments: rest,
                    permit,
                }));
            }
        }
    }
    if let Some(tap) = tap {
        tap.log_half_close();
    }
    Ok(ClosedUpload::Sent)
}

// Prefer an already-queued peer rejection to a transport write failure.
// Never wait for the peer: local failures return directly from the encoder.
fn closed_upload_transport_failure(
    mut response: backend::ResponseFuture,
    send: &mut backend::SendStream,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    mut status: Status,
    permit: BytePermit,
    tap: Option<&CallLogger>,
) -> Status {
    // Like the biased streaming selects, an already-ready local signal wins
    // before a queued response. Do not reselect cancellation after a peer
    // result has won this synchronous poll.
    let signals = CallSignals {
        cancel: cancel_rx,
        deadline,
    };
    if let Err(direct) = signals.check() {
        send.send_reset(Reason::CANCEL);
        drop(permit);
        return prefer_closed_deadline(direct, deadline);
    }

    let mut rejection_trailer = None;
    let ready = poll_now(Pin::new(&mut response));
    let observed = ready.is_some();
    if let Some(head) = ready {
        prefer_closed_upload_head(&mut status, head, false, &mut rejection_trailer);
    }
    // Linearize the failed upload before releasing its budget charge.
    send.send_reset(Reason::CANCEL);
    drop(permit);
    if !observed {
        if let Some(head) = poll_now(Pin::new(&mut response)) {
            prefer_closed_upload_head(&mut status, head, true, &mut rejection_trailer);
        }
    }
    let final_status = prefer_closed_deadline(status, deadline);
    if let (Some(tap), Some((trailers, peer_code))) = (tap, rejection_trailer) {
        // The peer can itself return CANCELLED or DEADLINE_EXCEEDED. Only
        // suppress its trailer if a local deadline replaced the rejection.
        if final_status.code() == peer_code {
            tap.log_trailer_from(&trailers, &final_status, || send.tcp_peer());
        }
    }
    final_status
}

fn prefer_closed_deadline(status: Status, deadline: Option<tokio::time::Instant>) -> Status {
    match prefer_deadline::<std::convert::Infallible>(Err(status), deadline) {
        Err(status) => status,
        Ok(never) => match never {},
    }
}

fn prefer_closed_upload_head(
    status: &mut Status,
    head: Result<http::Response<backend::RecvStream>, TransportError>,
    reset: bool,
    rejection_trailer: &mut Option<(crate::metadata::Metadata, Code)>,
) {
    match head {
        // Reset can erase EOS: after it, only HTTP status and headers are
        // reliable enough to interpret.
        Ok(head) if !reset || head.status() != http::StatusCode::OK => {
            if let Some((rejection, trailers)) =
                peer_rejection_with_metadata_from_head(&head, reset.then_some(true))
            {
                *rejection_trailer = Some((trailers, rejection.code()));
                *status = rejection;
            }
        }
        Err(error) if error.reason() == Some(Reason::REFUSED_STREAM) => {
            *rejection_trailer = None;
            *status = Status::from_h2_post_dispatch(error);
        }
        _ => {}
    }
}

/// Unary response after a closed client-streaming upload is fully queued.
///
/// No deadline arm: the caller only uses this when the deadline is absent, so
/// the wait does not embed a sleep timer.
async fn await_closed_client_response<Resp: CodecMessage>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    tap: Option<&CallLogger>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Resp>, Status> {
    let mut send = ResetSend::new(send_stream);
    let fut = async {
        let response = resp_fut.await.map_err(Status::from_h2_post_dispatch)?;
        finish_unary::<Resp>(response, &wire, tap, &cancel_rx).await
    };
    tokio::pin!(fut);
    let result = tokio::select! {
        biased;
        _ = cancel_rx.wait() => {
            send.stream_mut().send_reset(Reason::CANCEL);
            Err(Status::cancelled())
        }
        result = &mut fut => result,
    };
    send.live = false;
    note_client_stream_end(socket, &result);
    result
}

/// Send a closed upload while reading its final unary response. A completed
/// response ends the RPC even when the peer stops accepting request bytes.
async fn send_client_rest<Resp: CodecMessage>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    rest: EncodedUpload,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    tap: Option<CallLogger>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Resp>, Status> {
    let mut send = ResetSend::new(send_stream);
    let mut send_done = false;
    let mut send_failed = false;
    let result = {
        let send_fut = pump_encoded_rest(send.stream_mut(), rest, wire, tap.as_ref());
        tokio::pin!(send_fut);
        let response_fut = async {
            let response = resp_fut.await.map_err(Status::from_h2_post_dispatch)?;
            finish_unary::<Resp>(response, &wire, tap.as_ref(), &cancel_rx).await
        };
        tokio::pin!(response_fut);
        loop {
            tokio::select! {
                biased;
                _ = cancel_rx.wait() => break Err(Status::cancelled()),
                result = &mut response_fut => break result,
                sent = &mut send_fut, if !send_done => {
                    send_done = true;
                    // Like the live upload pump, a wire send failure does not
                    // discard a response already queued by the peer.
                    send_failed = !matches!(sent, PumpEnd::HalfClosed);
                }
            }
        }
    };
    if !send_done
        || send_failed
        || matches!(&result, Err(status) if status.code() == Code::Cancelled)
    {
        send.stream_mut().send_reset(Reason::CANCEL);
    }
    send.live = false;
    note_client_stream_end(socket, &result);
    result
}

fn note_client_stream_end<T>(
    socket: Option<crate::channelz::SocketId>,
    result: &Result<T, Status>,
) {
    if let Some(sock) = socket {
        crate::channelz::Registry::global().note_local_stream_finished(
            sock,
            result.is_ok(),
            u64::from(result.is_ok()),
        );
    }
}

/// HTTP response after a closed upload with no deadline.
///
/// The gRPC envelope is built after this resolves so the wait future does not
/// carry it.
struct ReadyHttp {
    received: Result<http::Response<backend::RecvStream>, Status>,
    send: ResetSend,
    later_cancel: crate::rpc_cancel::RpcCancel,
}

async fn wait_ready_bidi_http(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    cancel_rx: crate::rpc_cancel::RpcCancel,
) -> ReadyHttp {
    let mut send = ResetSend::new(send_stream);
    let later_cancel = cancel_rx.clone();
    let cancelled = cancel_rx;
    let response_fut = async { resp_fut.await.map_err(Status::from_h2_post_dispatch) };
    tokio::pin!(response_fut);
    let received = tokio::select! {
        biased;
        _ = cancelled.wait() => {
            send.stream_mut().send_reset(Reason::CANCEL);
            Err(Status::cancelled())
        }
        result = &mut response_fut => result,
    };
    send.live = false;
    ReadyHttp {
        received,
        send,
        later_cancel,
    }
}

fn finish_ready_bidi<Resp>(
    ready: ReadyHttp,
    wire: Wire,
    tap: Option<CallLogger>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Streaming<Resp>>, Status>
where
    Resp: CodecMessage + Send + 'static,
{
    let ReadyHttp {
        received,
        mut send,
        later_cancel,
    } = ready;
    let result = match received {
        Ok(response) => {
            finish_stream::<Resp>(response, wire.limits, None, wire.accept_gzip, tap.clone())
        }
        Err(status) => Err(status),
    };
    match result {
        Ok(response) => {
            if let Some(sock) = socket {
                crate::channelz::Registry::global().note_stream_started(sock, true);
            }
            let (completed_tx, completed_rx) = tokio::sync::oneshot::channel();
            send.live = false;
            if let Some(stream) = send.stream.take() {
                crate::wire::hold_half_closed_send(stream, later_cancel, None, completed_rx);
            }
            Ok(response.map(|stream| {
                stream
                    .bind_channelz_socket(socket)
                    .with_outbound_completion(completed_tx)
            }))
        }
        Err(status) => {
            if let Some(sock) = socket {
                let global = crate::channelz::Registry::global();
                global.note_stream_started(sock, true);
                global.note_stream_end(sock, false);
            }
            Err(status)
        }
    }
}

type BidiFut<Resp> =
    Pin<Box<dyn Future<Output = Result<Response<Streaming<Resp>>, Status>> + Send>>;

/// Build the deadline header wait inside this function so the caller stores a pointer.
#[inline(never)]
fn box_bidi_deadline<Resp>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    tap: Option<CallLogger>,
    deadline: Option<tokio::time::Instant>,
    socket: Option<crate::channelz::SocketId>,
) -> BidiFut<Resp>
where
    Resp: CodecMessage + Send + 'static,
{
    Box::pin(await_flushed_bidi_headers(
        resp_fut,
        send_stream,
        cancel_rx,
        wire,
        tap,
        deadline,
        socket,
    ))
}

/// Box the independent upload so its state stays out of the call future.
#[inline(never)]
#[allow(
    clippy::too_many_arguments,
    reason = "build an upload from the opened transport and call state"
)]
fn box_bidi_upload<Req, Resp>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    upload: BidiUpload<Req>,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    tap: Option<CallLogger>,
    deadline: Option<tokio::time::Instant>,
    socket: Option<crate::channelz::SocketId>,
) -> BidiFut<Resp>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
{
    Box::pin(run_bidi_live(
        resp_fut,
        send_stream,
        upload,
        |_| {},
        cancel_rx,
        wire,
        tap,
        deadline,
        socket,
    ))
}

#[allow(
    clippy::too_many_arguments,
    reason = "response half plus cancel, deadline, and the already-queued upload"
)]
/// Headers, cancel, and deadline after a closed upload is fully queued.
async fn await_flushed_bidi_headers<Resp>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    tap: Option<CallLogger>,
    deadline: Option<tokio::time::Instant>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Streaming<Resp>>, Status>
where
    Resp: CodecMessage + Send + 'static,
{
    let mut send = ResetSend::new(send_stream);
    let later_cancel = cancel_rx.clone();
    let cancelled = cancel_rx;
    let response_fut = async {
        let response = resp_fut.await.map_err(Status::from_h2_post_dispatch)?;
        finish_stream::<Resp>(
            response,
            wire.limits,
            deadline,
            wire.accept_gzip,
            tap.clone(),
        )
    };
    tokio::pin!(response_fut);
    let until_deadline = async {
        match deadline {
            Some(at) => tokio::time::sleep_until(at).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::pin!(until_deadline);
    let result = tokio::select! {
        biased;
        () = &mut until_deadline => {
            send.stream_mut().send_reset(Reason::CANCEL);
            Err(Status::deadline_exceeded())
        }
        _ = cancelled.wait() => {
            send.stream_mut().send_reset(Reason::CANCEL);
            Err(Status::cancelled())
        }
        result = &mut response_fut => result,
    };
    send.live = false;
    let result = prefer_deadline(result, deadline);
    match result {
        Ok(response) => {
            if let Some(sock) = socket {
                crate::channelz::Registry::global().note_stream_started(sock, true);
            }
            let (completed_tx, completed_rx) = tokio::sync::oneshot::channel();
            send.live = false;
            if let Some(stream) = send.stream.take() {
                crate::wire::hold_half_closed_send(stream, later_cancel, deadline, completed_rx);
            }
            Ok(response.map(|stream| {
                stream
                    .bind_channelz_socket(socket)
                    .with_outbound_completion(completed_tx)
            }))
        }
        Err(status) => {
            if let Some(sock) = socket {
                let global = crate::channelz::Registry::global();
                global.note_stream_started(sock, true);
                global.note_stream_end(sock, false);
            }
            Err(status)
        }
    }
}

/// Closed uploads that exceed the send buffer need the same independent
/// response and upload lifetimes as a live producer. Fully queued uploads
/// continue to use the smaller, task-free header wait.
enum BidiUpload<Req> {
    Messages {
        rx: Streaming<Req>,
        budget: ByteBudgetTracker,
    },
    Encoded(EncodedUpload),
    Policy(Box<upload_retry::BidiInput<Req>>),
}

async fn pump_encoded_rest(
    send: &mut backend::SendStream,
    rest: EncodedUpload,
    wire: Wire,
    tap: Option<&CallLogger>,
) -> PumpEnd {
    let EncodedUpload { segments, permit } = rest;
    if crate::wire::send::send_segments(send, segments, true, wire.send_buffer)
        .await
        .is_err()
    {
        drop(permit);
        send.send_reset(Reason::INTERNAL_ERROR);
        return PumpEnd::Reset;
    }
    drop(permit);
    if let Some(tap) = tap {
        tap.log_half_close();
    }
    PumpEnd::HalfClosed
}

#[allow(
    clippy::too_many_arguments,
    reason = "own the opened stream and independent upload with call cancellation and deadline state"
)]
async fn run_bidi_live<Req, Resp>(
    resp_fut: backend::ResponseFuture,
    send_stream: backend::SendStream,
    upload: BidiUpload<Req>,
    on_head: impl FnOnce(&http::Response<backend::RecvStream>),
    cancel_rx: crate::rpc_cancel::RpcCancel,
    wire: Wire,
    tap: Option<CallLogger>,
    deadline: Option<tokio::time::Instant>,
    socket: Option<crate::channelz::SocketId>,
) -> Result<Response<Streaming<Resp>>, Status>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
{
    // A spawned pump can RST before headers; without this channel the Call
    // would see UNAVAILABLE from h2 instead of StreamSender::fail's status.
    // The Call deadline does not set cancel_rx (`is_cancelled` is not
    // deadline). Watch the same Instant here so a Ready DEADLINE_EXCEEDED
    // Call does not leave SendStream parked on a watch that never fires.
    let (fail_tx, fail_rx) = tokio::sync::oneshot::channel();
    let (completed_tx, mut completed_rx) = tokio::sync::oneshot::channel::<()>();
    let pump_tap = tap.clone();
    // Capture an armed guard before spawning: task destruction before its
    // first poll, an upload panic, or runtime shutdown must still reset the
    // request while the response future/stream owns another HTTP/2 reference.
    let send = ResetSend::new(send_stream);
    let upload = {
        let cancel_rx = cancel_rx.clone();
        async move {
            let mut send = send;
            let tap = pump_tap;
            let until_deadline = async {
                match deadline {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(until_deadline);
            let end = {
                let pump = async {
                    match upload {
                        BidiUpload::Messages { rx, budget } => {
                            pump_outbound_budget(
                                send.stream_mut(),
                                rx,
                                None,
                                CallSignals {
                                    cancel: &cancel_rx,
                                    deadline,
                                },
                                wire,
                                &budget,
                                tap.as_ref(),
                                socket,
                                None,
                                OutBatch::encode_measured,
                            )
                            .await
                        }
                        BidiUpload::Policy(input) => {
                            // Keep the recording and replay state machines off the
                            // ordinary bidi task's stack.
                            Box::pin(input.pump(
                                send.stream_mut(),
                                &cancel_rx,
                                wire,
                                tap.as_ref(),
                                deadline,
                                socket,
                            ))
                            .await
                        }
                        BidiUpload::Encoded(rest) => {
                            pump_encoded_rest(send.stream_mut(), rest, wire, tap.as_ref()).await
                        }
                    }
                };
                tokio::pin!(pump);
                tokio::select! {
                    biased;
                    _ = &mut completed_rx => None,
                    () = &mut until_deadline => None,
                    // Headers can return before an upload clears HTTP/2 flow
                    // control. Keep cancellation active even if the caller
                    // retains the response stream without polling it.
                    () = cancel_rx.wait() => None,
                    end = &mut pump => Some(end),
                }
            };
            match end {
                None => send.stream_mut().send_reset(Reason::CANCEL),
                Some(PumpEnd::Failed(status)) => {
                    // Hold RST until the Call takes this status. RST first
                    // and resp_fut surfaces CANCEL as UNAVAILABLE
                    // ("stream no longer needed") on the same poll.
                    let (ack, received) = tokio::sync::oneshot::channel();
                    fail_tx.send((status, ack)).ok();
                    // A selected failure is logged by the Call before it
                    // acknowledges. If the Call finished or was dropped, the
                    // pump owns the pending event before it resets the stream.
                    if received.await.is_err() {
                        if let Some(tap) = &tap {
                            tap.log_pending_streaming_sender_failure();
                        }
                    }
                    send.stream_mut().send_reset(Reason::CANCEL);
                }
                Some(PumpEnd::HalfClosed) => {
                    // Preserve cancellation before response completion, but
                    // release the parked send half after terminal trailers.
                    tokio::select! {
                        biased;
                        _ = &mut completed_rx => {},
                        _ = cancel_rx.wait() => {
                            if cancel_rx.is_cancelled() {
                                send.stream_mut().send_reset(Reason::CANCEL);
                            }
                        }
                        () = &mut until_deadline => send.stream_mut().send_reset(Reason::CANCEL),
                    }
                }
                Some(PumpEnd::Reset) => {}
            }
            // Normal completion has already handled cancellation/reset, or
            // observed clean response completion after request half-close.
            send.live = false;
        }
    };
    // A log sink may block until the peer answers, so it must not run on the
    // task that reads the answer.
    let slot = if tap.is_none() {
        resp_fut.lone_upload_slot()
    } else {
        None
    };
    let pump_task = crate::transport::hosted::run(upload, slot);
    let (result, deadline_checked) = {
        let fut = async {
            let response = resp_fut.await.map_err(Status::from_h2_post_dispatch)?;
            // Classify the peer's original head before ending the writer.
            on_head(&response);
            finish_stream::<Resp>(
                response,
                wire.limits,
                deadline,
                wire.accept_gzip,
                tap.clone(),
            )
        };
        tokio::pin!(fut);
        let until_deadline = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(until_deadline);
        let cancelled = cancel_rx;
        let mut fail_done = false;
        // Drop any unselected failure and its acknowledgement before
        // joining the writer, which may already be waiting for that ack.
        let mut fail_rx = fail_rx;
        loop {
            tokio::select! {
                biased;
                () = &mut until_deadline => break (Err(Status::deadline_exceeded()), false),
                _ = cancelled.wait() => break (Err(Status::cancelled()), false),
                status = &mut fail_rx, if !fail_done => {
                    match status {
                        Ok((status, ack)) => {
                            // Fix deadline preference before calling the sink:
                            // the callback must not change the selected status.
                            let result = prefer_deadline(Err(status), deadline);
                            if let Some(tap) = &tap {
                                tap.log_pending_streaming_sender_failure();
                            }
                            ack.send(()).ok();
                            break (result, true);
                        }
                        Err(_) => fail_done = true,
                    }
                }
                result = &mut fut => break (result, false),
            }
        }
    };
    let result = if deadline_checked {
        result
    } else {
        prefer_deadline(result, deadline)
    };
    // Channelz: count the attempt's stream like unary (started on every
    // post-setup attempt, end on failure now and on success via the bound
    // Streaming's polls/drop). Sent messages were claimed by the pump.
    match result {
        Ok(response) => {
            if let Some(sock) = socket {
                crate::channelz::Registry::global().note_stream_started(sock, true);
            }
            Ok(response.map(|stream| {
                stream
                    .bind_channelz_socket(socket)
                    .with_outbound_completion(completed_tx)
            }))
        }
        Err(status) => {
            // A terminal response ends the request half as well. Wait for the
            // owned upload to observe completion before releasing the Call so
            // encoded bytes and their budget charge cannot outlive this error.
            drop(completed_tx);
            // A panicked writer may have removed a message without
            // recording it. Never replay a possibly incomplete prefix.
            let status = if pump_task.await.is_err() {
                status.into_application_error()
            } else {
                status
            };
            if let Some(sock) = socket {
                let global = crate::channelz::Registry::global();
                global.note_stream_started(sock, true);
                global.note_stream_end(sock, false);
            }
            Err(status)
        }
    }
}

// Uploads can fail with DEADLINE_EXCEEDED from the peer, the request
// sender or the client timer. Only the timer cancels the RPC.
fn upload_timed_out(status: &Status, deadline: Option<tokio::time::Instant>) -> bool {
    local_deadline_exceeded(status)
        && deadline.is_some_and(|end| tokio::time::Instant::now() >= end)
}

fn finish_upload_error(
    status: &Status,
    cancel: &crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    attempt: &mut Option<AttemptGuard>,
    call: &mut CallGuard,
) {
    let reason = if cancel.is_cancelled() {
        Some(CancellationReason::CallerCancelled)
    } else if upload_timed_out(status, deadline) {
        Some(CancellationReason::DeadlineExceeded)
    } else {
        None
    };
    if let Some(reason) = reason {
        cancel_attempt(attempt, reason);
        call.cancel(reason);
    }
    finish_attempt(attempt, status);
    call.finish(status);
}

impl super::Channel {
    /// Send one request and receive a stream of replies.
    ///
    /// Await the [`Call`] for response headers and a [`Streaming`] body.
    /// A [`crate::CallHandle`] can cancel the RPC before or after headers
    /// arrive. The deadline also covers the response stream. Dropping the
    /// pending call or an unfinished stream cancels the RPC.
    ///
    /// [`Streaming::trailers`] waits for the final status, even with unread
    /// messages. A non-OK status returns an error. Binary trailers stay
    /// separate from the initial headers. Exceeding either
    /// [message limit](Self::message_limits) returns [`Code::ResourceExhausted`].
    ///
    /// ```no_run
    /// # use pbrs_grpc::{Channel, HelloReply, HelloRequest, Request};
    /// # async fn run(channel: Channel) -> Result<(), pbrs_grpc::Status> {
    /// let mut req = HelloRequest::new();
    /// req.set_name("world");
    /// let mut stream = channel
    ///     .server_streaming::<HelloRequest, HelloReply>(
    ///         "/helloworld.Greeter/ServerHello",
    ///         Request::new(req),
    ///     )
    ///     .await?
    ///     .into_inner();
    /// while let Some(reply) = stream.message().await? {
    ///     let _ = reply;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn server_streaming<Req, Resp>(
        &self,
        path: &'static str,
        mut req: Request<Req>,
    ) -> Call<Response<Streaming<Resp>>>
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
    {
        #[cfg(feature = "xds")]
        if let Some(routed) = self.xds_route(path, &mut req) {
            let call = routed.channel.server_streaming(path, req);
            return routed.finish(call);
        }
        let channel = self.clone();
        let state = channel.local.service_config.get();
        let prepared = channel.prepare_outbound(path, &mut req, state.as_deref());
        let end_hooks = req.take_end_hooks();
        let cancel = crate::rpc_cancel::RpcCancel::new_unary(channel.local.binlog.is_some());
        let cancel_rx = cancel.clone();
        let reset = cancel.clone();
        let wire = channel.wire_for(path, state.as_deref());
        let observer = channel.local.observer.clone();
        let label = observer.as_ref().and_then(|_| req.take_telemetry_label());
        // Destructure before the async block so the envelope is not stored
        // in the future; only the parts cross awaits.
        let wait = req.wait_for_ready();
        let req_timeout = req.timeout();
        // Field moves, not `into_parts`: passing the envelope by value copies it.
        let msg = req.message;
        let mut md = req.head.metadata;
        let compress = req.head.compress.unwrap_or(false);
        let ua = req.head.user_agent;
        Call::new(
            cancel,
            Box::pin(async move {
                // Labels are built per use, only when observed, so an
                // unobserved call neither constructs nor stores them.
                let labels = || {
                    CallLabels::new(
                        path,
                        Some(channel.local.authority.as_str()),
                        CallRole::Client,
                    )
                };
                let call_start = crate::telemetry::call_started_at(observer.is_some());
                if let Some(obs) = &observer {
                    obs.on_call_start(&labels());
                }
                let owned_labels = observer
                    .as_ref()
                    .map(|_| ObservedCall::new(&labels(), label, channel.inner.default_place()));
                let mut call_guard = CallGuard::new(
                    observer.clone(),
                    owned_labels.clone(),
                    call_start,
                    channel.inner.channelz.entry(),
                );

                call_guard.on_end(end_hooks);
                if let Err(status) = prepared {
                    call_guard.reject(RejectionReason::ClientInterceptor, &status);
                    return Err(status);
                }
                let deadline = deadline_from(req_timeout);
                if !channel.local.credentials.is_empty() {
                    Box::pin(channel.add_credentials(
                        path,
                        &mut md,
                        deadline,
                        &cancel_rx,
                        &mut call_guard,
                    ))
                    .await?;
                }
                let frame = CallSignals {
                    cancel: &cancel_rx,
                    deadline,
                }
                .encode_request(
                    &channel,
                    path,
                    &msg,
                    compress,
                    wire,
                    &mut call_guard,
                )?;
                // The original message is no longer needed after encoding.
                drop(msg);
                let ua = ua.unwrap_or_else(|| channel.local.user_agent.clone());
                let permit = match channel.take_rpc_slot() {
                    Ok(p) => p,
                    Err(status) => {
                        call_guard.reject(RejectionReason::ConcurrencyLimit, &status);
                        return Err(status);
                    }
                };
                channel.local.retry_stats.record_call();
                let tap = channel
                    .local
                    .binlog
                    .as_ref()
                    .and_then(|binlog| binlog.start_call(path, crate::binlog::Logger::Client));
                let cancel_log = tap
                    .as_ref()
                    .map(|logger| cancel_rx.observe_unary_cancel(logger));
                let state = channel.local.service_config.get();
                let method = Self::method_entry(state.as_deref(), path);
                let retry_policy = method.and_then(|m| m.retry_policy.as_ref());
                let throttler = state.as_ref().and_then(|s| s.throttler.as_ref());
                let retry_log = tap.as_ref().filter(|_| retry_policy.is_some());
                if let Some(log) = retry_log {
                    log.defer_retry_trailers();
                }
                let mut replay = RequestReplay::new(frame, retry_policy.is_some(), wire.limits);
                let mut attempt_idx = 1u32;
                let mut policy_attempts = 1u32;
                let mut backoff_index = 0;
                let mut policy_dispatch =
                    retry_policy.map(|_| PolicyRetryDispatch::new(&channel.local.retry_stats));
                let mut retried = false;
                let mut resend = false;
                loop {
                    let _ = match remaining_timeout(deadline) {
                        Ok(t) => t,
                        Err(status) => {
                            call_guard.cancel(CancellationReason::DeadlineExceeded);
                            channel.local.retry_stats.record_committed(false);
                            return Err(status);
                        }
                    };
                    let start = AttemptStart {
                        previous: policy_attempts - 1,
                        transparent: std::mem::take(&mut resend),
                    };
                    let mut attempt_guard = call_guard.start_attempt(attempt_idx, &start, &md);
                    let queue_start = observer.as_ref().map(|_| tokio::time::Instant::now());
                    let live = match channel
                        .grab(&cancel_rx, deadline, wait, path, Some(&md))
                        .await
                    {
                        Ok(live) => {
                            if let (Some(obs), Some(queue_start)) = (&observer, &queue_start) {
                                obs.on_queue_wait(&labels(), queue_start.elapsed());
                            }
                            place_attempt(&mut attempt_guard, &live.load);
                            live
                        }
                        Err(status) => {
                            if cancel_rx.is_cancelled() {
                                cancel_attempt(
                                    &mut attempt_guard,
                                    CancellationReason::CallerCancelled,
                                );
                                call_guard.cancel(CancellationReason::CallerCancelled);
                            } else if status.code() == Code::DeadlineExceeded {
                                cancel_attempt(
                                    &mut attempt_guard,
                                    CancellationReason::DeadlineExceeded,
                                );
                                call_guard.cancel(CancellationReason::DeadlineExceeded);
                            } else {
                                reject_attempt(
                                    &mut attempt_guard,
                                    RejectionReason::SetupFailed,
                                    &status,
                                );
                                call_guard.reject(RejectionReason::SetupFailed, &status);
                            }
                            channel.local.retry_stats.record_committed(false);
                            finish_attempt(&mut attempt_guard, &status);
                            return Err(status);
                        }
                    };
                    let pool::LiveConn {
                        send,
                        mut load,
                        lease,
                        driver,
                        route,
                        channelz_socket: live_socket,
                    } = live;
                    let byte_permit = match channel.local.byte_budget.acquire(replay.total_len()) {
                        Ok(p) => p,
                        Err(status) => {
                            reject_attempt(
                                &mut attempt_guard,
                                RejectionReason::ByteBudgetExceeded,
                                &status,
                            );
                            call_guard.reject(RejectionReason::ByteBudgetExceeded, &status);
                            channel.local.retry_stats.record_committed(false);
                            finish_attempt(&mut attempt_guard, &status);
                            return Err(status);
                        }
                    };
                    if let Some(obs) = &observer {
                        obs.on_bytes_sent(&labels(), replay.total_len());
                    }
                    if let Some(guard) = &attempt_guard {
                        guard.sent_frame(replay.total_len());
                    }
                    let attempt_tap = meter_attempt(attempt_guard.as_ref(), tap.as_ref());
                    let attempt_deadline = retry_policy
                        .and_then(|policy| policy.per_attempt_recv_timeout)
                        .and_then(|budget| deadline_from(Some(budget)))
                        .map(|capped| deadline.map_or(capped, |overall| overall.min(capped)))
                        .or(deadline);
                    let routing = channel.local.for_attempt(&route);
                    let mut response_committed = false;
                    let result = run_server_stream_frame(
                        send,
                        &routing,
                        path,
                        attempt_metadata(attempt_guard.as_ref(), &md),
                        req_timeout,
                        attempt_deadline,
                        compress,
                        replay.next_attempt(),
                        cancel_rx.clone(),
                        wire,
                        ua.clone(),
                        byte_permit,
                        attempt_tap.as_ref(),
                        live_socket,
                        policy_attempts - 1,
                        policy_dispatch.as_mut(),
                        &mut response_committed,
                    )
                    .await;
                    load.observe_headers(&result);
                    match result {
                        Ok(response) => {
                            let hooked = channel.apply_response_hooks(path, response);
                            match hooked {
                                Ok(mut response) => {
                                    if let Some(bucket) = throttler {
                                        response.get_mut().bind_retry_throttle(
                                            crate::service_config::CallRetryThrottle::new(
                                                bucket,
                                                retry_policy.map(|p| &p.retryable_status_codes),
                                            ),
                                        );
                                    }
                                    channel.local.retry_stats.record_committed(true);
                                    return Ok(pool::attach_conn(
                                        response.map(|stream| stream.bind_cancel_log(cancel_log)),
                                        lease,
                                        driver,
                                        Some(reset),
                                        permit,
                                        live_socket,
                                        load,
                                    )
                                    .map(|stream| {
                                        stream.bind_telemetry(Some(call_guard), attempt_guard)
                                    }));
                                }
                                Err(status) => {
                                    if cancel_rx.is_cancelled() {
                                        cancel_attempt(
                                            &mut attempt_guard,
                                            CancellationReason::CallerCancelled,
                                        );
                                        call_guard.cancel(CancellationReason::CallerCancelled);
                                    } else if status.code() == Code::DeadlineExceeded {
                                        cancel_attempt(
                                            &mut attempt_guard,
                                            CancellationReason::DeadlineExceeded,
                                        );
                                        call_guard.cancel(CancellationReason::DeadlineExceeded);
                                    }
                                    channel.local.retry_stats.record_committed(false);
                                    finish_attempt(&mut attempt_guard, &status);
                                    call_guard.finish(&status);
                                    return Err(status);
                                }
                            }
                        }
                        Err(status)
                            if !response_committed
                                && !retried
                                && replay.allowed()
                                && status.is_transparent_retryable()
                                && channel.inner.endpoint.can_redial() =>
                        {
                            drop(lease);
                            drop(driver);
                            finish_attempt(&mut attempt_guard, &status);
                            // The peer proved non-processing; replay the retained frame.
                            retried = true;
                            resend = true;
                            channel.local.retry_stats.record_transparent_retry();
                            call_guard.note_retry(|r| r.transparent_retries += 1);
                            channel.inner.discard_conn(&route).await;
                            attempt_idx += 1;
                        }
                        Err(status) => {
                            // Failed attempts own no live response stream.
                            // Release connection occupancy before any retry
                            // decision or sleep; success transfers its lease.
                            drop(lease);
                            drop(driver);
                            let window = RetryWindow::current(&cancel_rx, deadline);
                            let per_attempt_timeout = window == RetryWindow::Open
                                && attempt_timed_out(&status, attempt_deadline, deadline);
                            let decision = if !response_committed {
                                policy_retry_delay(
                                    throttler.map(Arc::as_ref),
                                    retry_policy,
                                    &status,
                                    replay.policy_attempt(policy_attempts),
                                    &mut backoff_index,
                                    per_attempt_timeout,
                                    window,
                                )
                            } else {
                                PolicyDecision::Declined
                            };
                            if let Some(log) = retry_log {
                                let retrying = matches!(decision, PolicyDecision::Proceed { .. });
                                log.resolve_retry_trailer((!retrying).then_some(&status));
                            }
                            match decision {
                                PolicyDecision::Proceed {
                                    delay,
                                    via_pushback,
                                } => {
                                    if status.is_transport() {
                                        channel.inner.discard_conn(&route).await;
                                    }
                                    finish_attempt(&mut attempt_guard, &status);
                                    let slept = first_of(
                                        async {
                                            tokio::time::sleep(delay).await;
                                            Ok::<(), Status>(())
                                        },
                                        &cancel_rx,
                                        deadline,
                                    )
                                    .await;
                                    if let Err(sleep_status) = slept {
                                        if cancel_rx.is_cancelled() {
                                            call_guard.cancel(CancellationReason::CallerCancelled);
                                        } else {
                                            call_guard.cancel(CancellationReason::DeadlineExceeded);
                                        }
                                        channel.local.retry_stats.record_committed(false);
                                        call_guard.finish(&sleep_status);
                                        return Err(sleep_status);
                                    }
                                    if let Some(dispatch) = policy_dispatch.as_mut() {
                                        dispatch.arm(via_pushback, per_attempt_timeout);
                                    }
                                    call_guard.note_retry(|r| {
                                        r.retries += 1;
                                        r.delay += delay;
                                    });
                                    policy_attempts += 1;
                                    attempt_idx += 1;
                                    continue;
                                }
                                PolicyDecision::Throttled => {
                                    channel.local.retry_stats.record_throttled();
                                }
                                PolicyDecision::PushbackRefused => {
                                    channel.local.retry_stats.record_pushback_refusal();
                                }
                                PolicyDecision::Declined => {
                                    if !response_committed
                                        && replay.allowed()
                                        && retry_exhausted(
                                            retry_policy,
                                            &status,
                                            policy_attempts,
                                            per_attempt_timeout,
                                            window,
                                        )
                                    {
                                        channel.local.retry_stats.record_exhausted();
                                    }
                                }
                            }
                            if status.is_transport() {
                                channel.inner.discard_conn(&route).await;
                            }
                            if cancel_rx.is_cancelled() {
                                cancel_attempt(
                                    &mut attempt_guard,
                                    CancellationReason::CallerCancelled,
                                );
                                call_guard.cancel(CancellationReason::CallerCancelled);
                            } else if local_deadline_exceeded(&status) {
                                cancel_attempt(
                                    &mut attempt_guard,
                                    CancellationReason::DeadlineExceeded,
                                );
                                call_guard.cancel(CancellationReason::DeadlineExceeded);
                            }
                            channel.local.retry_stats.record_committed(false);
                            finish_attempt(&mut attempt_guard, &status);
                            call_guard.finish(&status);
                            return Err(status);
                        }
                    }
                }
            }),
        )
    }

    /// Send a stream of requests and await one response.
    ///
    /// Use the [`StreamSender`] to enqueue messages. Close or drop it to finish
    /// the upload. Poll the [`Call`] concurrently if the queue might fill.
    /// A send can succeed locally even when the server finishes early.
    /// Check the final response for success.
    ///
    /// Dropping the pending call, cancelling via [`crate::CallHandle`] or
    /// reaching the deadline resets the stream, even after the upload closes.
    /// To cancel before sending any messages, keep the sender open until the
    /// call returns [`Code::Cancelled`]. [`StreamSender::fail`] resets the
    /// stream and returns the supplied status to the caller without sending
    /// a request-side `grpc-status`.
    ///
    /// On success, [`crate::Response::trailers`] holds trailing metadata,
    /// including `-bin` values, separately from the response headers.
    /// Exceeding either [message limit](Self::message_limits) returns
    /// [`Code::ResourceExhausted`].
    ///
    /// A method [retry policy](Self::service_config) can replay buffered
    /// messages after a retryable trailers-only failure. Use it only when
    /// repeating the operation is safe. Keep using the same sender. Writes
    /// can wait during backoff. The next attempt sends saved messages first.
    /// Ordinary response headers or exhausted replay storage commit the call.
    ///
    /// ```no_run
    /// # use pbrs_grpc::{Channel, HelloReply, HelloRequest, Request};
    /// # async fn run(channel: Channel) -> Result<(), pbrs_grpc::Status> {
    /// let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(
    ///     "/helloworld.Greeter/ClientHello",
    ///     Request::new(()),
    /// );
    /// for name in ["ada", "grace"] {
    ///     let mut req = HelloRequest::new();
    ///     req.set_name(name);
    ///     tx.send(req).await?;
    /// }
    /// tx.close();
    /// let reply = call.await?.into_inner();
    /// # let _ = reply;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use = "dropping a client-streaming Call resets the stream"]
    pub fn client_streaming<Req, Resp>(
        &self,
        path: &'static str,
        req: Request<()>,
    ) -> (StreamSender<Req>, Call<Response<Resp>>)
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
    {
        self.client_streaming_with_input(path, req, true, |wire, compress| {
            let (tx, rx) = Streaming::channel(self.local.config.stream_buffer_size());
            (tx.for_upload(wire.limits, compress), rx)
        })
    }

    /// Upload a [`Stream`](futures_core::Stream) of requests and receive one reply.
    ///
    /// The upload task polls the source in batches bounded by
    /// [`Self::stream_buffer_size`]. End of input half-closes the request.
    /// The source is consumed once. To use a method retry policy with
    /// buffered requests, use [`Self::client_streaming`].
    ///
    /// ```no_run
    /// # use pbrs_grpc::{Channel, HelloReply, HelloRequest, Request, Status};
    /// # async fn upload(channel: Channel) -> Result<(), Status> {
    /// let requests = futures_util::stream::iter([Ok(HelloRequest::new())]);
    /// let reply = channel.client_streaming_from_stream::<_, HelloReply, _>(
    ///     "/helloworld.Greeter/ClientHello",
    ///     Request::new(requests),
    /// ).await?;
    /// # let _ = reply;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use = "dropping a client-streaming Call resets the stream"]
    pub fn client_streaming_from_stream<Req, Resp, S>(
        &self,
        path: &'static str,
        request: Request<S>,
    ) -> Call<Response<Resp>>
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
        S: futures_core::Stream<Item = Result<Req, Status>> + Send + 'static,
    {
        let (stream, parts) = request.into_message_and_parts();
        self.client_streaming_with_input(
            path,
            Request::<()>::from_message_and_parts((), parts),
            false,
            |wire, compress| {
                (
                    (),
                    Streaming::from_input(
                        stream,
                        wire.limits,
                        compress,
                        self.local.config.stream_buffer_size(),
                    ),
                )
            },
        )
        .1
    }

    fn client_streaming_with_input<Req, Resp, Input>(
        &self,
        path: &'static str,
        mut req: Request<()>,
        native_sender: bool,
        input: impl FnOnce(Wire, bool) -> (Input, Streaming<Req>),
    ) -> (Input, Call<Response<Resp>>)
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
    {
        #[cfg(feature = "xds")]
        if let Some(routed) = self.xds_route(path, &mut req) {
            let (input, call) =
                routed
                    .channel
                    .client_streaming_with_input(path, req, native_sender, input);
            return (input, routed.finish(call));
        }
        let state = self.local.service_config.get();
        let prepared = self.prepare_outbound(path, &mut req, state.as_deref());
        let end_hooks = req.take_end_hooks();
        let wire = self.wire_for(path, state.as_deref());
        let throttle = Self::request_stream_throttle(state.as_deref(), path);
        let (tx, mut rx) = input(wire, req.compress());
        let cancel = crate::rpc_cancel::RpcCancel::new_unary(self.local.binlog.is_some());
        let cancel_rx = cancel.clone();
        let channel = self.clone();
        let observer = self.local.observer.clone();
        let label = observer.as_ref().and_then(|_| req.take_telemetry_label());
        // Destructure before the async block so the envelope is not stored
        // in the future; only the parts cross awaits.
        let wait = req.wait_for_ready();
        let req_timeout = req.timeout();
        // Field moves, not `into_parts`: passing the envelope by value copies it.
        let mut md = req.head.metadata;
        let compress = req.head.compress.unwrap_or(false);
        let ua = req.head.user_agent;
        let call = Call::new(
            cancel,
            Box::pin(async move {
                // Labels are built per use, only when observed, so an
                // unobserved call neither constructs nor stores them.
                let labels = || {
                    CallLabels::new(
                        path,
                        Some(channel.local.authority.as_str()),
                        CallRole::Client,
                    )
                };
                let call_start = crate::telemetry::call_started_at(observer.is_some());
                if let Some(obs) = &observer {
                    obs.on_call_start(&labels());
                }
                let owned_labels = observer
                    .as_ref()
                    .map(|_| ObservedCall::new(&labels(), label, channel.inner.default_place()));
                let mut call_guard = CallGuard::new(
                    observer.clone(),
                    owned_labels.clone(),
                    call_start,
                    channel.inner.channelz.entry(),
                );

                call_guard.on_end(end_hooks);
                if let Err(status) = prepared {
                    call_guard.reject(RejectionReason::ClientInterceptor, &status);
                    return Err(status);
                }
                let deadline = deadline_from(req_timeout);
                if !channel.local.credentials.is_empty() {
                    Box::pin(channel.add_credentials(
                        path,
                        &mut md,
                        deadline,
                        &cancel_rx,
                        &mut call_guard,
                    ))
                    .await?;
                }
                let _ = match remaining_timeout(deadline) {
                    Ok(t) => t,
                    Err(status) => {
                        call_guard.cancel(CancellationReason::DeadlineExceeded);
                        return Err(status);
                    }
                };
                let user_agent = ua.unwrap_or_else(|| channel.local.user_agent.clone());
                let _permit = match channel.take_rpc_slot() {
                    Ok(p) => p,
                    Err(status) => {
                        call_guard.reject(RejectionReason::ConcurrencyLimit, &status);
                        return Err(status);
                    }
                };
                // Only sender-backed calls opt into buffered replay.
                if let Some(policy) = Self::method_entry(state.as_deref(), path)
                    .and_then(|method| method.retry_policy.as_ref())
                    .filter(|policy| native_sender && !policy.retryable_status_codes.is_empty())
                {
                    let prepared = upload_retry::Prepared {
                        channel: &channel,
                        path,
                        md: &md,
                        user_agent: &user_agent,
                        wait,
                        compress,
                        wire,
                        timeout: req_timeout,
                        deadline,
                        cancel: &cancel_rx,
                        policy,
                        throttler: state.as_ref().and_then(|s| s.throttler.as_deref()),
                        throttle,
                    };
                    return Box::pin(upload_retry::execute(
                        prepared,
                        owned_labels,
                        &mut call_guard,
                        rx,
                    ))
                    .await;
                }
                drop(state);
                let mut attempt_guard = call_guard.start_attempt(1, &AttemptStart::FIRST, &md);
                let attempt_md = attempt_metadata(attempt_guard.as_ref(), &md);
                let queue_start = observer.as_ref().map(|_| tokio::time::Instant::now());
                let tap = channel
                    .local
                    .binlog
                    .as_ref()
                    .and_then(|binlog| binlog.start_call(path, crate::binlog::Logger::Client));
                let _cancel_log = tap
                    .as_ref()
                    .map(|logger| cancel_rx.observe_unary_cancel(logger));
                let tap = meter_attempt(attempt_guard.as_ref(), tap.as_ref());
                let opened = match channel
                    .open_retrying(
                        cancel_rx.clone(),
                        req_timeout,
                        deadline,
                        wait,
                        path,
                        attempt_md,
                        compress,
                        &user_agent,
                        tap.as_ref(),
                    )
                    .await
                {
                    Ok(opened) => {
                        if let (Some(obs), Some(queue_start)) = (&observer, &queue_start) {
                            obs.on_queue_wait(&labels(), queue_start.elapsed());
                        }
                        place_attempt(&mut attempt_guard, &opened.load);
                        opened
                    }
                    Err(status) => {
                        if cancel_rx.is_cancelled() {
                            cancel_attempt(&mut attempt_guard, CancellationReason::CallerCancelled);
                            call_guard.cancel(CancellationReason::CallerCancelled);
                        } else if status.code() == Code::DeadlineExceeded {
                            cancel_attempt(
                                &mut attempt_guard,
                                CancellationReason::DeadlineExceeded,
                            );
                            call_guard.cancel(CancellationReason::DeadlineExceeded);
                        } else {
                            reject_attempt(
                                &mut attempt_guard,
                                RejectionReason::SetupFailed,
                                &status,
                            );
                            call_guard.reject(RejectionReason::SetupFailed, &status);
                        }
                        finish_attempt(&mut attempt_guard, &status);
                        return Err(status);
                    }
                };
                let crate::client::call::Opened {
                    mut load,
                    lease: _lease,
                    driver: _driver,
                    resp_fut,
                    mut send,
                    channelz_socket,
                } = opened;
                let budget = channel.local.byte_budget.clone();
                // Not read again after headers are sent. Ending them here keeps
                // them out of the state polled while the unary response arrives.
                drop(user_agent);
                drop(md);
                // A closed upload with no deadline is the common case. Queue it
                // before waiting so this future does not carry the pump.
                let response: Result<Response<Resp>, Status> =
                    if deadline.is_none() && rx.producer_finished() {
                        if let Some(items) = rx.drain_closed_channel() {
                            match write_closed_upload(
                                &mut send,
                                items,
                                wire,
                                &budget,
                                &tap,
                                channelz_socket,
                                CallSignals {
                                    cancel: &cancel_rx,
                                    deadline,
                                },
                            ) {
                                Ok(ClosedUpload::Sent | ClosedUpload::PeerFinished) => {
                                    await_closed_client_response(
                                        resp_fut,
                                        send,
                                        cancel_rx.clone(),
                                        wire,
                                        tap.as_ref(),
                                        channelz_socket,
                                    )
                                    .await
                                }
                                Ok(ClosedUpload::Rest(rest)) => {
                                    Box::pin(send_client_rest(
                                        resp_fut,
                                        send,
                                        rest,
                                        cancel_rx.clone(),
                                        wire,
                                        tap.clone(),
                                        channelz_socket,
                                    ))
                                    .await
                                }
                                Ok(ClosedUpload::TransportFailed { status, permit }) => {
                                    Err(closed_upload_transport_failure(
                                        resp_fut,
                                        &mut send,
                                        &cancel_rx,
                                        deadline,
                                        status,
                                        permit,
                                        tap.as_ref(),
                                    ))
                                }
                                Err(status) => Err(status),
                            }
                        } else {
                            Box::pin(run_client_stream(
                                resp_fut,
                                send,
                                rx,
                                cancel_rx.clone(),
                                wire,
                                deadline,
                                budget,
                                tap.as_ref(),
                                channelz_socket,
                            ))
                            .await
                        }
                    } else {
                        Box::pin(run_client_stream(
                            resp_fut,
                            send,
                            rx,
                            cancel_rx.clone(),
                            wire,
                            deadline,
                            budget,
                            tap.as_ref(),
                            channelz_socket,
                        ))
                        .await
                    };
                load.finish(response.as_ref().map(Response::trailers));
                let response: Response<Resp> = match response {
                    Ok(r) => r,
                    Err(status) => {
                        charge_upload_failure(throttle.as_ref(), &status, &cancel_rx, deadline);
                        finish_upload_error(
                            &status,
                            &cancel_rx,
                            deadline,
                            &mut attempt_guard,
                            &mut call_guard,
                        );
                        return Err(status);
                    }
                };
                let final_res = channel.apply_response_hooks(path, response);
                match &final_res {
                    Ok(_) => {
                        if let Some(bucket) = &throttle {
                            bucket.success();
                        }
                        if let Some(obs) = &observer {
                            obs.on_bytes_received(&labels(), 0);
                        }
                        finish_attempt(&mut attempt_guard, &Status::ok());
                        call_guard.finish(&Status::ok());
                    }
                    Err(status) => {
                        finish_attempt(&mut attempt_guard, status);
                        call_guard.finish(status);
                    }
                }
                final_res
            }),
        );
        (tx, call)
    }

    /// Send and receive messages independently on one RPC.
    ///
    /// Enqueue requests with the [`StreamSender`] and await the [`Call`] for
    /// response headers and a [`Streaming`] body. Closing the sender ends the
    /// upload. The deadline and [`crate::CallHandle`] still apply while
    /// waiting for headers or reading replies. Dropping the pending call or
    /// unfinished response stream cancels the RPC.
    ///
    /// Before headers arrive, [`StreamSender::fail`] resolves the call with
    /// the supplied status. After headers arrive, the response stream reports
    /// [`Code::Cancelled`]. [`Streaming::trailers`] waits for the final status
    /// even with unread messages and returns an error for non-OK status.
    /// Binary trailers stay separate from the initial headers. Exceeding either
    /// [message limit](Self::message_limits) returns [`Code::ResourceExhausted`].
    ///
    /// As with [`Self::client_streaming`], a method retry policy can replay
    /// buffered messages after a retryable trailers-only failure. Keep the
    /// same sender. Writes can wait during backoff. A successful send confirms
    /// local acceptance only. Use retries only when repeating the operation
    /// is safe. Ordinary response headers or exhausted replay storage commit
    /// the call.
    ///
    /// ```no_run
    /// # use pbrs_grpc::{Channel, HelloReply, HelloRequest, Request};
    /// # async fn run(channel: Channel) -> Result<(), pbrs_grpc::Status> {
    /// let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(
    ///     "/helloworld.Greeter/StreamHello",
    ///     Request::new(()),
    /// );
    /// let mut inbound = call.await?.into_inner();
    /// let mut ping = HelloRequest::new();
    /// ping.set_name("ping");
    /// tx.send(ping).await?;
    /// tx.close();
    /// let _ = inbound.message().await?;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use = "dropping a bidi Call resets the stream"]
    pub fn bidi<Req, Resp>(
        &self,
        path: &'static str,
        req: Request<()>,
    ) -> (StreamSender<Req>, Call<Response<Streaming<Resp>>>)
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
    {
        self.bidi_with_input(path, req, true, |wire, compress| {
            let (tx, rx) = Streaming::channel(self.local.config.stream_buffer_size());
            (tx.for_upload(wire.limits, compress), rx)
        })
    }

    /// Send an owned [`Stream`](futures_core::Stream) while receiving replies.
    ///
    /// The call resolves at response headers. Upload continues while the
    /// reply stream is live. Dropping it early cancels the RPC. As with
    /// [`Self::client_streaming_from_stream`], a method retry policy does
    /// not replay this input. Use [`Self::bidi`] for buffered retries.
    ///
    /// The connection's own task may poll `request`. A stream that blocks its
    /// thread, even inside `tokio::task::block_in_place`, stops the
    /// connection, and waiting there for another RPC on this channel can
    /// deadlock. Await such work, or produce messages on a task of your own.
    #[must_use = "dropping a bidi Call resets the stream"]
    pub fn bidi_from_stream<Req, Resp, S>(
        &self,
        path: &'static str,
        request: Request<S>,
    ) -> Call<Response<Streaming<Resp>>>
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
        S: futures_core::Stream<Item = Result<Req, Status>> + Send + 'static,
    {
        let (stream, parts) = request.into_message_and_parts();
        self.bidi_with_input(
            path,
            Request::<()>::from_message_and_parts((), parts),
            false,
            |wire, compress| {
                (
                    (),
                    Streaming::from_input(
                        stream,
                        wire.limits,
                        compress,
                        self.local.config.stream_buffer_size(),
                    ),
                )
            },
        )
        .1
    }

    fn bidi_with_input<Req, Resp, Input>(
        &self,
        path: &'static str,
        mut req: Request<()>,
        native_sender: bool,
        input: impl FnOnce(Wire, bool) -> (Input, Streaming<Req>),
    ) -> (Input, Call<Response<Streaming<Resp>>>)
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
    {
        #[cfg(feature = "xds")]
        if let Some(routed) = self.xds_route(path, &mut req) {
            let (input, call) = routed
                .channel
                .bidi_with_input(path, req, native_sender, input);
            return (input, routed.finish(call));
        }
        let channel = self.clone();
        let state = channel.local.service_config.get();
        let prepared = channel.prepare_outbound(path, &mut req, state.as_deref());
        let end_hooks = req.take_end_hooks();
        let wire = channel.wire_for(path, state.as_deref());
        let throttle = Self::request_stream_throttle(state.as_deref(), path);
        let (tx, rx) = input(wire, req.compress());
        let cancel = crate::rpc_cancel::RpcCancel::new_unary(channel.local.binlog.is_some());
        let cancel_rx = cancel.clone();
        let reset = cancel.clone();
        let observer = channel.local.observer.clone();
        let label = observer.as_ref().and_then(|_| req.take_telemetry_label());
        // Destructure before the async block so the envelope is not stored
        // in the future; only the parts cross awaits.
        let wait = req.wait_for_ready();
        let req_timeout = req.timeout();
        // Field moves, not `into_parts`: passing the envelope by value copies it.
        let mut md = req.head.metadata;
        let compress = req.head.compress.unwrap_or(false);
        let ua = req.head.user_agent;
        let call = Call::new(
            cancel,
            Box::pin(async move {
                // Labels are built per use, only when observed, so an
                // unobserved call neither constructs nor stores them.
                let labels = || {
                    CallLabels::new(
                        path,
                        Some(channel.local.authority.as_str()),
                        CallRole::Client,
                    )
                };
                let call_start = crate::telemetry::call_started_at(observer.is_some());
                if let Some(obs) = &observer {
                    obs.on_call_start(&labels());
                }
                let owned_labels = observer
                    .as_ref()
                    .map(|_| ObservedCall::new(&labels(), label, channel.inner.default_place()));
                let mut call_guard = CallGuard::new(
                    observer.clone(),
                    owned_labels.clone(),
                    call_start,
                    channel.inner.channelz.entry(),
                );

                call_guard.on_end(end_hooks);
                if let Err(status) = prepared {
                    call_guard.reject(RejectionReason::ClientInterceptor, &status);
                    return Err(status);
                }
                let deadline = deadline_from(req_timeout);
                if !channel.local.credentials.is_empty() {
                    Box::pin(channel.add_credentials(
                        path,
                        &mut md,
                        deadline,
                        &cancel_rx,
                        &mut call_guard,
                    ))
                    .await?;
                }
                let _ = match remaining_timeout(deadline) {
                    Ok(t) => t,
                    Err(status) => {
                        call_guard.cancel(CancellationReason::DeadlineExceeded);
                        return Err(status);
                    }
                };
                let user_agent = ua.unwrap_or_else(|| channel.local.user_agent.clone());
                let permit = match channel.take_rpc_slot() {
                    Ok(p) => p,
                    Err(status) => {
                        call_guard.reject(RejectionReason::ConcurrencyLimit, &status);
                        return Err(status);
                    }
                };
                // Only sender-backed calls opt into buffered replay.
                if let Some(policy) = Self::method_entry(state.as_deref(), path)
                    .and_then(|method| method.retry_policy.as_ref())
                    .filter(|policy| native_sender && !policy.retryable_status_codes.is_empty())
                {
                    let prepared = upload_retry::Prepared {
                        channel: &channel,
                        path,
                        md: &md,
                        user_agent: &user_agent,
                        wait,
                        compress,
                        wire,
                        timeout: req_timeout,
                        deadline,
                        cancel: &cancel_rx,
                        policy,
                        throttler: state.as_ref().and_then(|s| s.throttler.as_deref()),
                        throttle,
                    };
                    let result = Box::pin(upload_retry::execute_bidi(
                        prepared,
                        owned_labels,
                        &mut call_guard,
                        rx,
                        permit,
                    ))
                    .await;
                    // The stream reports the call that opened it.
                    return result.map(|response| {
                        response.map(|stream| stream.bind_telemetry(Some(call_guard), None))
                    });
                }
                drop(state);
                let mut attempt_guard = call_guard.start_attempt(1, &AttemptStart::FIRST, &md);
                let attempt_md = attempt_metadata(attempt_guard.as_ref(), &md);
                let queue_start = observer.as_ref().map(|_| tokio::time::Instant::now());
                let tap = channel
                    .local
                    .binlog
                    .as_ref()
                    .and_then(|binlog| binlog.start_call(path, crate::binlog::Logger::Client));
                let cancel_log = tap
                    .as_ref()
                    .map(|logger| cancel_rx.observe_unary_cancel(logger));
                let tap = meter_attempt(attempt_guard.as_ref(), tap.as_ref());
                let opened = match channel
                    .open_retrying(
                        cancel_rx.clone(),
                        req_timeout,
                        deadline,
                        wait,
                        path,
                        attempt_md,
                        compress,
                        &user_agent,
                        tap.as_ref(),
                    )
                    .await
                {
                    Ok(opened) => {
                        if let (Some(obs), Some(queue_start)) = (&observer, &queue_start) {
                            obs.on_queue_wait(&labels(), queue_start.elapsed());
                        }
                        place_attempt(&mut attempt_guard, &opened.load);
                        opened
                    }
                    Err(status) => {
                        if cancel_rx.is_cancelled() {
                            cancel_attempt(&mut attempt_guard, CancellationReason::CallerCancelled);
                            call_guard.cancel(CancellationReason::CallerCancelled);
                        } else if status.code() == Code::DeadlineExceeded {
                            cancel_attempt(
                                &mut attempt_guard,
                                CancellationReason::DeadlineExceeded,
                            );
                            call_guard.cancel(CancellationReason::DeadlineExceeded);
                        } else {
                            reject_attempt(
                                &mut attempt_guard,
                                RejectionReason::SetupFailed,
                                &status,
                            );
                            call_guard.reject(RejectionReason::SetupFailed, &status);
                        }
                        finish_attempt(&mut attempt_guard, &status);
                        return Err(status);
                    }
                };
                let crate::client::call::Opened {
                    mut load,
                    lease,
                    driver,
                    resp_fut,
                    mut send,
                    channelz_socket,
                } = opened;
                let budget = channel.local.byte_budget.clone();
                // The header wait polls this future several times. Channel,
                // the request metadata, and the user-agent are not read again
                // after the stream is open, so drop them before that wait.
                let interceptors = std::sync::Arc::clone(&channel.local.response_interceptors);
                drop(channel);
                drop(user_agent);
                drop(md);
                // A closed producer can still be blocked on HTTP/2 credit.
                // Only fully queued uploads can skip the independent writer.
                let mut rx = rx;
                let bidi_result = if let Some(items) = rx.drain_closed_channel() {
                    match write_closed_upload(
                        &mut send,
                        items,
                        wire,
                        &budget,
                        &tap,
                        channelz_socket,
                        CallSignals {
                            cancel: &cancel_rx,
                            deadline,
                        },
                    ) {
                        Ok(ClosedUpload::Sent | ClosedUpload::PeerFinished)
                            if deadline.is_none() =>
                        {
                            let ready =
                                wait_ready_bidi_http(resp_fut, send, cancel_rx.clone()).await;
                            finish_ready_bidi(ready, wire, tap.clone(), channelz_socket)
                        }
                        Ok(ClosedUpload::Sent | ClosedUpload::PeerFinished) => {
                            box_bidi_deadline(
                                resp_fut,
                                send,
                                cancel_rx.clone(),
                                wire,
                                tap.clone(),
                                deadline,
                                channelz_socket,
                            )
                            .await
                        }
                        Ok(ClosedUpload::Rest(rest)) => {
                            box_bidi_upload::<Req, Resp>(
                                resp_fut,
                                send,
                                BidiUpload::Encoded(rest),
                                cancel_rx.clone(),
                                wire,
                                tap.clone(),
                                deadline,
                                channelz_socket,
                            )
                            .await
                        }
                        Ok(ClosedUpload::TransportFailed { status, permit }) => {
                            Err(closed_upload_transport_failure(
                                resp_fut,
                                &mut send,
                                &cancel_rx,
                                deadline,
                                status,
                                permit,
                                tap.as_ref(),
                            ))
                        }
                        Err(status) => Err(status),
                    }
                } else {
                    box_bidi_upload(
                        resp_fut,
                        send,
                        BidiUpload::Messages { rx, budget },
                        cancel_rx.clone(),
                        wire,
                        tap.clone(),
                        deadline,
                        channelz_socket,
                    )
                    .await
                };
                load.observe_headers(&bidi_result);
                let response = match bidi_result {
                    Ok(resp) => resp,
                    Err(status) => {
                        charge_upload_failure(throttle.as_ref(), &status, &cancel_rx, deadline);
                        finish_upload_error(
                            &status,
                            &cancel_rx,
                            deadline,
                            &mut attempt_guard,
                            &mut call_guard,
                        );
                        return Err(status);
                    }
                };
                let response = response.with_static_path(path);
                let mut response = if interceptors.is_empty() {
                    response
                } else {
                    crate::interceptor::intercept_response_all(response, &interceptors)?
                };
                if let Some(throttle) = throttle {
                    response.get_mut().bind_retry_throttle(throttle);
                }
                Ok(pool::attach_conn(
                    response.map(|stream| stream.bind_cancel_log(cancel_log)),
                    lease,
                    driver,
                    Some(reset),
                    permit,
                    channelz_socket,
                    load,
                )
                .map(|stream| stream.bind_telemetry(Some(call_guard), attempt_guard)))
            }),
        );
        (tx, call)
    }
}

#[cfg(test)]
#[tokio::test]
async fn live_upload_reserves_for_a_full_queue_and_reuses_retry_items() -> Result<(), Status> {
    for depth in [1, 16, 64, 128] {
        let (tx, mut rx) = Streaming::channel(depth);
        let other = tx.clone();
        for _ in 0..depth {
            other.send(crate::hello::HelloRequest::new()).await?;
        }
        let expected = depth.min(OutBatch::BURST);
        let mut items = upload_batch(&rx, None);
        assert_eq!(items.capacity(), expected);

        assert_eq!(rx.try_recv_many(&mut items, OutBatch::BURST), expected);
        assert_eq!(items.capacity(), expected);

        let queued = items.as_ptr();
        let resumed = upload_batch(&rx, Some(&mut items));
        assert!(items.is_empty());
        assert_eq!(resumed.as_ptr(), queued);
        assert_eq!(resumed.len(), expected);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "transport unit tests")]
#[path = "streaming_closed_tests.rs"]
mod closed_upload_tests;
