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

/// Wait until the local queue has room for the next piece of a `len`-byte
/// frame.
///
/// A frame that fits the queue is one piece, as is one within
/// [`whole_frame_limit`]. A piece that fills the queue waits until it is
/// empty. Cutting one to the space left would split later messages at odd
/// places too. With `strict`, no piece passes the send buffer.
///
/// Peer credit is not part of the wait. A stream window smaller than one
/// message still makes progress, since the connection sends what it can.
pub(crate) async fn wait_room(
    send: &mut backend::SendStream,
    len: usize,
    send_buffer: usize,
    strict: bool,
) -> Result<Room, Status> {
    let limit = send.capacity_and_limit().1.min(send_buffer);
    if limit == 0 {
        return Err(zero_send_buffer());
    }
    let piece = if len <= limit || (!strict && len <= whole_frame_limit(limit)) {
        len
    } else {
        limit
    };
    poll_room(send, piece, limit).await?;
    Ok(Room { piece, limit })
}

/// Room in the local queue for one piece of a frame.
pub(crate) struct Room {
    pub(crate) piece: usize,
    limit: usize,
}

impl Room {
    /// After the piece is queued, wait until no more than the send buffer is
    /// left. The call ends, and its byte permit returns, after its last write.
    async fn settle(self, send: &mut backend::SendStream) -> Result<(), Status> {
        // A piece that fits takes no second turn at the connection's lock.
        if self.piece <= self.limit {
            return Ok(());
        }
        poll_room(send, 0, self.limit).await
    }
}

async fn poll_room(
    send: &mut backend::SendStream,
    want: usize,
    limit: usize,
) -> Result<(), Status> {
    match std::future::poll_fn(|cx| send.poll_room(cx, want, limit)).await {
        Some(room) => room.map_err(Status::from_h2_send),
        None => Err(Status::stream_closed()),
    }
}

/// The largest gRPC frame that enters a queue of `limit` bytes in one piece.
///
/// A frame that fits one DATA frame may fill an empty queue up to three times
/// over. Its memory is allocated already, and cutting it costs both ends more
/// system calls and the reader a copy.
fn whole_frame_limit(limit: usize) -> usize {
    limit.max(
        limit
            .saturating_mul(3)
            .min(crate::config::DEFAULT_MAX_FRAME_SIZE as usize),
    )
}

/// Queue one gRPC frame in pieces that the HTTP/2 send budget can hold.
///
/// Try the entire write first, then wait for room.
/// `Bytes` slices share the original allocation.
pub(crate) async fn send_bytes(
    send: &mut backend::SendStream,
    frame: Bytes,
    end: bool,
    send_buffer: usize,
) -> Result<(), Status> {
    send_pieces(send, frame, end, send_buffer, false).await
}

/// Queue the status that ends a response. No piece passes the send buffer, so
/// a deadline can still reset the stream before the last one is queued.
#[cfg(feature = "grpc-web")]
pub(crate) async fn send_last_bytes(
    send: &mut backend::SendStream,
    frame: Bytes,
    send_buffer: usize,
) -> Result<(), Status> {
    send_pieces(send, frame, true, send_buffer, true).await
}

