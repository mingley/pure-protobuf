//! Per-call machinery: attempts, commitment, and send/open races.

use super::channel::RequestRouting;
use super::pool::{ChannelInner, LiveConn};
use crate::request::{Request, Response};
use crate::rt::{Runtime, TokioRuntime};
use crate::status::{Code, Status, TransportEvidence};
use crate::telemetry::LifecycleObserver;
use crate::timeout::remaining_timeout;
use crate::transport::{
    Error as TransportError, Reason, RecvStream, SendRequest, SendStream, h2 as backend,
};
use crate::wire::frame_reader::status_from_http_error;
use crate::wire::{ImmediateSend, SegFrame, send_frame, send_frame_if_ready, status_from};
use futures_util::future::Either;
use http::HeaderValue;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, watch};

/// Tracks commitment state of an RPC attempt according to gRFC A6.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum AttemptCommitment {
    /// Request HEADERS have not been sent (or stream open failed).
    Uncommitted,
    /// Request DATA transmission has started or completed.
    BodyStarted,
    /// Initial response HEADERS have been received; attempt is committed to response.
    ResponseCommitted,
}

impl AttemptCommitment {
    pub(crate) fn classify(self, status: Status) -> Status {
        match self {
            Self::Uncommitted => status,
            Self::BodyStarted | Self::ResponseCommitted => {
                if let Some(ev) = status.transport_evidence() {
                    if !ev.is_transparent_retryable() {
                        let mut s = status;
                        s.mark_transport(TransportEvidence::AmbiguousLoss);
                        return s;
                    }
                }
                status
            }
        }
    }

    pub(crate) fn classify_h2(self, err: TransportError) -> Status {
        match self {
            Self::Uncommitted => Status::from_h2_pre_headers(err),
            Self::BodyStarted | Self::ResponseCommitted => Status::from_h2_post_dispatch(err),
        }
    }
}

#[cfg(test)]
pub(crate) async fn prefer_peer_rejection_after_send<T>(
    response: impl std::future::Future<Output = ResponseHead>,
    send_error: Status,
) -> Result<T, Status> {
    prefer_peer_rejection_with_commitment(response, send_error, &mut false, None).await
}

fn initial_grpc_code(response: &http::Response<backend::RecvStream>) -> Option<i32> {
    response
        .headers()
        .get(crate::wire::headers::GRPC_STATUS)?
        .to_str()
        .ok()?
        .parse()
        .ok()
}

pub(crate) fn response_commits(response: &http::Response<backend::RecvStream>) -> bool {
    // Only a valid trailers-only rejection can permit a retry. Ordinary
    // response headers have no status, so avoid taking the stream lock.
    !(response.status() == http::StatusCode::OK
        && matches!(initial_grpc_code(response), Some(1..=16))
        && response.body().is_end_stream())
}

/// A local cancellation/deadline cannot be replaced by peer evidence.
/// Transport-sourced CANCEL may instead have raced a queued response head.
pub(crate) fn is_direct_cancellation(status: &Status) -> bool {
    matches!(status.code(), Code::Cancelled | Code::DeadlineExceeded)
        && !status.is_transport()
        && !std::error::Error::source(status).is_some_and(|cause| cause.is::<TransportError>())
}

/// Parse a peer rejection and its binary-log trailer metadata without waiting
/// for an unfinished request upload. A non-200 response is still committed,
/// even when its status is retryable.
pub(crate) fn peer_rejection_with_metadata_from_head(
    response: &http::Response<backend::RecvStream>,
    cached_commitment: Option<bool>,
) -> Option<(Status, crate::metadata::Metadata)> {
    if response.status() != http::StatusCode::OK {
        let status = status_from_http_error(response.status(), response.headers());
        // An incomplete upload can never become successful from response
        // headers alone. Keep waiting or preserve the send error for OK.
        if status.code() != Code::Ok {
            let md = status.metadata().clone();
            return Some((status, md));
        }
        return None;
    }
    if initial_grpc_code(response).is_some_and(|code| code != 0)
        && (cached_commitment == Some(false) || response.body().is_end_stream())
    {
        let status = status_from(response.headers(), None);
        let md = crate::metadata::Metadata::from_owned_headers(response.headers().clone());
        Some((status, md))
    } else {
        None
    }
}

/// Parse a peer rejection without waiting for an unfinished request upload.
/// A non-200 response is still committed, even when its status is retryable.
pub(crate) fn peer_rejection_from_head(
    response: &http::Response<backend::RecvStream>,
    cached_commitment: Option<bool>,
) -> Option<Status> {
    peer_rejection_with_metadata_from_head(response, cached_commitment).map(|(status, _)| status)
}

#[cfg(test)]
pub(crate) async fn prefer_peer_rejection_with_commitment<T>(
    response: impl std::future::Future<
        Output = Result<http::Response<backend::RecvStream>, TransportError>,
    >,
    send_error: Status,
    response_committed: &mut bool,
    cached_commitment: Option<bool>,
) -> Result<T, Status> {
    prefer_peer_rejection_with_trailer(
        response,
        send_error,
        response_committed,
        cached_commitment,
        &mut None,
    )
    .await
}

