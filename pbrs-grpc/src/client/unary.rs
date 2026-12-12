//! Unary call shape.

use super::call::{
    AttemptCommitment, UploadHead, cancel_attempt, finish_attempt, first_of,
    is_direct_cancellation, open, peer_rejection_with_metadata_from_head, poll_now,
    prefer_deadline, prefer_peer_rejection_with_trailer, reject_attempt, reset_send_on_cancel,
    response_commits, send_request_frame,
};
use super::retry::{
    HedgeUnary, PolicyDecision, PolicyRetryDispatch, RequestReplay, attempt_timed_out,
    local_deadline_exceeded, policy_retry_delay, retry_exhausted,
};
use crate::binlog::CallLogger;
use crate::codec::CodecMessage;
use crate::config::Wire;
use crate::limits::BytePermit;
use crate::request::{Call, Request, Response};
use crate::status::{Code, Status};
use crate::telemetry::{
    AttemptGuard, AttemptLabels, CallGuard, CallLabels, CallRole, CancellationReason,
    LifecycleObserver, RejectionReason,
};
use crate::timeout::{deadline_from, remaining_timeout};
use crate::transport::{Reason, SendStream, h2 as backend};
use crate::wire::{SegFrame, encode_msg, finish_unary};
use http::HeaderValue;
use std::time::Duration;

/// A unary failure retains whether response headers committed the attempt.
pub(crate) struct UnaryFailure {
    /// Error from the attempt.
    pub(crate) status: Status,
    /// Whether the response headers committed this attempt.
    pub(crate) response_committed: bool,
    /// Whether this hedged attempt yielded because a sibling already committed
    /// or terminated the hedge group.
    pub(crate) sibling_aborted: bool,
}

async fn wait_hedge_lost(hedge_attempt: Option<(&super::retry::HedgeCommit, u32)>) {
    match hedge_attempt {
        Some((commit, attempt)) => commit.wait_lost(attempt).await,
        None => std::future::pending().await,
    }
}

struct ResetSendOnDrop {
    inner: backend::SendStream,
    live: bool,
}

impl ResetSendOnDrop {
    const fn new(inner: backend::SendStream) -> Self {
        Self { inner, live: true }
    }

    const fn stream_mut(&mut self) -> &mut backend::SendStream {
        &mut self.inner
    }

    const fn disarm(&mut self) {
        self.live = false;
    }

    fn reset(&mut self) {
        if self.live {
            self.inner.send_reset(Reason::CANCEL);
            self.live = false;
        }
    }
}

impl Drop for ResetSendOnDrop {
    fn drop(&mut self) {
        if self.live {
            self.inner.send_reset(Reason::CANCEL);
        }
    }
}

// The peer rejection helper inspects transport-sourced errors without
// overriding cancellation or a deadline.
fn peer_rejection_allowed<T>(result: &Result<T, Status>, inspect_peer: bool) -> bool {
    inspect_peer
        && matches!(
            result,
            Err(status) if !is_direct_cancellation(status)
        )
}

// Preserve an already-available refusal under the same rule.
fn prefer_ready_refusal<T>(
    result: &mut Result<T, Status>,
    error: crate::transport::Error,
    inspect_peer: bool,
    rejection_trailer: &mut Option<(crate::metadata::Metadata, Status)>,
) {
    if error.reason() == Some(Reason::REFUSED_STREAM)
        && peer_rejection_allowed(result, inspect_peer)
    {
        *rejection_trailer = None;
        *result = Err(Status::from_h2_post_dispatch(error));
    }
}

impl UnaryFailure {
    fn uncommitted(status: Status) -> Self {
        Self {
            status,
            response_committed: false,
            sibling_aborted: false,
        }
    }

    fn sibling_aborted() -> Self {
        Self {
            status: Status::cancelled(),
            response_committed: false,
            sibling_aborted: true,
        }
    }
}