async fn send_pieces(
    send: &mut backend::SendStream,
    mut frame: Bytes,
    end: bool,
    send_buffer: usize,
    strict: bool,
) -> Result<(), Status> {
    if send_buffer == 0 {
        return Err(zero_send_buffer());
    }
    if frame.is_empty() {
        return send.send_data(frame, end).map_err(Status::from_h2_send);
    }
    // Keep the small write synchronous while space remains.
    if frame.len() <= send_buffer {
        match send.try_send_data(frame, end) {
            Ok(result) => return result.map_err(Status::from_h2_send),
            Err(unsent) => frame = unsent,
        }
    }
    while !frame.is_empty() {
        // Only this writer fills the queue, so the room stays free.
        let room = wait_room(send, frame.len(), send_buffer, strict).await?;
        let n = room.piece;
        let last = n == frame.len();
        // Advance the retained tail in place. Two slices would clone its
        // shared owner twice and then immediately release the old tail.
        send.send_data(frame.split_to(n), end && last)
            .map_err(Status::from_h2_send)?;
        room.settle(send).await?;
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

/// Send framed messages, retaining shared payload segments.
///
/// Admit a prefix and one large field together, for each message of a batch.
/// HTTP/2 still splits DATA by the peer's frame and flow limits.
pub(crate) async fn send_frame(
    send: &mut backend::SendStream,
    frame: SegFrame,
    end: bool,
    send_buffer: usize,
) -> Result<(), Status> {
    let segments = frame.into_segments();
    send_segments(send, segments, end, send_buffer).await
}

/// [`send_frame`] for segments that already left their frame.
pub(crate) async fn send_segments(
    send: &mut backend::SendStream,
    segments: impl IntoIterator<Item = Bytes>,
    end: bool,
    send_buffer: usize,
) -> Result<(), Status> {
    let mut segments = segments.into_iter().peekable();
    while let Some(segment) = segments.next() {
        let payload = segments.next_if(|next| is_large_message_pair(&segment, next.len()));
        let end = end && segments.peek().is_none();
        match payload {
            Some(payload) => send_message_pair(send, segment, payload, end, send_buffer).await?,
            None => send_bytes(send, segment, end, send_buffer).await?,
        }
    }
    Ok(())
}

async fn send_message_pair(
    send: &mut backend::SendStream,
    mut prefix: Bytes,
    mut payload: Bytes,
    end: bool,
    send_buffer: usize,
) -> Result<(), Status> {
    let len = prefix.len().saturating_add(payload.len());
    if len <= send_buffer {
        match send.try_send_pair(prefix, payload, end) {
            Ok(result) => return result.map_err(Status::from_h2_send),
            Err(pair) => (prefix, payload) = pair,
        }
    }
    let room = wait_room(send, len, send_buffer, false).await?;
    if let Some(body) = room
        .piece
        .checked_sub(prefix.len())
        .filter(|body| *body > 0)
    {
        let first = payload.split_to(body);
        send.send_pair(prefix, first, end && payload.is_empty())
            .map_err(Status::from_h2_send)?;
        room.settle(send).await?;
        if payload.is_empty() {
            return Ok(());
        }
    } else {
        send_bytes(send, prefix, false, send_buffer).await?;
    }
    send_bytes(send, payload, end, send_buffer).await
}

// A short prefix and one large field of a single uncompressed message.
pub(crate) fn is_large_message_pair(prefix: &[u8], payload_len: usize) -> bool {
    const MAX_PREFIX_LEN: usize = 256;
    if prefix.len() > MAX_PREFIX_LEN || payload_len < pbrs::rt::SHARED_SEND_THRESHOLD {
        return false;
    }
    let Some([0, a, b, c, d]) = prefix
        .first_chunk::<{ crate::codec::HEADER_LEN }>()
        .copied()
    else {
        return false;
    };
    let message_len = usize::try_from(u32::from_be_bytes([a, b, c, d]));
    message_len.is_ok_and(|message_len| {
        message_len.checked_add(crate::codec::HEADER_LEN) == prefix.len().checked_add(payload_len)
    })
}

#[test]
fn two_piece_data_only_groups_one_complete_message() {
    let prefix = [0, 0, 16, 255, 251];
    assert!(is_large_message_pair(&prefix, 1_114_107));
    assert!(!is_large_message_pair(&prefix, 1_114_106));
    assert!(!is_large_message_pair(&prefix, 1_114_108));
    assert!(!is_large_message_pair(&prefix, usize::MAX));
    assert!(!is_large_message_pair(&[1, 0, 16, 255, 251], 1_114_107));
    assert!(!is_large_message_pair(&[0, 0, 0, 4, 0], 1_024));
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