pub(crate) async fn prefer_peer_rejection_with_trailer<T>(
    response: impl std::future::Future<
        Output = Result<http::Response<backend::RecvStream>, TransportError>,
    >,
    send_error: Status,
    response_committed: &mut bool,
    cached_commitment: Option<bool>,
    rejection_trailer: &mut Option<(crate::metadata::Metadata, Status)>,
) -> Result<T, Status> {
    let response = if send_error.is_transport() {
        Some(response.await)
    } else if std::error::Error::source(&send_error)
        .is_some_and(|cause| cause.is::<TransportError>())
    {
        // A peer rejection can retire the send stream before send_data runs.
        // The resulting InactiveStreamId is a backend user error, without
        // transport retry evidence. Inspect queued headers, but never wait
        // for a response after a local send error.
        tokio::pin!(response);
        poll_now(response.as_mut())
    } else {
        None
    };
    if let Some(response) = response {
        match response {
            Ok(response) => {
                *response_committed =
                    cached_commitment.unwrap_or_else(|| response_commits(&response));
                // Never turn an incomplete upload into OK.
                if let Some((status, md)) =
                    peer_rejection_with_metadata_from_head(&response, cached_commitment)
                {
                    *rejection_trailer = Some((md, status.clone()));
                    return Err(status);
                }
            }
            // A stream reset can close the send half before its explicit refusal
            // reaches the response future. Only REFUSED_STREAM proves no execution.
            Err(error) if error.reason() == Some(Reason::REFUSED_STREAM) => {
                *rejection_trailer = None;
                return Err(Status::from_h2_post_dispatch(error));
            }
            Err(_) => {}
        }
    }
    Err(send_error)
}

pub(crate) type ResponseHead = Result<http::Response<backend::RecvStream>, TransportError>;

/// Response evidence observed while sending one request frame.
#[derive(Default)]
pub(crate) struct UploadHead {
    pub(crate) head: Option<ResponseHead>,
    /// Classification saved before any reset can change the body's EOS state.
    pub(crate) committed: Option<bool>,
    /// A reset was sent; a later-discovered head must count as committed.
    pub(crate) reset: bool,
}

impl UploadHead {
    fn capture(&mut self, head: ResponseHead) {
        self.committed = head
            .as_ref()
            .ok()
            .map(|response| self.reset || response_commits(response));
        self.head = Some(head);
    }
}

pub(crate) fn send_request_frame(
    send: &mut backend::SendStream,
    frame: SegFrame,
    send_buffer: usize,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    response: &mut backend::ResponseFuture,
    received: &mut UploadHead,
) -> impl std::future::Future<Output = Result<(), Status>> {
    send_request_frame_in::<TokioRuntime>(
        send,
        frame,
        send_buffer,
        cancel_rx,
        deadline,
        response,
        received,
    )
}

/// [`send_request_frame`] on runtime `R`; production callers use Tokio.
/// Poll `fut` once without arming cancellation. Callers fall back to
/// [`first_of_in`] on `None`, so the race (and its waiter registration)
/// is paid only when the operation actually waits.
pub(crate) fn poll_now<F: std::future::Future>(fut: Pin<&mut F>) -> Option<F::Output> {
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    match fut.poll(&mut cx) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

// Observe a queued head before resetting a failed upload. Do not poll a
// response future twice once it has returned Ready.
fn capture_ready_response(response: &mut backend::ResponseFuture, received: &mut UploadHead) {
    if received.head.is_none() {
        if let Some(head) = poll_now(Pin::new(response)) {
            received.capture(head);
        }
    }
}

/// `true` when a cancel watch has been set.
///
/// An unchanged version is still the initial `false`, so the steady path is
/// one atomic load. The value lock runs only after a send or a dropped sender.
#[inline]
pub(crate) fn cancel_requested(rx: &crate::rpc_cancel::RpcCancel) -> bool {
    rx.is_cancelled()
}

/// Check signals between user callbacks that can run in one poll.
pub(super) struct CallSignals<'a> {
    pub(super) cancel: &'a crate::rpc_cancel::RpcCancel,
    pub(super) deadline: Option<tokio::time::Instant>,
}

