//! Outbound headers, trailers, frames and stream resets.

use super::encode::SegFrame;
use super::headers::{
    APPLICATION_GRPC, GRPC_ACCEPT_ENCODING, GRPC_ENCODING, GRPC_MESSAGE, GRPC_RETRY_PUSHBACK_MS,
    GRPC_STATUS, GRPC_STATUS_DETAILS_BIN, RequestReject, STATUS_OK, accept_encoding_value,
    encoding_value,
};
use crate::compression::CompressionAlgorithm;
use crate::metadata::Metadata;
use crate::status::{Code, Pushback, Status};
use crate::transport::{Reason, SendResponse, SendStream, h2 as backend};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use bytes::Bytes;
#[cfg(test)]
use futures_util::future::Either;
use http::{HeaderMap, HeaderValue, Response, StatusCode};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
#[cfg(test)]
use std::time::Duration;

pub(crate) fn zero_send_buffer() -> Status {
    Status::invalid_argument("HTTP/2 send buffer size must be nonzero")
}

/// Return the capacity observed when the writer can make progress.
pub(crate) async fn wait_capacity(
    send: &mut backend::SendStream,
    n: usize,
) -> Result<usize, Status> {
    // A positive per-call override cannot enlarge a zero-byte queue on
    // an existing connection. A WINDOW_UPDATE will never unblock it.
    let (available, limit) = send.capacity_and_limit();
    if limit == 0 {
        return Err(zero_send_buffer());
    }
    let n = n.min(limit);
    if available >= n {
        return Ok(available);
    }
    send.reserve_capacity(n);
    let available = send.capacity();
    if available > 0 {
        return Ok(available);
    }
    match std::future::poll_fn(|cx| send.poll_capacity(cx)).await {
        Some(credit) => credit.map_err(Status::from_h2_send),
        None => Err(Status::stream_closed()),
    }
}

/// Wait until the local queue can hold `len` more bytes. Returns false when
/// the connection's queue is smaller than that.
///
/// Peer credit is not part of the wait. A stream window smaller than one
/// message still makes progress, since the connection sends what it can.
async fn wait_room(send: &mut backend::SendStream, len: usize) -> Result<bool, Status> {
    let (_, limit) = send.capacity_and_limit();
    if limit == 0 {
        return Err(zero_send_buffer());
    }
    if len > limit {
        return Ok(false);
    }
    match std::future::poll_fn(|cx| send.poll_room(cx, len)).await {
        Some(room) => room.map(|()| true).map_err(Status::from_h2_send),
        None => Err(Status::stream_closed()),
    }
}

/// Queue one gRPC frame in chunks no larger than the HTTP/2 send budget.
///
/// Try the entire write first. If the local queue is full, make
/// progress with as little as one byte of peer credit.
/// `Bytes` slices share the original allocation.
pub(crate) async fn send_bytes(
    send: &mut backend::SendStream,
    mut frame: Bytes,
    end: bool,
    send_buffer: usize,
) -> Result<(), Status> {
    if send_buffer == 0 {
        return Err(zero_send_buffer());
    }
    if frame.is_empty() {
        return send.send_data(frame, end).map_err(Status::from_h2_send);
    }
    while !frame.is_empty() {
        // Buffer space and peer credit are different limits. Keep the small
        // write synchronous while space remains; a paused peer must still
        // stop production when the configured buffer is full.
        if frame.len() <= send_buffer {
            match send.try_send_data(frame, end) {
                Ok(result) => return result.map_err(Status::from_h2_send),
                Err(unsent) => frame = unsent,
            }
            // Topping up the queue with a piece of this message would split
            // it across DATA frames, and then every later message too.
            if wait_room(send, frame.len()).await? {
                continue;
            }
        }
        let wanted = frame.len().min(send_buffer);
        // Only this writer fills the queue. SETTINGS can shrink the peer
        // window after the check, but the driver still applies the current
        // window when it stages DATA. Avoid locking again for a second sample.
        let n = wanted.min(wait_capacity(send, wanted).await?);
        let last = n == frame.len();
        // Advance the retained tail in place. Two slices would clone its
        // shared owner twice and then immediately release the old tail.
        send.send_data(frame.split_to(n), end && last)
            .map_err(Status::from_h2_send)?;
    }
    Ok(())
}