/// Run a unary attempt, retaining commitment information for retry decisions.
#[allow(
    clippy::too_many_arguments,
    reason = "thin commitment wrapper over run_unary_inner"
)]
pub(crate) async fn run_unary_frame<Resp>(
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
    previous_attempts: u32,
    policy_dispatch: Option<&mut PolicyRetryDispatch<'_>>,
    hedge: Option<&mut super::retry::HedgeAttempt<'_>>,
) -> Result<Response<Resp>, UnaryFailure>
where
    Resp: CodecMessage + Send,
{
    run_unary_inner(
        send_req,
        routing,
        path,
        md,
        timeout,
        deadline,
        compress,
        frame,
        cancel_rx,
        wire,
        user_agent,
        permit,
        tap,
        previous_attempts,
        policy_dispatch,
        hedge,
    )
    .await
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "one transport handle plus request, cancel, limits, scheme, hedge commit, and tap"
)]
async fn run_unary_inner<Resp>(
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
    previous_attempts: u32,
    policy_dispatch: Option<&mut PolicyRetryDispatch<'_>>,
    hedge: Option<&mut super::retry::HedgeAttempt<'_>>,
) -> Result<Response<Resp>, UnaryFailure>
where
    Resp: CodecMessage + Send,
{
    let hedge_attempt = hedge.as_ref().map(|h| (h.commit, h.number));
    if hedge_attempt.is_some_and(|(hc, attempt)| hc.has_lost(attempt)) {
        return Err(UnaryFailure::sibling_aborted());
    }
    let mut commitment = AttemptCommitment::Uncommitted;
    if let Some(tap) = tap {
        if hedge_attempt.is_some() {
            if let Some((_header, id)) = cancel_rx.begin_hedge_header() {
                tap.log_client_header_at(id, md, path, routing.authority().as_str(), timeout);
            }
        } else if let Some(_header) = cancel_rx.begin_unary_header() {
            tap.log_sequential_header(md, path, routing.authority().as_str(), timeout);
        }
    }
    let opened = tokio::select! {
        biased;
        () = wait_hedge_lost(hedge_attempt) => {
            return Err(UnaryFailure::sibling_aborted());
        }
        opened = open(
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
        ) => opened,
    };
    let (mut resp_fut, send_stream) = match opened {
        Ok(opened) => opened,
        // HEADERS never went out; the caller retains the encoded frame.
        Err(status) => {
            return Err(UnaryFailure::uncommitted(commitment.classify(status)));
        }
    };
    let mut send_stream = ResetSendOnDrop::new(send_stream);
    if hedge_attempt.is_some_and(|(hc, attempt)| hc.has_lost(attempt)) {
        send_stream.reset();
        return Err(UnaryFailure::sibling_aborted());
    }
    if let Some(dispatch) = policy_dispatch {
        dispatch.on_headers_opened();
    }
    commitment = AttemptCommitment::BodyStarted;
    let log_frame = tap
        .is_some_and(|tap| !tap.request_half_closed())
        .then(|| frame.clone());
    let mut received = UploadHead::default();
    let sent = tokio::select! {
        biased;
        () = wait_hedge_lost(hedge_attempt) => {
            drop(permit);
            send_stream.reset();
            return Err(UnaryFailure::sibling_aborted());
        }
        sent = send_request_frame(
            send_stream.stream_mut(),
            frame,
            wire.send_buffer,
            &cancel_rx,
            deadline,
            &mut resp_fut,
            &mut received,
        ) => sent,
    };
    drop(permit);
    if sent.is_ok() {
        if let (Some(tap), Some(log_frame)) = (tap, &log_frame) {
            // Unary sends with end-of-stream set: message and half-close together.
            if hedge_attempt.is_some() {
                tap.log_hedged_send(log_frame);
            } else {
                tap.log_written_frame(log_frame);
                tap.log_sequential_half_close();
            }
        }
    }
    // Logging's temporary owner must not retain a committed upload while
    // waiting for either a response or an upload-error rejection.
    drop(log_frame);
    let UploadHead {
        head: received,
        committed: cached_commitment,
        reset: upload_reset,
    } = received;
    if upload_reset {
        send_stream.disarm();
    }
    // A head first observed after any upload reset has lost reliable EOS
    // state. Preserve earlier snapshots, and otherwise commit conservatively.
    let cached_commitment = cached_commitment.or(upload_reset.then_some(true));
    if let Err(status) = sent {
        if hedge_attempt.is_some_and(|(hc, attempt)| hc.has_lost(attempt)) {
            send_stream.reset();
            return Err(UnaryFailure::sibling_aborted());
        }
        let mut response_committed = false;
        let mut rejection_trailer: Option<(crate::metadata::Metadata, Status)> = None;
        // The upload may have waited for flow credit while initial response
        // headers arrived. Preserve classification made before a reset.
        let mut response = std::pin::pin!(resp_fut);
        let mut ready = received.or_else(|| poll_now(response.as_mut()));
        let mut observed = ready.is_some();
        if let Some(Ok(head)) = &ready {
            response_committed = cached_commitment.unwrap_or_else(|| response_commits(head));
        }
        // A blocked upload can also return a peer's CANCELLED or
        // DEADLINE_EXCEEDED. A hedge still has to arbitrate that response.
        if is_direct_cancellation(&status) && !(hedge_attempt.is_some() && status.is_peer_error()) {
            reset_send_on_cancel(
                Some(send_stream.stream_mut()),
                &Err::<(), _>(status.clone()),
            );
            send_stream.disarm();
            return Err(UnaryFailure {
                status,
                response_committed,
                sibling_aborted: false,
            });
        }
        // Match the peer-rejection helper's eligibility without waiting for
        // a response after an unrelated local error.
        let inspect_peer = status.is_transport()
            || std::error::Error::source(&status)
                .is_some_and(|cause| cause.is::<crate::transport::Error>());
        let result = tokio::select! {
            biased;
            () = wait_hedge_lost(hedge_attempt) => {
                send_stream.reset();
                return Err(UnaryFailure::sibling_aborted());
            }
            result = first_of(
                prefer_peer_rejection_with_trailer(
                    async {
                        match ready.take() {
                            Some(result) => result,
                            None => {
                                let head = response.as_mut().await;
                                observed = true;
                                head
                            }
                        }
                    },
                    commitment.classify(status),
                    &mut response_committed,
                    cached_commitment,
                    &mut rejection_trailer,
                ),
                cancel_rx,
                deadline,
            ) => result,
        };
        // Poll around reset: a head can arrive after the first poll but
        // before the reset takes the transport lock.
        let mut peer_status: Option<(Status, Option<crate::metadata::Metadata>)> = None;
        if !observed {
            if let Some(head) = poll_now(response.as_mut()) {
                observed = true;
                match head {
                    Ok(head) => {
                        response_committed =
                            cached_commitment.unwrap_or_else(|| response_commits(&head));
                        if inspect_peer && (!upload_reset || head.status() != http::StatusCode::OK)
                        {
                            peer_status =
                                peer_rejection_with_metadata_from_head(&head, cached_commitment)
                                    .map(|(s, md)| (s, Some(md)));
                        }
                    }
                    Err(error)
                        if inspect_peer && error.reason() == Some(Reason::REFUSED_STREAM) =>
                    {
                        peer_status = Some((Status::from_h2_post_dispatch(error), None));
                    }
                    Err(_) => {}
                }
            }
        }
        // Prefer a fired deadline on the original race result before letting
        // newly observed peer evidence replace a local send error.
        let mut result = prefer_deadline(result, deadline);
        if matches!(&result, Err(s) if s.code() == Code::DeadlineExceeded) {
            rejection_trailer = None;
        }
        if peer_rejection_allowed(&result, inspect_peer) {
            if let Some((status, md)) = peer_status {
                rejection_trailer = md.map(|md| (md, status.clone()));
                result = Err(status);
            }
        }
        let mut post_reset_error = None;
        let mut post_reset_status = None;
        let reset = if !observed && result.is_err() {
            // Even a non-timeout local error needs a cutoff before retry.
            send_stream.reset();
            match poll_now(response.as_mut()) {
                Some(Ok(head)) => {
                    response_committed = true;
                    if inspect_peer && head.status() != http::StatusCode::OK {
                        post_reset_status =
                            peer_rejection_with_metadata_from_head(&head, Some(true));
                    }
                }
                Some(Err(error)) => post_reset_error = Some(error),
                None => {}
            }
            true
        } else if matches!(
            &result,
            Err(status) if matches!(status.code(), Code::Cancelled | Code::DeadlineExceeded)
        ) {
            reset_send_on_cancel(Some(send_stream.stream_mut()), &result);
            send_stream.disarm();
            true
        } else {
            false
        };
        // Reset can block on the transport lock until after the deadline.
        let mut result = prefer_deadline(result, deadline);
        if matches!(&result, Err(s) if s.code() == Code::DeadlineExceeded) {
            rejection_trailer = None;
        }
        if peer_rejection_allowed(&result, inspect_peer) {
            if let Some((status, md)) = post_reset_status {
                rejection_trailer = Some((md, status.clone()));
                result = Err(status);
                result = prefer_deadline(result, deadline);
                if matches!(&result, Err(s) if s.code() == Code::DeadlineExceeded) {
                    rejection_trailer = None;
                }
            }
        }
        if let Some(error) = post_reset_error {
            prefer_ready_refusal(&mut result, error, inspect_peer, &mut rejection_trailer);
            result = prefer_deadline(result, deadline);
            if matches!(&result, Err(s) if s.code() == Code::DeadlineExceeded) {
                rejection_trailer = None;
            }
        }
        if !reset {
            // A previously UNAVAILABLE result may now be a deadline.
            reset_send_on_cancel(Some(send_stream.stream_mut()), &result);
        }
        if let Some((hc, attempt)) = hedge_attempt {
            if response_committed {
                if !hc.try_commit(attempt) {
                    if !reset && !upload_reset {
                        send_stream.reset();
                    }
                    return Err(UnaryFailure::sibling_aborted());
                }
            } else if hc.has_lost(attempt) {
                if !reset && !upload_reset {
                    send_stream.reset();
                }
                return Err(UnaryFailure::sibling_aborted());
            }
        }
        send_stream.disarm();
        if let (Some(tap), Err(status)) = (tap, &result) {
            if let Some(h) = hedge.filter(|_| status.is_peer_error()) {
                // A rejection can come directly from the blocked send or from
                // the response head queued alongside a transport error.
                if response_committed {
                    tap.log_trailer_from(status.metadata(), status, || {
                        send_stream.stream_mut().tcp_peer()
                    });
                } else {
                    h.trailer_peer = send_stream.stream_mut().tcp_peer();
                }
            } else if let Some((md, peer_status)) = &rejection_trailer {
                if !is_direct_cancellation(status) && status.code() == peer_status.code() {
                    tap.log_trailer_from(md, status, || send_stream.stream_mut().tcp_peer());
                }
            }
        }
        return result.map_err(|status| UnaryFailure {
            status,
            response_committed,
            sibling_aborted: false,
        });
    }
    let mut response_committed = false;
    let mut response = std::pin::pin!(resp_fut);
    let mut ready = received;
    let mut observed = ready.is_some();
    if let Some(Ok(head)) = &ready {
        response_committed = cached_commitment.unwrap_or_else(|| response_commits(head));
    }
    let result = first_of(
        async {
            let head_res = match ready.take() {
                Some(head) => head,
                None => tokio::select! {
                    biased;
                    () = wait_hedge_lost(hedge_attempt) => {
                        send_stream.reset();
                        return Err(Status::cancelled());
                    }
                    head = response.as_mut() => {
                        observed = true;
                        head
                    }
                },
            };
            let response = match head_res {
                Ok(response) => response,
                Err(error) => {
                    if hedge_attempt.is_some_and(|(hc, attempt)| hc.has_lost(attempt)) {
                        send_stream.disarm();
                        return Err(Status::cancelled());
                    }
                    return Err(commitment.classify_h2(error));
                }
            };
            // A valid trailers-only application failure remains eligible.
            // Headers followed by a body or trailers commit the response,
            // including a subsequent transport reset or attempt timeout.
            response_committed = cached_commitment.unwrap_or_else(|| response_commits(&response));
            if let Some((hc, attempt)) = hedge_attempt {
                if response_committed {
                    if !hc.try_commit(attempt) {
                        send_stream.reset();
                        return Err(Status::cancelled());
                    }
                } else if hc.has_lost(attempt) {
                    send_stream.disarm();
                    return Err(Status::cancelled());
                }
            }
            commitment = AttemptCommitment::ResponseCommitted;
            // Only the coordinator can select an uncommitted hedge rejection.
            let tap = if let Some(h) = hedge.filter(|_| !response_committed) {
                if tap.is_some() {
                    h.trailer_peer = response.body().tcp_peer();
                }
                None
            } else {
                tap
            };
            finish_unary::<Resp>(response, wire.limits, wire.accept_gzip, tap)
                .await
                .map_err(|e| commitment.classify(e))
        },
        cancel_rx,
        deadline,
    )
    .await;
    if hedge_attempt.is_some_and(|(hc, attempt)| hc.has_lost(attempt) && !hc.did_commit(attempt)) {
        send_stream.reset();
        return Err(UnaryFailure::sibling_aborted());
    }
    if !observed {
        if let Some(head) = poll_now(response.as_mut()) {
            observed = true;
            if let Ok(head) = head {
                response_committed = cached_commitment.unwrap_or_else(|| response_commits(&head));
            }
        }
    }
    let result = prefer_deadline(result, deadline);
    let reset = if !observed && result.is_err() {
        send_stream.reset();
        if let Some(Ok(_)) = poll_now(response.as_mut()) {
            response_committed = true;
        }
        true
    } else if matches!(
        &result,
        Err(status) if matches!(status.code(), Code::Cancelled | Code::DeadlineExceeded)
    ) {
        reset_send_on_cancel(Some(send_stream.stream_mut()), &result);
        send_stream.disarm();
        true
    } else {
        false
    };
    let result = prefer_deadline(result, deadline);
    if !reset {
        reset_send_on_cancel(Some(send_stream.stream_mut()), &result);
    }
    send_stream.disarm();
    result.map_err(|status| UnaryFailure {
        status,
        response_committed,
        sibling_aborted: false,
    })
}