impl CallSignals<'_> {
    #[inline]
    pub(super) fn check(&self) -> Result<(), Status> {
        remaining_timeout(self.deadline)?;
        if cancel_requested(self.cancel) {
            return Err(Status::cancelled());
        }
        Ok(())
    }

    /// Encode once before taking a slot. A retry can reuse this frame.
    pub(super) fn encode_request<T: crate::codec::CodecMessage>(
        &self,
        channel: &super::Channel,
        path: &'static str,
        msg: &T,
        compress: bool,
        wire: crate::config::Wire,
        guard: &mut crate::telemetry::CallGuard,
    ) -> Result<SegFrame, Status> {
        use crate::telemetry::{CancellationReason, RejectionReason};

        // The codec can return the same status as the timer or caller.
        // Only a failed signal check should count as cancellation.
        let mut stopped = false;
        let mut check = || self.check().inspect_err(|_| stopped = true);
        let result = (|| {
            check()?;
            let frame = crate::wire::encode::encode_msg_checked(
                msg,
                compress.then_some(wire.send_codec),
                wire.limits,
                wire.gzip_level,
                &mut check,
            )?;
            check()?;
            Ok(frame)
        })();
        if let Err(status) = &result {
            if !stopped {
                guard.reject(RejectionReason::MessageEncode, status);
                return result;
            }
            if status.code() == Code::Cancelled {
                // A pre-dispatch cancellation still owns one binary log event.
                if let Some(tap) = channel
                    .local
                    .binlog
                    .as_ref()
                    .and_then(|b| b.start_call(path, crate::binlog::Logger::Client))
                {
                    self.cancel.observe_unary_cancel(&tap);
                }
                guard.cancel(CancellationReason::CallerCancelled);
            } else {
                guard.cancel(CancellationReason::DeadlineExceeded);
            }
            guard.finish(status);
        }
        result
    }
}

pub(crate) async fn send_request_frame_in<R: Runtime>(
    send: &mut backend::SendStream,
    frame: SegFrame,
    send_buffer: usize,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    response: &mut backend::ResponseFuture,
    received: &mut UploadHead,
) -> Result<(), Status> {
    // Optimistic: a send with capacity completes without arming the race.
    // The pre-checks mirror `first_of_in`'s biased order (cancel, then
    // deadline) so an already-fired signal still wins, with the same reset.
    if cancel_requested(cancel_rx) {
        reset_request_send(send, response, received);
        return Err(Status::cancelled());
    }
    if remaining_timeout(deadline).is_err() {
        reset_request_send(send, response, received);
        return Err(Status::deadline_exceeded());
    }
    let frame = match send_frame_if_ready(send, frame, true, send_buffer) {
        ImmediateSend::Done(result) => {
            return finish_request_send::<R>(send, result, deadline, response, received);
        }
        ImmediateSend::Blocked(frame) => frame,
    };
    let raced = {
        let send_fut = send_frame(send, frame, true, send_buffer);
        tokio::pin!(send_fut);
        match poll_now(send_fut.as_mut()) {
            Some(result) => result,
            None => {
                let upload = poll_fn(|cx| {
                    if let Poll::Ready(sent) = send_fut.as_mut().poll(cx) {
                        return Poll::Ready(sent);
                    }
                    let head = received
                        .head
                        .is_none()
                        .then(|| Pin::new(&mut *response).poll(cx));
                    if let Some(Poll::Ready(head)) = head {
                        // A server can reject without granting upload credit
                        // or resetting the request half. Only a valid error
                        // ends an incomplete upload; ordinary response
                        // headers are saved while the send keeps waiting.
                        received.capture(head);
                        let rejection = match (&received.head, received.committed) {
                            (Some(Ok(head)), Some(false)) => {
                                Some(status_from(head.headers(), None))
                            }
                            (Some(Ok(head)), _) if head.status() != http::StatusCode::OK => {
                                peer_rejection_from_head(head, received.committed)
                            }
                            _ => None,
                        };
                        if let Some(status) = rejection {
                            return Poll::Ready(Err(status));
                        }
                    }
                    Poll::Pending
                });
                first_of_in::<R, _>(upload, cancel_rx, deadline).await
            }
        }
    };
    finish_request_send::<R>(send, raced, deadline, response, received)
}

// Probe on either side of the reset lock: HEADERS queued between the two
// probes must also prevent replay. A head found only after reset is treated
// as committed because reset may have erased its END_STREAM state.
fn reset_request_send(
    send: &mut backend::SendStream,
    response: &mut backend::ResponseFuture,
    received: &mut UploadHead,
) {
    capture_ready_response(response, received);
    send.send_reset(Reason::CANCEL);
    received.reset = true;
    capture_ready_response(response, received);
}

/// Apply the deadline preference and reset the send half on cancel.
fn finish_request_send<R: Runtime>(
    send: &mut backend::SendStream,
    raced: Result<(), Status>,
    deadline: Option<tokio::time::Instant>,
    response: &mut backend::ResponseFuture,
    received: &mut UploadHead,
) -> Result<(), Status> {
    let result = if deadline.is_none() {
        raced
    } else {
        prefer_deadline_in::<R, _>(raced, deadline)
    };
    if result.is_err() {
        capture_ready_response(response, received);
    }
    if matches!(
        &result,
        Err(status) if matches!(status.code(), Code::Cancelled | Code::DeadlineExceeded)
    ) {
        reset_request_send(send, response, received);
    }
    result
}

/// [`open_in`] for a request whose encoded frame the caller retains. It can
/// be replayed, so it may queue on the connection ahead of a free slot.
#[allow(
    clippy::too_many_arguments,
    reason = "one HTTP/2 stream open plus headers, timeout, encoding, and scheme"
)]
pub(crate) fn open(
    send_req: backend::SendRequest,
    routing: &impl RequestRouting,
    path: &'static str,
    md: &crate::metadata::Metadata,
    timeout: Option<Duration>,
    deadline: Option<tokio::time::Instant>,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
    send_codec: Option<crate::compression::CompressionAlgorithm>,
    accept_gzip: bool,
    user_agent: &HeaderValue,
    previous_attempts: u32,
) -> impl std::future::Future<Output = Result<(backend::ResponseFuture, backend::SendStream), Status>>
{
    open_in::<TokioRuntime>(
        send_req,
        routing,
        path,
        md,
        timeout,
        deadline,
        cancel_rx,
        send_codec,
        accept_gzip,
        user_agent,
        previous_attempts,
        true,
    )
}