/// A frame that fit in the send buffer, or one that still has to wait.
pub(crate) enum ImmediateSend {
    /// `try_send_data` accepted the only segment, or the frame was empty.
    Done(Result<(), Status>),
    /// More than one segment, or the buffer could not take the bytes.
    Blocked(SegFrame),
}

/// Send a one-segment frame without building the async send future.
///
/// The async path polls that future even when the peer already has window.
/// A frame that fits is the steady case; anything else is returned untouched
/// so the caller can wait.
pub(crate) fn send_frame_if_ready(
    send: &mut backend::SendStream,
    frame: SegFrame,
    end: bool,
    send_buffer: usize,
) -> ImmediateSend {
    if send_buffer == 0 {
        return ImmediateSend::Done(Err(zero_send_buffer()));
    }
    if frame.seg_count() != 1 || frame.total_len() > send_buffer {
        return ImmediateSend::Blocked(frame);
    }
    // One segment has no tail iterator. `into_segments().next()` built one
    // anyway.
    let bytes = frame.into_first();
    if bytes.is_empty() {
        return ImmediateSend::Done(send.send_data(bytes, end).map_err(Status::from_h2_send));
    }
    match send.try_send_data(bytes, end) {
        Ok(result) => ImmediateSend::Done(result.map_err(Status::from_h2_send)),
        Err(unsent) => ImmediateSend::Blocked(SegFrame::single(unsent)),
    }
}

/// Send one framed message, retaining shared payload segments.
///
/// Admit a prefix and one large field together when the send buffer can
/// hold both. HTTP/2 still splits DATA by the peer's frame and flow limits.
/// On buffer refusal, send the original pieces using the per-segment path.
#[expect(
    clippy::expect_used,
    reason = "SegFrame's segment count matches its iterator"
)]
pub(crate) async fn send_frame(
    send: &mut backend::SendStream,
    frame: SegFrame,
    end: bool,
    send_buffer: usize,
) -> Result<(), Status> {
    let total = frame.seg_count();
    let len = frame.total_len();
    let mut segments = frame.into_segments();
    if total == 2 && len <= send_buffer {
        let first = segments.next().expect("frame prefix");
        let second = segments.next().expect("frame payload");
        let (first, second) = if is_large_message_pair(&first, second.len(), len) {
            match send.try_send_pair(first, second, end) {
                Ok(result) => return result.map_err(Status::from_h2_send),
                Err((first, second)) => {
                    if wait_room(send, len).await? {
                        match send.try_send_pair(first, second, end) {
                            Ok(result) => return result.map_err(Status::from_h2_send),
                            Err(pair) => pair,
                        }
                    } else {
                        (first, second)
                    }
                }
            }
        } else {
            (first, second)
        };
        send_bytes(send, first, false, send_buffer).await?;
        return send_bytes(send, second, end, send_buffer).await;
    }
    for (i, seg) in segments.enumerate() {
        let last = i + 1 == total;
        send_bytes(send, seg, end && last, send_buffer).await?;
    }
    Ok(())
}

// A short prefix and one large field of a single uncompressed message.
fn is_large_message_pair(prefix: &[u8], payload_len: usize, len: usize) -> bool {
    const MAX_PREFIX_LEN: usize = 256;
    if len > crate::config::DEFAULT_MAX_FRAME_SIZE as usize
        || prefix.len() > MAX_PREFIX_LEN
        || payload_len < pbrs::rt::SHARED_SEND_THRESHOLD
    {
        return false;
    }
    let Some([0, a, b, c, d]) = prefix
        .first_chunk::<{ crate::codec::HEADER_LEN }>()
        .copied()
    else {
        return false;
    };
    let message_len = usize::try_from(u32::from_be_bytes([a, b, c, d]));
    message_len
        .is_ok_and(|message_len| message_len.checked_add(crate::codec::HEADER_LEN) == Some(len))
}