impl super::Channel {
    /// Issue a unary RPC: one request message, one response message.
    ///
    /// `path` is the full gRPC path, `/<package>.<Service>/<Method>`.
    /// A hand-written [`crate::Service`] is first-class on this path;
    /// generated clients call this for you.
    ///
    /// Dropping the [`Call`] without awaiting resets the stream. A
    /// [`crate::CallHandle`] taken before await still cancels it.
    /// OK-path custom trailers land on [`crate::Response::trailers`]; a `-bin`
    /// trailer must not appear as a header, including over TLS, mTLS, Unix,
    /// and [`Self::from_io`].
    /// [`Self::max_encoding_message_size`] / [`Self::max_decoding_message_size`]
    /// fail this path as [`Code::ResourceExhausted`], including over TLS, mTLS,
    /// Unix, and [`Self::from_io`]. Distinct from generated client wrappers.
    ///
    /// ```no_run
    /// # use pbrs_grpc::{Channel, HelloReply, HelloRequest, Request};
    /// # async fn run(channel: Channel) -> Result<(), pbrs_grpc::Status> {
    /// let mut req = HelloRequest::new();
    /// req.set_name("world");
    /// let reply: HelloReply = channel
    ///     .unary("/helloworld.Greeter/SayHello", Request::new(req))
    ///     .await?
    ///     .into_inner();
    /// # let _ = reply;
    /// # Ok(())
    /// # }
    /// ```
    pub fn unary<Req, Resp>(
        &self,
        path: &'static str,
        mut req: Request<Req>,
    ) -> Call<Response<Resp>>
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send + 'static,
    {
        let state = self.local.service_config.get();
        let prepared = self.prepare_outbound(path, &mut req, state.as_deref());
        let cancel = crate::rpc_cancel::RpcCancel::new_unary(self.local.binlog.is_some());
        let cancel_rx = cancel.clone();
        let channel = self.clone();
        let wire = self.wire_for(path, state.as_deref());
        let observer = self.local.observer.clone();
        // Destructure before the async block so the envelope is not stored
        // in the future; only the parts cross awaits.
        let wait = req.wait_for_ready();
        let req_timeout = req.timeout();
        // Field moves, not `into_parts`: passing the envelope by value copies it.
        let msg = req.message;
        let md = req.metadata;
        let compress = req.compress.unwrap_or(false);
        let ua = req.user_agent;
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
                let owned_labels = observer.as_ref().map(|_| Box::new(labels().to_owned()));
                let mut call_guard = CallGuard::new(
                    observer.clone(),
                    owned_labels.clone(),
                    call_start,
                    channel.inner.channelz.entry(),
                );

                if let Err(status) = prepared {
                    call_guard.reject(RejectionReason::ClientInterceptor, &status);
                    return Err(status);
                }
                let deadline = deadline_from(req_timeout);
                let _ = match remaining_timeout(deadline) {
                    Ok(t) => t,
                    Err(status) => {
                        call_guard.cancel(CancellationReason::DeadlineExceeded);
                        return Err(status);
                    }
                };
                // Encode before opening so an oversize message never occupies a
                // stream slot, and a transparent retry does not re-serialize.
                let frame = match encode_msg(
                    &msg,
                    compress.then_some(wire.send_codec),
                    wire.limits,
                    wire.gzip_level,
                ) {
                    Ok(f) => f,
                    Err(status) => {
                        call_guard.reject(RejectionReason::MessageEncode, &status);
                        return Err(status);
                    }
                };
                // The original message is no longer needed after encoding.
                drop(msg);
                let ua = ua.unwrap_or_else(|| channel.local.user_agent.clone());
                let _permit = match channel.take_rpc_slot() {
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
                let _cancel_log = tap
                    .as_ref()
                    .map(|logger| cancel_rx.observe_unary_cancel(logger));
                let state = channel.local.service_config.get();
                let method = Self::method_entry(state.as_deref(), path);
                let retry_policy = method.and_then(|m| m.retry_policy.as_ref());
                let throttler = state.as_ref().and_then(|s| s.throttler.as_deref());
                if let Some(policy) = method.and_then(|m| m.hedging_policy.clone()) {
                    let hedge_throttle = state
                        .as_ref()
                        .and_then(|state| state.throttler.as_ref())
                        .map(|bucket| {
                            crate::service_config::CallRetryThrottle::new(
                                bucket,
                                Some(&policy.non_fatal_status_codes),
                            )
                        });
                    return channel
                        .execute_hedged(
                            HedgeUnary {
                                path,
                                md,
                                req_timeout,
                                deadline,
                                wait,
                                compress,
                                frame,
                                cancel_rx,
                                wire,
                                ua,
                                policy,
                                call_guard,
                                owned_labels,
                                observer,
                                permit: _permit,
                                binlog: tap,
                            },
                            hedge_throttle,
                        )
                        .await;
                }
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
                loop {
                    let _ = match remaining_timeout(deadline) {
                        Ok(t) => t,
                        Err(status) => {
                            call_guard.cancel(CancellationReason::DeadlineExceeded);
                            channel.local.retry_stats.record_committed(false);
                            return Err(status);
                        }
                    };
                    if let Some(obs) = &observer {
                        obs.on_attempt_start(&AttemptLabels::new(labels(), attempt_idx));
                    }
                    // The attempt guard has no effects without an observer,
                    // so it (and its start clock) only exists then.
                    let mut attempt_guard = observer.as_ref().map(|_| {
                        AttemptGuard::new(
                            observer.clone(),
                            owned_labels.clone(),
                            attempt_idx,
                            std::time::Instant::now(),
                        )
                    });
                    let queue_start = observer.as_ref().map(|_| tokio::time::Instant::now());
                    let live = match channel.grab(&cancel_rx, deadline, wait, Some(&md)).await {
                        Ok(live) => {
                            if let (Some(obs), Some(queue_start)) = (&observer, &queue_start) {
                                obs.on_queue_wait(&labels(), queue_start.elapsed());
                            }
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
                    let (slot, r#gen, route) = (live.slot, live.r#gen, live.route);
                    let live_socket = live.channelz_socket;
                    let _load = live.load;
                    // A48 least-request: RAII in-flight count for this
                    // attempt; drops (releasing) on every exit path.
                    let _lr = super::pool::track_least_request(route.resolved()).await;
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
                    let attempt_deadline = retry_policy
                        .and_then(|policy| policy.per_attempt_recv_timeout)
                        .and_then(|budget| deadline_from(Some(budget)))
                        .map(|capped| deadline.map_or(capped, |overall| overall.min(capped)))
                        .or(deadline);
                    // Channelz: the attempt's stream starts here (past
                    // setup rejects, so every start pairs with an end
                    // below or a transparent retry).
                    if let Some(socket) = live_socket {
                        crate::channelz::Registry::global().note_stream_started(socket, true);
                    }
                    let routing = channel.local.for_attempt(route.balanced());
                    let result = run_unary_frame(
                        live.send,
                        &routing,
                        path,
                        &md,
                        req_timeout,
                        attempt_deadline,
                        compress,
                        replay.next_attempt(),
                        cancel_rx.clone(),
                        wire,
                        ua.clone(),
                        byte_permit,
                        tap.as_ref(),
                        policy_attempts - 1,
                        policy_dispatch.as_mut(),
                        None,
                    )
                    .await;
                    // This HTTP/2 attempt has ended. Backoff retains the
                    // encoded frame and RPC admission, not connection load.
                    drop(_load);
                    drop(_lr);
                    drop(live.lease);
                    drop(live.driver);
                    match result {
                        Err(UnaryFailure {
                            status,
                            response_committed: false,
                            ..
                        }) if !retried
                            && replay.allowed()
                            && status.is_transparent_retryable()
                            && channel.inner.endpoint.can_redial() =>
                        {
                            finish_attempt(&mut attempt_guard, &status);
                            // The peer proved non-processing; replay the retained frame.
                            retried = true;
                            channel.local.retry_stats.record_transparent_retry();
                            if let Some(socket) = live_socket {
                                crate::channelz::Registry::global().note_stream_end(socket, false);
                            }
                            channel
                                .inner
                                .discard_conn(slot, r#gen, route.resolved())
                                .await;
                            attempt_idx += 1;
                        }
                        result => {
                            // Handle success or a failure that cannot use
                            // the one transparent retry.
                            let (result, response_committed): (
                                Result<Response<Resp>, Status>,
                                bool,
                            ) = match result {
                                Ok(response) => (Ok(response), false),
                                Err(failure) => (Err(failure.status), failure.response_committed),
                            };
                            // Channelz: the attempt's stream ends here. A
                            // completed unary claims one message each way;
                            // failed attempts claim none (the write may
                            // never have happened).
                            if let Some(socket) = live_socket {
                                let global = crate::channelz::Registry::global();
                                global.note_stream_end(socket, result.is_ok());
                                if result.is_ok() {
                                    global.note_messages(socket, true, 1);
                                    global.note_messages(socket, false, 1);
                                }
                            }
                            // A58 per-call ORCA: every attempt's trailers
                            // feed weights, including failed attempts.
                            let trailers = match &result {
                                Ok(response) => response.trailers(),
                                Err(status) => status.metadata(),
                            };
                            super::pool::ingest_orca_report(route.resolved(), trailers).await;
                            // A50 outlier detection: every attempt's
                            // outcome feeds the detectors.
                            match &result {
                                Ok(_) => {
                                    super::pool::ingest_call_status(route.resolved(), &Status::ok())
                                }
                                Err(status) => {
                                    super::pool::ingest_call_status(route.resolved(), status)
                                }
                            }
                            if let Err(status) = &result {
                                let cancelled = cancel_rx.is_cancelled()
                                    || remaining_timeout(deadline).is_err();
                                let per_attempt_timeout = !cancelled
                                    && attempt_timed_out(status, attempt_deadline, deadline);
                                let decision = if response_committed {
                                    PolicyDecision::Declined
                                } else {
                                    policy_retry_delay(
                                        throttler,
                                        retry_policy,
                                        status,
                                        replay.policy_attempt(policy_attempts),
                                        &mut backoff_index,
                                        per_attempt_timeout,
                                        cancelled,
                                    )
                                    .await
                                };
                                if let Some(log) = retry_log {
                                    let retrying =
                                        matches!(decision, PolicyDecision::Proceed { .. });
                                    log.resolve_retry_trailer((!retrying).then_some(status));
                                }
                                match decision {
                                    PolicyDecision::Proceed {
                                        delay,
                                        via_pushback,
                                    } => {
                                        if status.is_transport() {
                                            channel
                                                .inner
                                                .discard_conn(slot, r#gen, route.resolved())
                                                .await;
                                        }
                                        finish_attempt(&mut attempt_guard, status);
                                        let slept = first_of(
                                            async {
                                                tokio::time::sleep(delay).await;
                                                Ok::<(), Status>(())
                                            },
                                            cancel_rx.clone(),
                                            deadline,
                                        )
                                        .await;
                                        if let Err(sleep_status) = slept {
                                            if cancel_rx.is_cancelled() {
                                                call_guard
                                                    .cancel(CancellationReason::CallerCancelled);
                                            } else {
                                                call_guard
                                                    .cancel(CancellationReason::DeadlineExceeded);
                                            }
                                            channel.local.retry_stats.record_committed(false);
                                            call_guard.finish(&sleep_status);
                                            return Err(sleep_status);
                                        }
                                        if let Some(dispatch) = policy_dispatch.as_mut() {
                                            dispatch.arm(via_pushback, per_attempt_timeout);
                                        }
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
                                                status,
                                                policy_attempts,
                                                per_attempt_timeout,
                                                cancelled,
                                            )
                                        {
                                            channel.local.retry_stats.record_exhausted();
                                        }
                                    }
                                }
                            }
                            if let Err(status) = &result {
                                if status.is_transport() {
                                    channel
                                        .inner
                                        .discard_conn(slot, r#gen, route.resolved())
                                        .await;
                                }
                            }
                            let final_result: Result<Response<Resp>, Status> = result
                                .and_then(|response| channel.apply_response_hooks(path, response));
                            match &final_result {
                                Ok(_) => {
                                    if let Some(obs) = &observer {
                                        obs.on_bytes_received(&labels(), 0);
                                    }
                                    if let Some(bucket) = throttler {
                                        bucket.on_success().await;
                                    }
                                    finish_attempt(&mut attempt_guard, &Status::ok());
                                    call_guard.finish(&Status::ok());
                                }
                                Err(status) => {
                                    if cancel_rx.is_cancelled() {
                                        cancel_attempt(
                                            &mut attempt_guard,
                                            CancellationReason::CallerCancelled,
                                        );
                                        call_guard.cancel(CancellationReason::CallerCancelled);
                                    } else if local_deadline_exceeded(status) {
                                        cancel_attempt(
                                            &mut attempt_guard,
                                            CancellationReason::DeadlineExceeded,
                                        );
                                        call_guard.cancel(CancellationReason::DeadlineExceeded);
                                    }
                                    finish_attempt(&mut attempt_guard, status);
                                    call_guard.finish(status);
                                }
                            }
                            channel
                                .local
                                .retry_stats
                                .record_committed(final_result.is_ok());
                            return final_result;
                        }
                    }
                }
            }),
        )
    }
}