/// [`open`] on runtime `R`; production callers use Tokio.
#[allow(
    clippy::too_many_arguments,
    reason = "one HTTP/2 stream open plus headers, timeout, encoding, and scheme"
)]
pub(crate) async fn open_in<R: Runtime>(
    mut send_req: backend::SendRequest,
    routing: &impl RequestRouting,
    path: &'static str,
    md: &crate::metadata::Metadata,
    timeout: Option<Duration>,
    deadline: Option<tokio::time::Instant>,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
    send_codec: Option<crate::compression::CompressionAlgorithm>,
    accept_gzip: bool,
    user_agent: &HeaderValue,
    previous_attempts: u32,
    replayable: bool,
) -> Result<(backend::ResponseFuture, backend::SendStream), Status> {
    let scheme = routing.request_scheme()?;
    if timeout.is_some_and(|d| d.is_zero()) {
        return Err(Status::deadline_exceeded());
    }
    if cancel_requested(cancel_rx) {
        return Err(Status::cancelled());
    }
    let remaining = outgoing_timeout(timeout, remaining_timeout(deadline)?);
    let headers = crate::wire::headers::RequestHeaders {
        scheme,
        authority: routing.authority(),
        path,
        metadata: md,
        timeout: remaining,
        send_codec,
        accept_gzip,
        user_agent,
        previous_attempts,
    };
    let standard = if deadline.is_none() {
        headers.standard()?
    } else {
        None
    };
    let mut admission = match standard {
        Some(post) => send_req.send_stock_when_ready(post),
        None => send_req.send_request_when_ready(headers.into_request()?, false),
    };
    if replayable {
        admission.queue_ahead();
    }
    // Stock admission has no deadline and no grpc-timeout, and cancel was
    // checked above. A ready stream does not need the poll wrapper.
    if standard.is_some() {
        if let Some(result) = poll_now(std::pin::Pin::new(&mut admission)) {
            return result.map_err(Status::from_h2_pre_headers);
        }
    }
    // The initial request already carries this duration. In particular, the existing
    // sub-20ms policy leaves it unchanged on a warm call's first guarded poll.
    let mut last_timeout = remaining;
    // Every possible admission poll checks the same biased order as the outer
    // race. Request headers remain untouched by h2 while pending; refresh the
    // relative timeout here, outside its stream lock, immediately before poll.
    let guarded = poll_fn(|cx| {
        if cancel_requested(cancel_rx) {
            return Poll::Ready(Err(Status::cancelled()));
        }
        // A warm call has no deadline and no grpc-timeout. The refresh stays
        // out of this poll.
        if timeout.is_some() || deadline.is_some() {
            if let Err(status) =
                refresh_admission_timeout(&mut admission, &mut last_timeout, timeout, deadline)
            {
                return Poll::Ready(Err(status));
            }
        }
        Pin::new(&mut admission)
            .poll(cx)
            .map(|result| result.map_err(Status::from_h2_pre_headers))
    });
    tokio::pin!(guarded);
    // Preserve the optimistic warm path, but never poll admission without the
    // cancellation/deadline/header checks above.
    let raced = match poll_now(guarded.as_mut()) {
        Some(result) if deadline.is_none() => return result,
        Some(result) => result,
        None => first_of_in::<R, _>(guarded, cancel_rx, deadline).await,
    };
    // The warm poll above already returned. This is the path that waited,
    // still with no deadline, so `prefer_deadline_in` would only move the pair.
    if deadline.is_none() {
        return raced;
    }
    prefer_deadline_in::<R, _>(raced, deadline)
}

#[cold]
#[inline(never)]
fn refresh_admission_timeout(
    admission: &mut backend::Admission<'_>,
    last_timeout: &mut Option<Duration>,
    timeout: Option<Duration>,
    deadline: Option<tokio::time::Instant>,
) -> Result<(), Status> {
    let remaining = outgoing_timeout(timeout, remaining_timeout(deadline)?);
    if let Some(remaining) = remaining {
        if *last_timeout != Some(remaining) {
            let value = crate::timeout::timeout_header(remaining)?;
            if let Some(request) = admission.request_mut() {
                request.headers_mut().insert("grpc-timeout", value);
                *last_timeout = Some(remaining);
            }
        }
    }
    Ok(())
}

fn outgoing_timeout(initial: Option<Duration>, remaining: Option<Duration>) -> Option<Duration> {
    match (initial, remaining) {
        (Some(initial), Some(remaining)) => {
            if initial > remaining && initial - remaining < Duration::from_millis(20) {
                Some(initial)
            } else {
                Some(remaining)
            }
        }
        (None, remaining) => remaining,
        (Some(initial), None) => Some(initial),
    }
}