#[test]
fn two_piece_data_only_groups_one_complete_message_under_the_frame_limit() {
    let max = crate::config::DEFAULT_MAX_FRAME_SIZE as usize;
    let prefix = [0, 0, 15, 255, 251];
    assert!(is_large_message_pair(&prefix, max - 5, max));
    assert!(!is_large_message_pair(
        &[0, 0, 15, 255, 252],
        max - 4,
        max + 1,
    ));
    assert!(!is_large_message_pair(&prefix, max - 6, max - 1));
    assert!(!is_large_message_pair(&prefix, max - 5, usize::MAX));
    assert!(!is_large_message_pair(&[0, 0, 0, 4, 0], 1_024, 1_029));
}

/// `grpc-status: 0` and nothing else, from the trailer pool.
fn bare_ok_trailer_map() -> HeaderMap {
    // The queued frame owns these fields across awaits and worker migration.
    crate::h2_backend::header_pool::take(crate::h2_backend::header_pool::Slot::Trailers, || {
        let mut map = HeaderMap::with_capacity(1);
        map.insert(GRPC_STATUS, STATUS_OK);
        map
    })
}

pub(crate) fn grpc_trailers(status: &Status) -> Result<HeaderMap, Status> {
    if status.is_bare_ok() {
        // The overwhelmingly common case: one static header, no formatting.
        return Ok(bare_ok_trailer_map());
    }
    let mut map = HeaderMap::with_capacity(6);
    write_grpc_trailers(status, &mut map)?;
    Ok(map)
}

// A trailers-only response may already contain application headers.
fn write_grpc_trailers(status: &Status, map: &mut HeaderMap) -> Result<(), Status> {
    let mut insert = |name, value| {
        map.try_insert(name, value)
            .map_err(crate::metadata::too_many_headers)
    };
    // The gRPC wire codes are fixed decimal strings. Constructing a static
    // value avoids allocating and copying a formatted integer on this path.
    let code = match status.code() {
        Code::Ok => const { HeaderValue::from_static("0") },
        Code::Cancelled => const { HeaderValue::from_static("1") },
        Code::Unknown => const { HeaderValue::from_static("2") },
        Code::InvalidArgument => const { HeaderValue::from_static("3") },
        Code::DeadlineExceeded => const { HeaderValue::from_static("4") },
        Code::NotFound => const { HeaderValue::from_static("5") },
        Code::AlreadyExists => const { HeaderValue::from_static("6") },
        Code::PermissionDenied => const { HeaderValue::from_static("7") },
        Code::ResourceExhausted => const { HeaderValue::from_static("8") },
        Code::FailedPrecondition => const { HeaderValue::from_static("9") },
        Code::Aborted => const { HeaderValue::from_static("10") },
        Code::OutOfRange => const { HeaderValue::from_static("11") },
        Code::Unimplemented => const { HeaderValue::from_static("12") },
        Code::Internal => const { HeaderValue::from_static("13") },
        Code::Unavailable => const { HeaderValue::from_static("14") },
        Code::DataLoss => const { HeaderValue::from_static("15") },
        Code::Unauthenticated => const { HeaderValue::from_static("16") },
    };
    insert(GRPC_STATUS, code)?;
    if !status.message().is_empty() {
        let encoded = percent_encode(status.message());
        let val = HeaderValue::from_str(&encoded).map_err(|e| Status::internal(e.to_string()))?;
        insert(GRPC_MESSAGE, val)?;
    }
    match status.retry_pushback() {
        Some(Pushback::Delay(delay)) => {
            // A6 accepts only signed 32-bit whole milliseconds. Round up so
            // a fractional delay never asks the client to retry early.
            let millis = delay.as_nanos().div_ceil(1_000_000);
            let val = if millis > 2_147_483_647 {
                // No representable delay is long enough; ask for no retry.
                HeaderValue::from_static("-1")
            } else {
                HeaderValue::from_str(&millis.to_string())
                    .map_err(|e| Status::internal(e.to_string()))?
            };
            insert(GRPC_RETRY_PUSHBACK_MS, val)?;
        }
        Some(Pushback::DoNotRetry) => {
            let val = HeaderValue::from_static("-1");
            insert(GRPC_RETRY_PUSHBACK_MS, val)?;
        }
        None => {}
    }
    if let Some(details) = status
        .details_trailer()
        .filter(|_| status.code() != Code::Ok)
    {
        let encoded = STANDARD_NO_PAD.encode(details);
        let val = HeaderValue::try_from(encoded).map_err(|e| Status::internal(e.to_string()))?;
        insert(GRPC_STATUS_DETAILS_BIN, val)?;
    }
    status.metadata().write_to(map)
}