/// Report an expired deadline as `DEADLINE_EXCEEDED`, whatever the transport
/// said.
///
/// A server enforcing the same `grpc-timeout` resets the stream at the
/// deadline, and that reset can reach us before our own timer fires. Reporting
/// it as `UNAVAILABLE` or `CANCELLED` would tell the caller the connection
/// failed when in fact their deadline elapsed, so the deadline wins. Real
/// statuses from the peer are left alone.
pub(crate) fn prefer_deadline<T>(
    result: Result<T, Status>,
    deadline: Option<tokio::time::Instant>,
) -> Result<T, Status> {
    prefer_deadline_in::<TokioRuntime, T>(result, deadline)
}

/// [`prefer_deadline`] on runtime `R`; production callers use Tokio.
pub(crate) fn prefer_deadline_in<R: Runtime, T>(
    result: Result<T, Status>,
    deadline: Option<tokio::time::Instant>,
) -> Result<T, Status> {
    let Some(at) = deadline else {
        return result;
    };
    match &result {
        Err(status)
            if matches!(status.code(), Code::Unavailable | Code::Cancelled)
                && R::now() >= at
                // A peer or a codec can finish inside a callback that spans expiry.
                && !status.is_peer_error()
                && !status.is_application_error() =>
        {
            Err(Status::deadline_exceeded())
        }
        _ => result,
    }
}

pub(crate) fn first_of<'a, T>(
    fut: impl Future<Output = Result<T, Status>> + Send + 'a,
    cancel_rx: &'a crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
) -> impl Future<Output = Result<T, Status>> + Send + 'a
where
    T: Send + 'a,
{
    first_of_in::<TokioRuntime, T>(fut, cancel_rx, deadline)
}

/// [`first_of`] on runtime `R`.
///
/// A deadline and a plain cancel are different futures. The deadline arm is
/// boxed so a call with no deadline does not carry the timer.
pub(crate) fn first_of_in<'a, R, T>(
    fut: impl Future<Output = Result<T, Status>> + Send + 'a,
    cancel_rx: &'a crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
) -> impl Future<Output = Result<T, Status>> + Send + 'a
where
    R: Runtime + 'a,
    T: Send + 'a,
{
    match deadline {
        None => Either::Left(first_of_cancel(fut, cancel_rx)),
        Some(at) => Either::Right(Box::pin(first_of_deadline::<R, T, _>(fut, cancel_rx, at))
            as Pin<Box<dyn Future<Output = Result<T, Status>> + Send + 'a>>),
    }
}

async fn first_of_cancel<T>(
    fut: impl Future<Output = Result<T, Status>>,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
) -> Result<T, Status> {
    tokio::select! {
        biased;
        _ = cancel_rx.wait() => Err(Status::cancelled()),
        r = fut => r,
    }
}

async fn first_of_deadline<R, T, F>(
    fut: F,
    cancel_rx: &crate::rpc_cancel::RpcCancel,
    at: tokio::time::Instant,
) -> Result<T, Status>
where
    R: Runtime,
    F: Future<Output = Result<T, Status>>,
{
    tokio::select! {
        biased;
        _ = cancel_rx.wait() => Err(Status::cancelled()),
        _ = R::sleep_until(at) => Err(Status::deadline_exceeded()),
        r = fut => r,
    }
}

async fn grab_wait<R: Runtime>(
    inner: Arc<ChannelInner>,
    obs: Option<Arc<dyn LifecycleObserver>>,
    health: Option<Arc<crate::service_config::ServiceConfigState>>,
    metadata: Option<super::pool::RequestMetadata<'_>>,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    wait_for_ready: bool,
) -> Result<LiveConn, Status> {
    let acquire = inner.acquire(wait_for_ready, obs.as_deref(), health, metadata);
    tokio::pin!(acquire);
    let raced = match poll_now(acquire.as_mut()) {
        Some(result) if deadline.is_none() => return result,
        Some(result) => result,
        None => first_of_in::<R, _>(acquire, &cancel_rx, deadline).await,
    };
    if deadline.is_none() {
        return raced;
    }
    let grabbed = prefer_deadline_in::<R, _>(raced, deadline)?;
    let _ = remaining_timeout(deadline)?;
    Ok(grabbed)
}

pub(crate) fn reset_send_on_cancel<T>(
    send: Option<&mut backend::SendStream>,
    result: &Result<T, Status>,
) {
    if let Some(send) = send {
        if matches!(
            result,
            Err(status) if status.code() == Code::Cancelled || status.code() == Code::DeadlineExceeded
        ) {
            send.send_reset(Reason::CANCEL);
        }
    }
}

/// HEADERS sent; request DATA has not started. Transparent retry stops here.
pub(crate) struct Opened {
    pub(crate) load: super::pool::AttemptLoad,
    pub(crate) lease: Option<crate::keepalive::Lease>,
    pub(crate) driver: Option<watch::Sender<bool>>,
    pub(crate) resp_fut: backend::ResponseFuture,
    pub(crate) send: backend::SendStream,
    /// Channelz socket serving the stream, for stream/message counters.
    pub(crate) channelz_socket: Option<crate::channelz::SocketId>,
}

/// Finish an optional attempt guard. The guard exists only when an
/// observer is attached (it has no other effects), so call sites hold
/// `Option<AttemptGuard>` and skip the 144-byte guard otherwise.
pub(crate) fn finish_attempt(guard: &mut Option<crate::telemetry::AttemptGuard>, status: &Status) {
    if let Some(guard) = guard {
        guard.finish(status);
    }
}

/// The binary logger for one attempt, counting its bytes if an observer asked.
pub(crate) fn meter_attempt(
    guard: Option<&crate::telemetry::AttemptGuard>,
    tap: Option<&crate::binlog::CallLogger>,
) -> Option<crate::binlog::CallLogger> {
    match guard {
        Some(guard) => guard.metered(tap),
        None => tap.cloned(),
    }
}

/// The metadata that an attempt sends, given the call's.
pub(crate) fn attempt_metadata<'a>(
    guard: Option<&'a crate::telemetry::AttemptGuard>,
    call: &'a crate::Metadata,
) -> &'a crate::Metadata {
    guard.and_then(|guard| guard.metadata()).unwrap_or(call)
}