fn trailers_only_response(
    status: &Status,
    extra_headers: &Metadata,
    accept_gzip: Option<bool>,
) -> Result<Response<()>, Status> {
    let mut response = Response::new(());
    let headers = response.headers_mut();
    headers.insert(http::header::CONTENT_TYPE, APPLICATION_GRPC);
    if let Some(gzip) = accept_gzip {
        headers.insert(GRPC_ACCEPT_ENCODING, accept_encoding_value(gzip));
    }
    extra_headers.write_to(headers)?;
    write_grpc_trailers(status, headers)?;
    Ok(response)
}

fn trailers_only_with_fallback(
    status: &mut Status,
    extra_headers: &Metadata,
    accept_gzip: Option<bool>,
) -> Result<Response<()>, Status> {
    // Discard the partial response and send only the encoding error.
    trailers_only_response(status, extra_headers, accept_gzip).or_else(|error| {
        *status = error;
        trailers_only_response(status, &Metadata::new(), accept_gzip)
    })
}

/// Answer with headers only, folding `grpc-status` into them.
///
/// This is the "Trailers-Only" response of the gRPC spec, used for errors
/// raised before any message could be produced.
pub(crate) fn send_trailers_only(
    respond: &mut backend::SendResponse,
    mut status: Status,
    extra_headers: &Metadata,
) -> Status {
    if let Ok(response) = trailers_only_with_fallback(&mut status, extra_headers, None) {
        respond.send_response(response, true).ok();
    }
    status
}

/// Queue a trailers-only response while preserving serialization and send errors.
pub(crate) fn try_send_trailers_only(
    respond: &mut backend::SendResponse,
    status: &Status,
    extra_headers: &Metadata,
) -> Result<(), Status> {
    let response = trailers_only_response(status, extra_headers, None)?;
    respond
        .send_response(response, true)
        .map(|_| ())
        .map_err(Status::from_h2_send)
}

/// Answer a request this server refuses to process, advertising what it does
/// accept.
///
/// The gRPC spec requires `grpc-accept-encoding` on a rejection caused by an
/// unsupported `grpc-encoding`, so the client knows what to retry with. Sending
/// it on every rejection costs one header and keeps the logic in one place.
pub(crate) fn reject(respond: &mut backend::SendResponse, mut status: Status, accept_gzip: bool) {
    if let Ok(response) =
        trailers_only_with_fallback(&mut status, &Metadata::new(), Some(accept_gzip))
    {
        respond.send_response(response, true).ok();
    }
}