/// Label an optional attempt guard with the endpoint it goes to.
pub(crate) fn place_attempt(
    guard: &mut Option<crate::telemetry::AttemptGuard>,
    load: &super::pool::AttemptLoad,
) {
    if let Some(guard) = guard {
        guard.placed(load.place());
    }
}

/// Cancel an optional attempt guard; see [`finish_attempt`].
pub(crate) fn cancel_attempt(
    guard: &mut Option<crate::telemetry::AttemptGuard>,
    reason: crate::telemetry::CancellationReason,
) {
    if let Some(guard) = guard {
        guard.cancel(reason);
    }
}

/// Reject an optional attempt guard; see [`finish_attempt`].
pub(crate) fn reject_attempt(
    guard: &mut Option<crate::telemetry::AttemptGuard>,
    reason: crate::telemetry::RejectionReason,
    status: &Status,
) {
    if let Some(guard) = guard {
        guard.reject(reason, status);
    }
}

/// Held until the RPC ends: the channel's concurrency slot, and for a routed
/// RPC its place under the cluster's circuit breaker.
#[cfg(feature = "xds")]
pub(crate) struct RpcPermit {
    _slot: Option<OwnedSemaphorePermit>,
    _cluster: Option<crate::xds::InFlight>,
}

/// The channel's concurrency slot, held until the RPC ends.
#[cfg(not(feature = "xds"))]
pub(crate) type RpcPermit = OwnedSemaphorePermit;

impl super::Channel {
    pub(crate) fn apply_response_hooks<T>(
        &self,
        path: &'static str,
        response: Response<T>,
    ) -> Result<Response<T>, Status> {
        let response = response.with_static_path(path);
        if self.local.response_interceptors.is_empty() {
            return Ok(response);
        }
        crate::interceptor::intercept_response_all(response, &self.local.response_interceptors)
    }

    pub(crate) fn prepare_outbound<T>(
        &self,
        path: &'static str,
        req: &mut Request<T>,
        state: Option<&crate::service_config::ServiceConfigState>,
    ) -> Result<(), Status> {
        // No document: there is no method entry. The lookup is its own call
        // and a large frame; the channel defaults do not need either.
        if state.is_some() {
            return self.prepare_outbound_with_method(path, req, state);
        }
        self.finish_outbound_defaults(path, req)
    }

    #[inline(never)]
    fn prepare_outbound_with_method<T>(
        &self,
        path: &'static str,
        req: &mut Request<T>,
        state: Option<&crate::service_config::ServiceConfigState>,
    ) -> Result<(), Status> {
        if let Some(method) = super::Channel::method_entry(state, path) {
            // The service owner's limit holds even when the caller allows more.
            if let Some(limit) = method.timeout {
                let timeout = req.timeout().map_or(limit, |own| own.min(limit));
                req.set_timeout(timeout);
            }
            if !req.wait_for_ready_is_set() && method.wait_for_ready == Some(true) {
                req.set_wait_for_ready(true);
            }
        }
        self.finish_outbound_defaults(path, req)
    }

    #[inline(always)]
    fn finish_outbound_defaults<T>(
        &self,
        path: &'static str,
        req: &mut Request<T>,
    ) -> Result<(), Status> {
        // Reject a malformed endpoint origin before hooks, encoding or dialing.
        self.local.request_scheme()?;
        if req.timeout().is_none() {
            if let Some(timeout) = self.local.config.rpc_timeout() {
                req.set_timeout(timeout);
            }
        }
        if !req.wait_for_ready_is_set() && self.local.config.waits_for_ready() {
            req.set_wait_for_ready(true);
        }
        if !req.compress_is_set() && self.local.config.compresses_outbound() {
            req.set_compress(true);
        }
        self.apply_interceptors(path, req)
    }

    fn apply_interceptors<T>(
        &self,
        path: &'static str,
        req: &mut Request<T>,
    ) -> Result<(), Status> {
        for hook in self.local.interceptors.iter() {
            hook.intercept(
                &mut req
                    .outgoing(
                        path,
                        self.authority(),
                        self.local.https,
                        self.grpc_user_agent(),
                        *self.local.config,
                    )
                    .with_connected(self.connected()),
            )?;
        }
        Ok(())
    }

    /// Whether the call can get a connection with TLS. The members of a
    /// balanced channel can differ, so its attempts check again.
    fn may_be_secure(&self) -> bool {
        self.local.https || matches!(self.inner.endpoint, super::pool::Endpoint::Balanced(_))
    }

    /// Fetch this RPC's credentials. Racing the deadline and the cancel signal
    /// keeps a slow token server from outliving the call.
    pub(crate) async fn add_credentials(
        &self,
        path: &'static str,
        metadata: &mut crate::metadata::Metadata,
        deadline: Option<tokio::time::Instant>,
        cancel: &crate::rpc_cancel::RpcCancel,
        guard: &mut crate::telemetry::CallGuard,
    ) -> Result<(), Status> {
        use crate::telemetry::{CancellationReason, RejectionReason};
        let expired = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        let status = tokio::select! {
            biased;
            _ = cancel.wait() => {
                guard.cancel(CancellationReason::CallerCancelled);
                Status::cancelled()
            }
            () = expired => {
                guard.cancel(CancellationReason::DeadlineExceeded);
                Status::deadline_exceeded()
            }
            added = crate::call_credentials::apply(
                &self.local.credentials,
                self.authority(),
                path,
                self.may_be_secure(),
                metadata,
            ) => match added {
                Ok(()) => return Ok(()),
                Err(status) => {
                    guard.reject(RejectionReason::Other, &status);
                    return Err(status);
                }
            },
        };
        guard.finish(&status);
        Err(status)
    }

    pub(crate) fn take_rpc_slot(&self) -> Result<Option<RpcPermit>, Status> {
        let slot = match &self.local.rpc_slots {
            None => None,
            Some(slots) => match slots.clone().try_acquire_owned() {
                Ok(permit) => Some(permit),
                Err(_) => return Err(Status::resource_exhausted("too many concurrent RPCs")),
            },
        };
        #[cfg(feature = "xds")]
        if let Some(routed) = &self.local.xds {
            let cluster = routed.admit()?;
            return Ok(Some(RpcPermit {
                _slot: slot,
                _cluster: cluster,
            }));
        }
        #[cfg(feature = "xds")]
        let slot = slot.map(|slot| RpcPermit {
            _slot: Some(slot),
            _cluster: None,
        });
        Ok(slot)
    }

    /// Send this RPC to the cluster its xDS route names. `None` on every
    /// other kind of channel, and once the RPC has its route.
    #[cfg(feature = "xds")]
    pub(crate) fn xds_route<T>(
        &self,
        path: &'static str,
        req: &mut Request<T>,
    ) -> Option<crate::xds::Decision> {
        let super::pool::Endpoint::Xds(router) = &self.inner.endpoint else {
            return None;
        };
        if self.local.xds.is_some() {
            return None;
        }
        let state = self.local.service_config.get();
        let prepared = self.prepare_outbound(path, req, state.as_deref());
        Some(router.route(self, path, req, prepared))
    }