#[test]
fn trailers_only_preserves_field_order_and_encoding() -> Result<(), Status> {
    let mut extra = Metadata::new();
    extra.insert("x-order", "first")?;
    let mut status = Status::aborted("done%").with_retry_pushback(Pushback::DoNotRetry);
    status.metadata_mut().insert("x-order", "second")?;
    for gzip in [None, Some(false), Some(true)] {
        let response = trailers_only_response(&status, &extra, gzip)?;
        assert_eq!(response.status(), StatusCode::OK);
        let mut expected = HeaderMap::new();
        expected.insert(http::header::CONTENT_TYPE, APPLICATION_GRPC);
        if let Some(gzip) = gzip {
            expected.insert(GRPC_ACCEPT_ENCODING, accept_encoding_value(gzip));
        }
        expected.insert(GRPC_STATUS, HeaderValue::from_static("10"));
        expected.insert(GRPC_MESSAGE, HeaderValue::from_static("done%25"));
        expected.insert(GRPC_RETRY_PUSHBACK_MS, HeaderValue::from_static("-1"));
        expected.append("x-order", HeaderValue::from_static("first"));
        expected.append("x-order", HeaderValue::from_static("second"));
        assert_eq!(response.headers(), &expected);
    }
    Ok(())
}

#[test]
fn trailers_only_overflow_never_returns_partial_metadata() -> Result<(), Status> {
    // HeaderMap holds 24,576 distinct names. Cover overflow in the combined
    // metadata, at grpc-status insertion and at the last rejection field.
    for (initial, terminal, gzip) in [
        (12_288, 12_288, None),
        (24_575, 0, None),
        (0, 24_574, Some(true)),
    ] {
        let mut extra = Metadata::new();
        for i in 0..initial {
            extra.insert(format!("x-initial-{i}"), "v")?;
        }
        let mut status = Status::new(Code::Aborted, "");
        for i in 0..terminal {
            status
                .metadata_mut()
                .insert(format!("x-terminal-{i}"), "v")?;
        }
        assert!(matches!(trailers_only_response(&status, &extra, gzip),
            Err(error) if error.code() == Code::ResourceExhausted));
        let response = trailers_only_with_fallback(&mut status, &extra, gzip)?;
        assert_eq!(status.code(), Code::ResourceExhausted);
        let mut expected = HeaderMap::new();
        expected.insert(http::header::CONTENT_TYPE, APPLICATION_GRPC);
        if let Some(gzip) = gzip {
            expected.insert(GRPC_ACCEPT_ENCODING, accept_encoding_value(gzip));
        }
        expected.insert(GRPC_STATUS, HeaderValue::from_static("8"));
        expected.insert(
            GRPC_MESSAGE,
            HeaderValue::from_static("too many metadata fields"),
        );
        assert_eq!(response.headers(), &expected);
    }
    Ok(())
}

/// Answer [`RequestReject`]: gRPC trailers-only, or a bare HTTP status.
pub(crate) fn reject_request(
    respond: &mut backend::SendResponse,
    err: RequestReject,
    accept_gzip: bool,
) {
    match err {
        RequestReject::Grpc(status) => reject(respond, status, accept_gzip),
        RequestReject::Http(code) => send_http(respond, code),
    }
}

/// HTTP 405/415 for a request that is not gRPC. No `grpc-status`, so an HTTP/2
/// client cannot take this as a successful RPC.
pub(crate) fn send_http(respond: &mut backend::SendResponse, status: StatusCode) {
    let mut builder = Response::builder().status(status);
    if status == StatusCode::METHOD_NOT_ALLOWED {
        builder = builder.header(http::header::ALLOW, "POST");
    }
    let Ok(res) = builder.body(()) else {
        return;
    };
    respond.send_response(res, true).ok();
}

pub(crate) fn send_ok_headers(
    respond: &mut backend::SendResponse,
    md: &Metadata,
    send_codec: Option<CompressionAlgorithm>,
    accept_gzip: bool,
) -> Result<backend::SendStream, Status> {
    // The HTTP/2 frame identifies the entire block. A cold encoder builds
    // its fields and a warm encoder can write the saved bytes directly.
    if md.is_empty() && send_codec.is_none() && accept_gzip {
        return respond
            .send_stock_response(false)
            .map_err(|e| Status::internal(e.to_string()));
    }
    let mut res = Response::new(());
    *res.status_mut() = StatusCode::OK;
    send_ok_headers_slow(respond, res, md, send_codec, accept_gzip)
}

/// Metadata or a compressed response. Out of line so the stock response
/// does not reserve this header table.
#[inline(never)]
fn send_ok_headers_slow(
    respond: &mut backend::SendResponse,
    mut res: http::Response<()>,
    md: &Metadata,
    send_codec: Option<CompressionAlgorithm>,
    accept_gzip: bool,
) -> Result<backend::SendStream, Status> {
    *res.headers_mut() = md.outgoing_headers(2 + usize::from(send_codec.is_some()))?;
    let headers = res.headers_mut();
    headers.insert(http::header::CONTENT_TYPE, APPLICATION_GRPC);
    headers.insert(GRPC_ACCEPT_ENCODING, accept_encoding_value(accept_gzip));
    if let Some(codec) = send_codec {
        headers.insert(GRPC_ENCODING, encoding_value(codec));
    }
    md.write_to(headers)?;
    respond
        .send_response(res, false)
        .map_err(|e| Status::internal(e.to_string()))
}

/// Keep a half-closed bidi send handle for cancellation and deadline resets.
/// A clean response completion releases it without resetting.
pub(crate) fn hold_half_closed_send(
    send: backend::SendStream,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    finished: tokio::sync::oneshot::Receiver<()>,
) {
    park_cancel(CancelJob::new(
        send,
        cancel_rx,
        deadline,
        Some(finished),
        true,
    ));
}

pub(crate) fn reset_on_cancel(
    send: backend::SendStream,
    cancel_rx: crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
) {
    // Wait keeps the flag alive without keeping a sender alive. Closing every
    // sender releases the parked send half without issuing a reset.
    park_cancel(CancelJob::new(send, cancel_rx, deadline, None, false));
}

pin_project_lite::pin_project! {
    // FuturesUnordered owns this value in its wake-indexed node. A separate
    // boxed future would add another allocation for every parked stream.
    struct CancelJob {
        send: backend::SendStream,
        cancel: crate::rpc_cancel::Wait,
        _sender: Option<crate::rpc_cancel::RpcCancel>,
        finished: Option<tokio::sync::oneshot::Receiver<()>>,
        #[pin]
        deadline: Option<tokio::time::Sleep>,
    }
}

impl CancelJob {
    fn new(
        send: backend::SendStream,
        cancel: crate::rpc_cancel::RpcCancel,
        deadline: Option<tokio::time::Instant>,
        finished: Option<tokio::sync::oneshot::Receiver<()>>,
        keep_sender: bool,
    ) -> Self {
        let wait = cancel.wait();
        Self {
            send,
            cancel: wait,
            _sender: keep_sender.then_some(cancel),
            finished,
            deadline: deadline.map(tokio::time::sleep_until),
        }
    }
}

impl Future for CancelJob {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut this = self.project();
        // A clean response completion releases a half-closed send stream even
        // if cancellation becomes ready in the same poll.
        if let Some(finished) = this.finished.as_mut() {
            if Pin::new(finished).poll(cx).is_ready() {
                return Poll::Ready(());
            }
        }
        if Pin::new(&mut *this.cancel).poll(cx).is_ready() {
            if this.cancel.is_cancelled() {
                this.send.send_reset(Reason::CANCEL);
            }
            return Poll::Ready(());
        }
        if let Some(deadline) = this.deadline.as_mut().as_pin_mut() {
            if deadline.poll(cx).is_ready() {
                this.send.send_reset(Reason::CANCEL);
                return Poll::Ready(());
            }
        }
        Poll::Pending
    }
}

const PARKER_CACHE_SIZE: usize = 4;
const PARKER_QUEUE_SIZE: usize = 256;