    /// What a hashing policy hashes for this RPC.
    fn request_metadata<'a>(
        &'a self,
        path: &'a str,
        md: Option<&'a crate::metadata::Metadata>,
    ) -> Option<super::pool::RequestMetadata<'a>> {
        #[cfg(feature = "xds")]
        if let (Some(routed), Some(metadata)) = (&self.local.xds, md) {
            return Some(super::pool::RequestMetadata::Routed {
                path,
                metadata,
                routed,
            });
        }
        md.map(|metadata| super::pool::RequestMetadata::Native { path, metadata })
    }

    /// Wait for a live HTTP/2 sender, redialing this slot if the current one
    /// is dead. Raced against the RPC's deadline and cancel signal so a
    /// hanging reconnect cannot outlive the call. `wait_for_ready` retries
    /// a failed handshake until that race fires.
    pub(crate) fn grab<'a>(
        &'a self,
        cancel_rx: &crate::rpc_cancel::RpcCancel,
        deadline: Option<tokio::time::Instant>,
        wait_for_ready: bool,
        path: &'a str,
        md: Option<&'a crate::metadata::Metadata>,
    ) -> impl std::future::Future<Output = Result<LiveConn, Status>> {
        self.grab_in::<TokioRuntime>(cancel_rx, deadline, wait_for_ready, path, md)
    }

    /// [`grab`](Self::grab) on runtime `R`; production callers use Tokio.
    ///
    /// Not inlined: the acquire state machine must not become part of the
    /// caller's future. A warm pool hit returns a ready value.
    #[inline(never)]
    pub(crate) fn grab_in<'a, R: Runtime + 'static>(
        &'a self,
        cancel_rx: &crate::rpc_cancel::RpcCancel,
        deadline: Option<tokio::time::Instant>,
        wait_for_ready: bool,
        path: &'a str,
        md: Option<&'a crate::metadata::Metadata>,
    ) -> impl Future<Output = Result<LiveConn, Status>> + Send {
        if let Err(status) = remaining_timeout(deadline) {
            return Either::Left(std::future::ready(Err(status)));
        }
        if cancel_requested(cancel_rx) {
            return Either::Left(std::future::ready(Err(Status::cancelled())));
        }
        // A warm direct connection does not acquire. Cloning the pool and the
        // observer only to drop them was an atomic pair
        // on every RPC.
        // A timed call can use the ready sender in a single-slot pool. In
        // a multi-slot pool, a blocked probe would advance the picker before
        // the timed acquire selects its slot.
        if deadline.is_none() || self.inner.slots.len() == 1 {
            if let Some(conn) = self.inner.try_warm() {
                return Either::Left(std::future::ready(
                    remaining_timeout(deadline).map(|_| conn),
                ));
            }
        }
        let inner = Arc::clone(&self.inner);
        let obs = self.local.observer.clone();
        // A pending acquire may already have picked a backend or started a
        // health/dial operation. Keep that same future in grab_wait instead
        // of dropping a speculative poll and repeating those side effects.
        Either::Right(Box::pin(grab_wait::<R>(
            inner,
            obs,
            self.health_directive(),
            self.request_metadata(path, md),
            cancel_rx.clone(),
            deadline,
            wait_for_ready,
        ))
            as Pin<Box<dyn Future<Output = Result<LiveConn, Status>> + Send + 'a>>)
    }

    /// Grab a slot and send request HEADERS, retrying once on a raced
    /// connection death. Distinct from unary / server-streaming: those replay
    /// the already-encoded request frame after HEADERS. After this returns,
    /// request DATA may start and this RPC is not retried.
    #[allow(
        clippy::too_many_arguments,
        reason = "path, headers, timeout, encoding, and the grab race"
    )]
    pub(crate) fn open_retrying(
        &self,
        cancel_rx: crate::rpc_cancel::RpcCancel,
        timeout: Option<Duration>,
        deadline: Option<tokio::time::Instant>,
        wait: bool,
        path: &'static str,
        md: &crate::metadata::Metadata,
        compress: bool,
        user_agent: &http::HeaderValue,
        tap: Option<&crate::binlog::CallLogger>,
    ) -> impl std::future::Future<Output = Result<Opened, Status>> {
        self.open_retrying_in::<TokioRuntime>(
            cancel_rx, timeout, deadline, wait, path, md, compress, user_agent, tap, 0,
        )
    }

    /// [`open_retrying`](Self::open_retrying) on runtime `R`; production
    /// callers use Tokio.
    #[allow(
        clippy::too_many_arguments,
        reason = "path, headers, timeout, encoding, and the grab race"
    )]
    pub(crate) async fn open_retrying_in<R: Runtime + 'static>(
        &self,
        cancel_rx: crate::rpc_cancel::RpcCancel,
        timeout: Option<Duration>,
        deadline: Option<tokio::time::Instant>,
        wait: bool,
        path: &'static str,
        md: &crate::metadata::Metadata,
        compress: bool,
        user_agent: &http::HeaderValue,
        tap: Option<&crate::binlog::CallLogger>,
        previous_attempts: u32,
    ) -> Result<Opened, Status> {
        let mut retried = false;
        loop {
            let _ = remaining_timeout(deadline)?;
            let LiveConn {
                send: sender,
                load,
                lease,
                driver,
                route,
                channelz_socket,
            } = self
                .grab_in::<R>(&cancel_rx, deadline, wait, path, Some(md))
                .await?;
            let routing = self.local.for_attempt(&route);
            match open_in::<R>(
                sender,
                &routing,
                path,
                md,
                timeout,
                deadline,
                &cancel_rx,
                compress.then_some(self.local.config.send_algorithm()),
                self.local.config.accepts_compressed(),
                user_agent,
                previous_attempts,
                // The caller streams its messages. Once open, they are gone.
                false,
            )
            .await
            {
                Ok((resp_fut, mut send)) => {
                    // A tap that only counts bytes has no cancel log to order.
                    if let Some(tap) = tap.filter(|tap| tap.logs()) {
                        let Some(_header) = cancel_rx.begin_unary_header() else {
                            send.send_reset(Reason::CANCEL);
                            return Err(Status::cancelled());
                        };
                        tap.log_sequential_header(md, path, routing.authority().as_str(), timeout);
                    } else if cancel_requested(&cancel_rx) {
                        send.send_reset(Reason::CANCEL);
                        return Err(Status::cancelled());
                    }
                    return Ok(Opened {
                        load,
                        lease,
                        driver,
                        resp_fut,
                        send,
                        channelz_socket,
                    });
                }
                Err(status)
                    if !retried
                        && status.is_transparent_retryable()
                        && self.inner.endpoint.can_redial() =>
                {
                    drop(load);
                    retried = true;
                    self.inner.discard_conn(&route).await;
                }
                Err(status) => {
                    if status.is_transport() {
                        self.inner.discard_conn(&route).await;
                    }
                    return Err(status);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