struct CachedParker {
    runtime: tokio::runtime::Id,
    sender: tokio::sync::mpsc::Sender<CancelJob>,
}

thread_local! {
    // A bounded cache per calling thread avoids a process-global runtime
    // registry and keeps registrations on the runtime that owns their timers.
    static PARKERS: std::cell::RefCell<Vec<CachedParker>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

fn park_cancel(job: CancelJob) {
    let runtime = tokio::runtime::Handle::current();
    let id = runtime.id();
    let sender = PARKERS.try_with(|slot| {
        let mut cached = slot.borrow_mut();
        cached.retain(|entry| !entry.sender.is_closed());
        if let Some(index) = cached.iter().position(|entry| entry.runtime == id) {
            let entry = cached.remove(index);
            let sender = entry.sender.clone();
            cached.push(entry);
            return sender;
        }
        if cached.len() == PARKER_CACHE_SIZE {
            // Closing registration retires this dispatcher only after its
            // already queued and active jobs have completed.
            cached.remove(0);
        }
        let (sender, receiver) = tokio::sync::mpsc::channel(PARKER_QUEUE_SIZE);
        drop(runtime.spawn(run_parker(receiver)));
        cached.push(CachedParker {
            runtime: id,
            sender: sender.clone(),
        });
        sender
    });
    let job = match sender {
        Ok(sender) => match sender.try_send(job) {
            Ok(()) => return,
            Err(error) => error.into_inner(),
        },
        Err(_) => job,
    };
    // Registration is synchronous: a full queue cannot await capacity. The
    // exceptional path gives ownership to this runtime rather than dropping
    // cancellation or blocking its worker. Normal registrations share a task.
    drop(runtime.spawn(job));
}

async fn run_parker(mut receiver: tokio::sync::mpsc::Receiver<CancelJob>) {
    let mut parked = futures_util::stream::FuturesUnordered::new();
    let mut receiving = true;
    loop {
        tokio::select! {
            biased;
            _ = std::future::poll_fn(|cx| poll_parked(&mut parked, cx)), if !parked.is_empty() => {},
            incoming = receiver.recv(), if receiving => {
                match incoming {
                    Some(job) => parked.push(job),
                    None => receiving = false,
                }
            }
            else => break,
        }
    }
}

fn poll_parked<F: Future<Output = ()>>(
    parked: &mut futures_util::stream::FuturesUnordered<F>,
    cx: &mut Context<'_>,
) -> Poll<()> {
    match futures_core::Stream::poll_next(Pin::new(parked), cx) {
        Poll::Ready(Some(())) => Poll::Ready(()),
        Poll::Ready(None) | Poll::Pending => Poll::Pending,
    }
}

#[cfg(test)]
mod park_tests;

/// No deadline polls `fut` directly. The sleep is boxed in the other arm, so a
/// call without a timeout does not carry that state machine.
#[cfg(test)]
pub(crate) fn wrap_timeout<T>(
    timeout: Option<Duration>,
    fut: impl Future<Output = Result<T, Status>>,
) -> impl Future<Output = Result<T, Status>> {
    match timeout {
        None => Either::Left(fut),
        Some(d) => Either::Right(Box::pin(expire_after(d, fut))),
    }
}

#[cfg(test)]
async fn expire_after<T>(
    d: Duration,
    fut: impl Future<Output = Result<T, Status>>,
) -> Result<T, Status> {
    match tokio::time::timeout(d, fut).await {
        Ok(r) => r,
        Err(_) => Err(Status::deadline_exceeded()),
    }
}

/// Percent-encode a `grpc-message` value.
///
/// The gRPC spec passes `0x20..=0x7E` through literally and escapes
/// everything else plus `%`.
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if (0x20..=0x7e).contains(&b) && b != b'%' {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0f));
        }
    }
    out
}

pub(crate) fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => char::from(b'0' + nibble),
        _ => char::from(b'A' + (nibble - 10)),
    }
}
