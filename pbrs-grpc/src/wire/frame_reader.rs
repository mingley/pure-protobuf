//! Inbound reads: frame parsing, message reads, call completion.

use super::headers::{
    GRPC_MESSAGE, GRPC_RETRY_PUSHBACK_MS, GRPC_STATUS, GRPC_STATUS_DETAILS_BIN,
    encoding_not_supported, grpc_encoding, inbound_codec_from_token,
};
use crate::binlog::{CallLogger, Logger};
use crate::codec::{self, CodecMessage, Frame};
use crate::compression::{CompressionAlgorithm, DECODE_LOOKAHEAD_BYTES};
use crate::config::Wire;
use crate::h2_backend::header_pool::{self, OkTrailer, ResponseKind};
use crate::limits::MessageLimits;
use crate::metadata::{self, Metadata};
use crate::rpc_cancel::RpcCancel;
use crate::status::{Code, Pushback, Status, parse_pushback_value};
use crate::stream::{Framed, Streaming};
use crate::transport::{Error as TransportError, RecvStream, h2 as backend};
use crate::workspace::RetainedDecodeLease;
use bytes::{Buf, Bytes, BytesMut};
use futures_util::future::Either;
use http::{HeaderMap, StatusCode};
use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::{Context, Poll};

/// Read `grpc-status` from trailers, falling back to headers for
/// Trailers-Only responses.
pub(crate) fn status_from(headers: &HeaderMap, trailers: Option<&HeaderMap>) -> Status {
    // A lone grpc-status: 0 needs no further parsing.
    if let Some(trailers) = trailers {
        if trailers.len() == 1 {
            if let Some((name, value)) = trailers.iter().next() {
                let bytes = value.as_bytes();
                if name == GRPC_STATUS && bytes == b"0" {
                    return Status::ok();
                }
            }
        }
    }
    // Scan the status block once in place of four hashed lookups.
    // The first status and message win, matching `HeaderMap::get`.
    // Ambiguous pushback values conservatively disable further attempts.
    let pick = |map: &HeaderMap| {
        let mut code = None;
        let mut message = None;
        let mut pushback = None;
        let mut details = None;
        for (name, value) in map.iter() {
            if name == GRPC_STATUS {
                if code.is_none() {
                    code = Some(value.to_str().ok()?.parse::<i32>().ok()?);
                }
            } else if name == GRPC_MESSAGE {
                if message.is_none() {
                    message = value.to_str().ok().map(percent_decode);
                }
            } else if name == GRPC_RETRY_PUSHBACK_MS {
                pushback = Some(if pushback.is_some() {
                    Pushback::DoNotRetry
                } else {
                    value
                        .to_str()
                        .map_or(Pushback::DoNotRetry, parse_pushback_value)
                });
            } else if name == GRPC_STATUS_DETAILS_BIN && details.is_none() {
                details = value.to_str().ok().and_then(metadata::decode_base64);
            }
        }
        let code = code?;
        Some((
            Code::from_i32(code),
            message.unwrap_or_default(),
            pushback,
            details,
        ))
    };
    let found = trailers
        .and_then(|t| pick(t).map(|hit| (hit, t)))
        .or_else(|| pick(headers).map(|hit| (hit, headers)));
    match found {
        Some(((code, message, pushback, details), map)) => {
            let mut status = Status::new(code, message);
            if code != Code::Ok {
                status.set_peer_metadata(Metadata::from_headers(map));
            }
            if let Some(pushback) = pushback {
                status.set_retry_pushback(pushback);
            }
            if let Some(details) = details {
                status.set_details_trailer(details.into());
            }
            status
        }
        None => Status::unknown("missing grpc-status"),
    }
}

// An explicit non-OK wire status can terminate an unfinished response.
// Missing or malformed statuses must not hide a truncated frame.
fn has_error_status(headers: &HeaderMap) -> bool {
    headers
        .get(GRPC_STATUS)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i32>().ok())
        .is_some_and(|code| code != 0)
}

/// Take one DATA chunk and return its receive credit under the same lock.
#[inline(always)]
pub(crate) fn poll_data_released(
    recv: &mut backend::RecvStream,
    cx: &mut Context<'_>,
) -> Poll<Result<Option<Bytes>, Status>> {
    match recv.poll_data_released(cx) {
        Poll::Pending => Poll::Pending,
        Poll::Ready(None) => Poll::Ready(Ok(None)),
        Poll::Ready(Some(Ok(bytes))) => Poll::Ready(Ok(Some(bytes))),
        Poll::Ready(Some(Err(e))) => Poll::Ready(Err(h2_error(e))),
    }
}

#[inline(always)]
pub(crate) fn poll_data_batch_released(
    recv: &mut backend::RecvStream,
    cx: &mut Context<'_>,
    rest: &mut VecDeque<Bytes>,
) -> Poll<Result<Option<Bytes>, Status>> {
    match recv.poll_data_batch_released(cx, rest) {
        Poll::Pending => Poll::Pending,
        Poll::Ready(None) => Poll::Ready(Ok(None)),
        Poll::Ready(Some(Ok(bytes))) => Poll::Ready(Ok(Some(bytes))),
        Poll::Ready(Some(Err(e))) => Poll::Ready(Err(h2_error(e))),
    }
}

pub(crate) async fn next_data_released(
    recv: &mut backend::RecvStream,
) -> Result<Option<Bytes>, Status> {
    poll_fn(|cx| poll_data_released(recv, cx)).await
}

pub(crate) fn h2_error(e: TransportError) -> Status {
    Status::from_h2(e)
}

/// Splits inbound DATA chunks into gRPC frames.
///
/// `carry` precedes `chunk` on the wire. Only the bytes needed to complete a
/// straddling frame enter `carry`; the remainder stays in `chunk`, so following
/// whole frames retain the ordinary shared-buffer path.
///
/// Large identity frames (`>= 64 KiB`) arriving across normal HTTP/2 DATA
/// chunks (`>= 4 KiB`) stage their received `Bytes` segments in `staged` and
/// assemble into `carry` in a single exact-sized pass once the full frame has
/// arrived, avoiding geometric `BytesMut` doublings and intermediate `memcpy`s
/// while never pre-allocating unreceived header claims.
const STAGE_MIN_FRAME_BYTES: usize = 64 * 1024;
const STAGE_MIN_CHUNK_BYTES: usize = 4 * 1024;
const MAX_STAGED_CHUNKS: usize = 1024;
const MAX_RETAINED_SMALL_CARRY_BYTES: usize = 1024 * 1024;

fn shareable_split_payload(payload_len: usize, chunk_len: usize) -> bool {
    // A small body must not retain a much larger trailing chunk.
    const MIN_PAYLOAD_BYTES: usize = 4 * 1024;
    (MIN_PAYLOAD_BYTES..=chunk_len).contains(&payload_len) && chunk_len - payload_len <= payload_len
}

pub(crate) struct FrameReader {
    pub(crate) chunk: Bytes,
    pub(crate) carry: BytesMut,
    staged: VecDeque<Bytes>,
    staged_len: usize,
    staged_frame_len: usize,
    pub(crate) limits: MessageLimits,
}

impl FrameReader {
    pub(crate) fn new(limits: MessageLimits) -> Self {
        Self {
            chunk: Bytes::new(),
            carry: BytesMut::new(),
            staged: VecDeque::new(),
            staged_len: 0,
            staged_frame_len: 0,
            limits,
        }
    }

    /// Release any retained carry/staging capacity once the stream terminates.
    pub(crate) fn release_buffers(&mut self) {
        self.chunk = Bytes::new();
        self.carry = BytesMut::new();
        self.staged = VecDeque::new();
        self.staged_len = 0;
        self.staged_frame_len = 0;
    }

    pub(crate) fn push(&mut self, next: Bytes) {
        if next.is_empty() {
            return;
        }
        if !self.staged.is_empty() {
            let buffered = self.staged_len.saturating_add(self.chunk.len());
            let completes = buffered.saturating_add(next.len()) >= self.staged_frame_len;
            let stays_stageable = self.chunk.len() >= STAGE_MIN_CHUNK_BYTES || completes;
            if self.staged.len() < MAX_STAGED_CHUNKS
                && buffered < self.staged_frame_len
                && stays_stageable
            {
                if !self.chunk.is_empty() {
                    let prev = std::mem::take(&mut self.chunk);
                    self.staged_len = self.staged_len.saturating_add(prev.len());
                    self.staged.push_back(prev);
                }
                self.chunk = next;
                return;
            }
            self.spill_staged_to_carry(next.len());
            self.chunk = next;
            return;
        }
        if !self.chunk.is_empty() {
            if self.carry.is_empty() {
                if let Some(frame_len) = self.stageable_identity_frame_len(next.len()) {
                    let first = std::mem::take(&mut self.chunk);
                    self.staged_len = first.len();
                    self.staged_frame_len = frame_len;
                    self.staged.push_back(first);
                    self.chunk = next;
                    return;
                }
                // The first unconsumed DATA chunk has not entered carry yet.
                // Reserve before copying it: reserving a short suffix after a
                // full-size first chunk would already force Vec's doubling.
                if let Some(frame_len) = self.anticipated_frame_len(next.len()) {
                    if !self.carry.try_reclaim(frame_len) {
                        self.carry = BytesMut::with_capacity(frame_len);
                    }
                } else if self.carry.try_reclaim(MAX_RETAINED_SMALL_CARRY_BYTES + 1) {
                    self.carry = BytesMut::new();
                }
            }
            crate::copy_counts::note_carry(self.chunk.len());
            self.carry.extend_from_slice(&self.chunk);
        }
        self.chunk = next;
    }

    // Skip both staging and advance reservations when the next chunk
    // already holds a contiguous body that can be shared.
    fn fragmented_frame_len(&self, flag: u8, next_len: usize) -> Option<usize> {
        if self.chunk.first() != Some(&flag) {
            return None;
        }
        let encoded = self.chunk.get(1..codec::HEADER_LEN)?;
        let mut length = [0u8; 4];
        length.copy_from_slice(encoded);
        let payload_len = usize::try_from(u32::from_be_bytes(length)).ok()?;
        self.limits.check_decode(payload_len).ok()?;
        let frame_len = codec::HEADER_LEN.checked_add(payload_len)?;
        if self.chunk.len() >= frame_len {
            return None;
        }
        if self.chunk.len() == codec::HEADER_LEN && shareable_split_payload(payload_len, next_len) {
            return None;
        }
        Some(frame_len)
    }

    fn stageable_identity_frame_len(&self, next_len: usize) -> Option<usize> {
        let frame_len = self.fragmented_frame_len(0, next_len)?;
        if frame_len < STAGE_MIN_FRAME_BYTES {
            return None;
        }
        let completes = self.chunk.len().saturating_add(next_len) >= frame_len;
        if next_len < STAGE_MIN_CHUNK_BYTES && !completes {
            return None;
        }
        if self.chunk.len() < STAGE_MIN_CHUNK_BYTES && next_len < STAGE_MIN_CHUNK_BYTES {
            return None;
        }
        Some(frame_len)
    }

    fn spill_staged_to_carry(&mut self, next_len: usize) {
        // At the staging limit the next DATA chunk can also contain
        // complete following frames. Only the current frame enters carry.
        let observed = self
            .staged_len
            .saturating_add(self.chunk.len())
            .saturating_add(next_len)
            .min(self.staged_frame_len);
        if !self.carry.try_reclaim(observed) {
            self.carry = BytesMut::with_capacity(observed);
        }
        while let Some(seg) = self.staged.pop_front() {
            crate::copy_counts::note_carry(seg.len());
            self.carry.extend_from_slice(&seg);
        }
        self.staged_len = 0;
        self.staged_frame_len = 0;
        if !self.chunk.is_empty() {
            crate::copy_counts::note_carry(self.chunk.len());
            self.carry.extend_from_slice(&self.chunk);
            self.chunk = Bytes::new();
        }
    }

    fn assemble_staged_frame(&mut self) -> Result<Option<Frame>, Status> {
        let payload_len = self.staged_frame_len.saturating_sub(codec::HEADER_LEN);
        if self.carry.try_reclaim(payload_len) {
            if self.carry.capacity() > MAX_RETAINED_SMALL_CARRY_BYTES
                && payload_len < self.carry.capacity() / 4
            {
                self.carry = BytesMut::with_capacity(payload_len);
            }
        } else {
            self.carry = BytesMut::with_capacity(payload_len);
        }
        if let Some(first) = self.staged.pop_front() {
            let first_body = first
                .get(codec::HEADER_LEN..)
                .ok_or_else(|| Status::internal("truncated gRPC frame"))?;
            crate::copy_counts::note_carry(first_body.len());
            self.carry.extend_from_slice(first_body);
        }
        while let Some(seg) = self.staged.pop_front() {
            crate::copy_counts::note_carry(seg.len());
            self.carry.extend_from_slice(&seg);
        }
        let from_chunk = self.staged_frame_len.saturating_sub(self.staged_len);
        let tail = self
            .chunk
            .get(..from_chunk)
            .ok_or_else(|| Status::internal("truncated gRPC frame"))?;
        crate::copy_counts::note_carry(tail.len());
        self.carry.extend_from_slice(tail);
        self.chunk.advance(from_chunk);
        self.staged_len = 0;
        self.staged_frame_len = 0;
        Ok(Some(Frame {
            compressed: false,
            payload: self.carry.split().freeze(),
        }))
    }

    // A rejected or incomplete header keeps the existing deferred error path.
    // No claimed capacity is allocated until half the complete frame has
    // actually arrived across the retained chunk and the next DATA chunk.
    fn anticipated_frame_len(&self, next_len: usize) -> Option<usize> {
        let frame_len = self.fragmented_frame_len(1, next_len)?;
        let observed = self.chunk.len().saturating_add(next_len).min(frame_len);
        (frame_len - observed <= observed).then_some(frame_len)
    }

    /// Decode an uncompressed whole frame directly from `self.chunk` without
    /// cloning a `Bytes` slice when the codec does not retain sub-4 KiB slices.
    #[inline]
    pub(crate) fn try_decode_uncompressed_slice<T: CodecMessage>(
        &mut self,
    ) -> Option<Result<Framed<T>, Status>> {
        if !self.staged.is_empty() || !self.carry.is_empty() {
            return None;
        }
        let result = {
            let [0, b0, b1, b2, b3, rest @ ..] = self.chunk.as_ref() else {
                return None;
            };
            let payload_len = match usize::try_from(u32::from_be_bytes([*b0, *b1, *b2, *b3])) {
                Ok(len) => len,
                Err(_) => return Some(Err(Status::internal("message too large"))),
            };
            if !T::prefers_slice_decode(payload_len) {
                return None;
            }
            if let Err(err) = self.limits.check_decode(payload_len) {
                return Some(Err(err));
            }
            let payload = rest.get(..payload_len)?;
            crate::copy_counts::note_chunk_slice(payload_len);
            let frame_len = codec::HEADER_LEN + payload_len;
            (T::decode_payload_slice(payload), frame_len)
        };
        let (decoded, frame_len) = result;
        if self.chunk.len() == frame_len {
            self.chunk = Bytes::new();
        } else {
            self.chunk.advance(frame_len);
        }
        Some(decoded.map(|message| Framed {
            message,
            compressed: false,
        }))
    }

    pub(crate) fn next_frame(&mut self) -> Result<Option<Frame>, Status> {
        if !self.staged.is_empty() {
            if self.staged_len.saturating_add(self.chunk.len()) < self.staged_frame_len {
                return Ok(None);
            }
            return self.assemble_staged_frame();
        }
        if self.carry.is_empty() {
            return codec::pop_from_chunk(&mut self.chunk, self.limits);
        }
        // Complete and validate the header before copying any more payload.
        // No reservation based on a claimed length precedes this validation.
        if self.carry.len() < codec::HEADER_LEN {
            self.copy_chunk_prefix(codec::HEADER_LEN - self.carry.len());
        }
        if let Some(frame) = codec::pop_limited(&mut self.carry, self.limits)? {
            return Ok(Some(frame));
        }
        let Some(encoded_len) = self.carry.get(1..codec::HEADER_LEN) else {
            return Ok(None);
        };
        if self.chunk.is_empty() {
            return Ok(None);
        }
        let mut length = [0u8; 4];
        length.copy_from_slice(encoded_len);
        let payload_len = usize::try_from(u32::from_be_bytes(length))
            .map_err(|_| Status::internal("message too large"))?;
        let frame_len = codec::HEADER_LEN
            .checked_add(payload_len)
            .ok_or_else(|| Status::internal("message too large"))?;
        let needed = frame_len.saturating_sub(self.carry.len());
        if self.carry.len() == codec::HEADER_LEN
            && shareable_split_payload(needed, self.chunk.len())
        {
            // pop_limited validated the flag and length. Only the envelope
            // crossed a DATA boundary, so either coding can share the body.
            let compressed = self.carry.first() == Some(&1);
            // The five-byte header can occupy a short tail of a much
            // larger allocation still shared with a prior message.
            self.carry = BytesMut::new();
            crate::copy_counts::note_chunk_slice(needed);
            return Ok(Some(Frame {
                compressed,
                payload: self.chunk.split_to(needed),
            }));
        }
        let arriving = needed.min(self.chunk.len());
        let observed = self.carry.len() + arriving;
        if self.carry.first() == Some(&1)
            && arriving > self.carry.capacity() - self.carry.len()
            && frame_len - observed <= observed
        {
            // Fragmented input must be contiguous before decoding. Once at
            // least half has actually arrived, grow to its validated length
            // rather than doubling just short of the final few wire bytes.
            // Keep early growth proportional to received bytes: a header
            // alone must not reserve its entire claim, even without a cap.
            // Whole-frame chunks still take the direct shared-byte path.
            self.carry.reserve(needed);
        }
        self.copy_chunk_prefix(needed);
        codec::pop_limited(&mut self.carry, self.limits)
    }

    fn copy_chunk_prefix(&mut self, needed: usize) {
        let count = needed.min(self.chunk.len());
        if count != 0 {
            crate::copy_counts::note_carry(count);
            self.carry
                .extend_from_slice(self.chunk.get(..count).unwrap_or_default());
            self.chunk.advance(count);
        }
    }

    /// A stream that ended mid-frame is a protocol violation, not an
    /// empty message.
    pub(crate) fn finish(&self) -> Result<(), Status> {
        if self.chunk.is_empty() && self.carry.is_empty() && self.staged.is_empty() {
            Ok(())
        } else {
            Err(Status::internal("truncated gRPC frame"))
        }
    }
}

const MAX_UNARY_DECODE_SCRATCH_BYTES: usize = 64 * 1024;

thread_local! {
    static UNARY_DECODE_SCRATCH: std::cell::Cell<Vec<u8>> =
        const { std::cell::Cell::new(Vec::new()) };
}

pub(crate) fn decode_frame<T: CodecMessage>(
    frame: Frame,
    limits: MessageLimits,
    accept_gzip: bool,
    codec: Option<CompressionAlgorithm>,
) -> Result<Framed<T>, Status> {
    let message = if frame.compressed {
        // gRPC compression requires INTERNAL for flag one without a named,
        // non-identity coding; accepting it as gzip hides a negotiation error.
        let codec = codec.ok_or_else(|| {
            Status::internal("compressed-flag set without a non-identity grpc-encoding")
        })?;
        if !accept_gzip {
            return Err(encoding_not_supported(false));
        }
        let scratch = UNARY_DECODE_SCRATCH.with(|slot| slot.take());
        let raw = codec.decode_limited_into(&frame.payload, limits, scratch)?;
        let mut payload = Bytes::from(raw);
        let message = T::decode_payload_reusable(&mut payload)?;
        if payload.is_empty() {
            if let Ok(reclaimed) = payload.try_into_mut() {
                let mut buf = Vec::from(reclaimed);
                if buf.capacity() > 0 && buf.capacity() <= MAX_UNARY_DECODE_SCRATCH_BYTES {
                    buf.clear();
                    UNARY_DECODE_SCRATCH.with(|slot| {
                        let existing = slot.take();
                        if buf.capacity() >= existing.capacity() {
                            slot.set(buf);
                        } else {
                            slot.set(existing);
                        }
                    });
                }
            }
        }
        message
    } else {
        T::decode_payload(frame.payload)?
    };
    Ok(Framed {
        message,
        compressed: frame.compressed,
    })
}

/// A retained allocation is charged only while idle between messages. Fields
/// drop in this order, so the allocation is freed before its lease is released.
struct DecodedWorkspace {
    buffer: Vec<u8>,
    lease: Option<RetainedDecodeLease>,
}

impl DecodedWorkspace {
    fn take_buffer(&mut self) -> Vec<u8> {
        let buffer = std::mem::take(&mut self.buffer);
        // The allocation is now active decode memory, governed by message
        // limits. The retention budget applies again only after validation.
        self.lease = None;
        buffer
    }
}

fn decode_stream_frame<T: CodecMessage>(
    frame: Frame,
    limits: MessageLimits,
    accept_gzip: bool,
    codec: Option<CompressionAlgorithm>,
    workspace: &mut Option<Box<DecodedWorkspace>>,
) -> Result<Framed<T>, Status> {
    if !frame.compressed {
        return decode_frame(frame, limits, accept_gzip, codec);
    }
    let result = (|| {
        let codec = codec.ok_or_else(|| {
            Status::internal("compressed-flag set without a non-identity grpc-encoding")
        })?;
        if !accept_gzip {
            return Err(encoding_not_supported(false));
        }
        let output = workspace
            .as_mut()
            .map_or_else(Vec::new, |workspace| workspace.take_buffer());
        let raw = codec.decode_limited_into(&frame.payload, limits, output)?;
        // Cold output within the initial decode lookahead has little growth
        // to amortize. Keep its ordinary codec ownership path, avoiding cache
        // metadata, a workspace Box and retention atomics. Existing workspaces
        // still serve later short or empty messages in a mixed-size stream.
        if workspace.is_none() && raw.len() <= DECODE_LOOKAHEAD_BYTES {
            return T::decode_payload(Bytes::from(raw)).map(|message| Framed {
                message,
                compressed: true,
            });
        }
        let mut payload = Bytes::from(raw);
        let message = T::decode_payload_reusable(&mut payload)?;
        // A codec may move, split or retain its input. Reclaim only a fully
        // consumed cursor whose backing allocation is still exclusively ours.
        let retained = payload
            .is_empty()
            .then(|| payload.try_into_mut().ok())
            .flatten()
            .map(Vec::from)
            .and_then(|buffer| {
                RetainedDecodeLease::try_acquire(buffer.capacity()).map(|lease| (buffer, lease))
            });
        if let Some((buffer, lease)) = retained {
            if let Some(workspace) = workspace {
                workspace.buffer = buffer;
                workspace.lease = Some(lease);
            } else {
                *workspace = Some(Box::new(DecodedWorkspace {
                    buffer,
                    lease: Some(lease),
                }));
            }
        } else {
            *workspace = None;
        }
        Ok(Framed {
            message,
            compressed: true,
        })
    })();
    if result.is_err() {
        *workspace = None;
    }
    result
}

/// Only client reads have a local cancellation signal and a final gRPC status.
#[derive(Clone, Copy)]
pub(crate) struct UnaryResponse<'a> {
    cancel: &'a RpcCancel,
    prefer_error_trailer: bool,
}

// A synchronous codec may cancel the call and still return a value or a
// status from a different RPC. Check before accepting either result, while
// the outer cancellation waiter cannot be polled. No peer trailer has won yet.
fn finish_decode<T>(
    decoded: Result<Framed<T>, Status>,
    response: Option<UnaryResponse<'_>>,
) -> Result<Framed<T>, Status> {
    if response.is_some_and(|r| r.cancel.is_cancelled()) {
        return Err(Status::cancelled());
    }
    decoded.map_err(Status::into_application_error)
}

/// Read the single message of a unary request or response.
///
/// An absent message remains `None`, distinct from a framed zero-length
/// protobuf message. More than one message is a protocol violation.
pub(crate) async fn read_one_message<T: CodecMessage>(
    recv: &mut backend::RecvStream,
    limits: MessageLimits,
    accept_gzip: bool,
    codec: Option<CompressionAlgorithm>,
    tap: Option<&CallLogger>,
    response: Option<UnaryResponse<'_>>,
) -> Result<Option<Framed<T>>, Status> {
    let mut reader = FrameReader::new(limits);
    let mut found: Option<Framed<T>> = None;
    while let Some(chunk) = next_data_released(recv).await? {
        reader.push(chunk);
        if tap.is_none() && found.is_none() {
            if let Some(res) = reader.try_decode_uncompressed_slice::<T>() {
                found = Some(finish_decode(res, response)?);
            }
        }
        while let Some(frame) = reader.next_frame()? {
            if found.is_some() {
                return Err(Status::internal("unary rpc received more than one message"));
            }
            if let Some(tap) = tap {
                tap.log_read(&frame.payload);
                // The synchronous ServerMessage callback can outlive a caller
                // cancellation. Stop before decoding or selecting a queued trailer.
                if response.is_some_and(|r| r.cancel.is_cancelled()) {
                    return Err(Status::cancelled());
                }
            }
            let decoded = decode_frame(frame, reader.limits, accept_gzip, codec);
            found = Some(finish_decode(decoded, response)?);
        }
    }
    if let Err(framing_error) = reader.finish() {
        if response.is_some_and(|r| r.prefer_error_trailer) {
            if let Some(trailers) = read_trailers(recv).await? {
                if has_error_status(&trailers) {
                    return Err(status_from(&trailers, Some(&trailers)));
                }
            }
        }
        return Err(framing_error);
    }
    // A clean unary-request end is the client's half-close. Response reads
    // end in a trailer, logged by the caller.
    if let Some(tap) = tap.filter(|tap| matches!(tap.role(), Logger::Server)) {
        tap.log_half_close();
    }
    Ok(found)
}

/// Drain trailers so the HTTP/2 stream closes cleanly.
pub(crate) async fn read_trailers(
    recv: &mut backend::RecvStream,
) -> Result<Option<HeaderMap>, Status> {
    recv.trailers().await.map_err(h2_error)
}

type PollFrame<T> =
    fn(&mut WireStream<T>, &mut Context<'_>) -> Poll<Result<Option<Framed<T>>, Status>>;

/// Whether a stream must obtain status from trailers or already has an OK
/// status in the initial response headers.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum StatusRequirement {
    Optional,
    Trailers,
    // A non-200 response can supply a provisional OK before DATA.
    InitialOk,
    // Validated OK in END_STREAM headers. No body or trailers remain.
    TrailersOnlyOk,
}

/// An inbound message stream, decoded straight off its HTTP/2 stream.
///
/// There is no pump task and no intermediate queue: reading a message reads the
/// wire. That removes a task hop and a copy per message, and makes backpressure
/// exact, because a reader that stops reading stops releasing HTTP/2 capacity
/// and the peer stalls at the window.
pub(crate) struct WireStream<T> {
    recv: backend::RecvStream,
    reader: FrameReader,
    ready_chunks: VecDeque<Bytes>,
    /// Bind the whole read loop where `T: CodecMessage` is known. This keeps
    /// [`Streaming`] unconstrained and lets each codec inline its slice policy.
    poll_frame: PollFrame<T>,
    /// Allocated only after a codec actually relinquishes a reusable buffer.
    workspace: Option<Box<DecodedWorkspace>>,
    accept_gzip: bool,
    codec: Option<CompressionAlgorithm>,
    /// When the RPC's deadline expires. A deadline has to reach the reads, not
    /// just the call setup: a server that answers with headers and then goes
    /// quiet would otherwise hang the reader forever.
    deadline: Option<tokio::time::Instant>,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    ended: bool,
    trailers_done: bool,
    /// Requests may half-close without status; responses normally require a
    /// status in trailers unless the initial response already supplied OK.
    status_requirement: StatusRequirement,
    // Only an explicit peer error in the final trailers can cost retry credit.
    peer_error: bool,
    retry_throttle: Option<crate::service_config::CallRetryThrottle>,
    trailers: Metadata,
    tap: Option<CallLogger>,
}

impl<T: CodecMessage> WireStream<T> {
    pub(crate) fn new(
        recv: backend::RecvStream,
        limits: MessageLimits,
        deadline: Option<tokio::time::Instant>,
        accept_gzip: bool,
        codec: Option<CompressionAlgorithm>,
        tap: Option<CallLogger>,
    ) -> Self {
        Self::with_status(
            recv,
            limits,
            deadline,
            accept_gzip,
            codec,
            tap,
            StatusRequirement::Optional,
        )
    }

    fn with_status(
        recv: backend::RecvStream,
        limits: MessageLimits,
        deadline: Option<tokio::time::Instant>,
        accept_gzip: bool,
        codec: Option<CompressionAlgorithm>,
        tap: Option<CallLogger>,
        status_requirement: StatusRequirement,
    ) -> Self {
        Self {
            recv,
            reader: FrameReader::new(limits),
            ready_chunks: VecDeque::new(),
            poll_frame: Self::poll_next_inner,
            workspace: None,
            accept_gzip,
            codec,
            deadline,
            // Keep the absolute deadline for cancel_read, even if the response
            // is already complete and needs no read timer.
            sleep: deadline
                .filter(|_| status_requirement != StatusRequirement::TrailersOnlyOk)
                .map(|at| Box::pin(tokio::time::sleep_until(at))),
            ended: false,
            trailers_done: false,
            status_requirement,
            peer_error: false,
            retry_throttle: None,
            trailers: Metadata::new(),
            tap,
        }
    }
}

impl<T> WireStream<T> {
    pub(crate) fn ended_in_headers(&self) -> bool {
        self.status_requirement == StatusRequirement::TrailersOnlyOk
    }

    pub(crate) fn bind_retry_throttle(
        &mut self,
        throttle: crate::service_config::CallRetryThrottle,
    ) {
        if self.ended_in_headers() {
            // The successful END_STREAM headers already carry final status.
            throttle.success();
        } else {
            self.retry_throttle = Some(throttle);
        }
    }

    pub(crate) fn account_terminal(&mut self, result: &Result<Option<Framed<T>>, Status>) {
        match result {
            Ok(Some(_)) => {}
            Ok(None) => {
                // The reader accepted a clean end after checking cancellation.
                // A later trailers() call only retrieves the saved metadata.
                self.deadline = None;
                if let Some(throttle) = self.retry_throttle.take() {
                    throttle.success();
                }
            }
            Err(status) => {
                // Any error consumes the observer: a later trailers() poll
                // may encounter EOF after an error has already been delivered.
                if let Some(throttle) = self.retry_throttle.take() {
                    if self.peer_error {
                        throttle.failure_allows_retry(status);
                    }
                }
            }
        }
    }

    /// Release retained decode memory while trailers may still be pending.
    pub(crate) fn release_workspace(&mut self) {
        self.workspace = None;
    }

    /// Release all retained decode, framing, and timer state once the stream
    /// reaches a terminal outcome, even if the caller holds onto `Streaming`.
    pub(crate) fn release_terminal(&mut self) {
        self.workspace = None;
        self.sleep = None;
        self.ready_chunks = VecDeque::new();
        self.reader.release_buffers();
    }

    /// Whether DATA and trailers have both been consumed, so a Drop must
    /// not RST a finished RPC.
    pub(crate) fn finished(&self) -> bool {
        self.trailers_done
    }

    /// Preserve deadline precedence when a local cancellation bypasses the
    /// asynchronous HTTP/2 reset that normally supplies the read error.
    pub(crate) fn cancel_read(&mut self) -> Status {
        self.retry_throttle.take();
        self.release_terminal();
        if self
            .deadline
            .is_some_and(|at| tokio::time::Instant::now() >= at)
        {
            Status::deadline_exceeded()
        } else {
            Status::cancelled()
        }
    }

    pub(crate) fn poll_next(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Option<Framed<T>>, Status>> {
        if self.ended_in_headers() {
            // The upload timer can reset the send half before this first read.
            // Neither that reset nor elapsed time can change the accepted OK.
            self.trailers_done = true;
            return Poll::Ready(Ok(None));
        }
        if let Some(at) = self.deadline {
            if tokio::time::Instant::now() >= at {
                self.release_terminal();
                return Poll::Ready(Err(Status::deadline_exceeded()));
            }
            if let Some(sleep) = &mut self.sleep {
                if sleep.as_mut().poll(cx).is_ready() {
                    self.release_terminal();
                    return Poll::Ready(Err(Status::deadline_exceeded()));
                }
            }
        }
        let result = (self.poll_frame)(self, cx);
        if matches!(result, Poll::Ready(Err(_)) | Poll::Ready(Ok(None))) {
            self.release_terminal();
        }
        match result {
            Poll::Ready(Err(status))
                if matches!(status.code(), Code::Unavailable | Code::Cancelled)
                    && self
                        .deadline
                        .is_some_and(|at| tokio::time::Instant::now() >= at)
                    // A trailer callback can cross expiry after the peer status
                    // was selected. Keep deadline precedence for transport resets.
                    && !(self.trailers_done && status.is_peer_error()) =>
            {
                self.peer_error = false;
                Poll::Ready(Err(Status::deadline_exceeded()))
            }
            other => other,
        }
    }

    fn poll_next_inner(&mut self, cx: &mut Context<'_>) -> Poll<Result<Option<Framed<T>>, Status>>
    where
        T: CodecMessage,
    {
        loop {
            if self.tap.is_none() {
                if let Some(res) = self.reader.try_decode_uncompressed_slice::<T>() {
                    return Poll::Ready(res.map(Some));
                }
            }
            match self.reader.next_frame() {
                Err(e) => return Poll::Ready(Err(e)),
                Ok(Some(frame)) => {
                    if let Some(tap) = &self.tap {
                        tap.log_read(&frame.payload);
                    }
                    return Poll::Ready(
                        decode_stream_frame::<T>(
                            frame,
                            self.reader.limits,
                            self.accept_gzip,
                            self.codec,
                            &mut self.workspace,
                        )
                        .map(Some),
                    );
                }
                Ok(None) => {}
            }
            if let Some(chunk) = self.ready_chunks.pop_front() {
                self.reader.push(chunk);
                continue;
            }
            if self.ended {
                if self.trailers_done {
                    return Poll::Ready(Ok(None));
                }
                return match self.poll_finish_trailers(cx) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(Ok(())) => {
                        self.trailers_done = true;
                        Poll::Ready(Ok(None))
                    }
                    Poll::Ready(Err(e)) => {
                        self.trailers_done = true;
                        Poll::Ready(Err(e))
                    }
                };
            }
            match poll_data_batch_released(&mut self.recv, cx, &mut self.ready_chunks) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Ready(Ok(Some(chunk))) => {
                    self.reader.push(chunk);
                }
                Poll::Ready(Ok(None)) => {
                    self.ended = true;
                    self.release_workspace();
                    if self.status_requirement == StatusRequirement::Optional {
                        if let Err(e) = self.reader.finish() {
                            return Poll::Ready(Err(e));
                        }
                    }
                    // A clean request-stream end is the client's half-close.
                    // Response streams end in a trailer instead.
                    if let Some(tap) = self
                        .tap
                        .as_ref()
                        .filter(|tap| matches!(tap.role(), Logger::Server))
                    {
                        tap.log_half_close();
                    }
                }
            }
        }
    }

    fn poll_finish_trailers(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Status>> {
        match self.recv.poll_trailers(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(e)) => {
                let status = h2_error(e);
                self.log_response_trailer(&status);
                Poll::Ready(Err(status))
            }
            Poll::Ready(Ok(None)) => {
                if self.status_requirement == StatusRequirement::Trailers {
                    let status = self
                        .reader
                        .finish()
                        .err()
                        .unwrap_or_else(|| Status::unknown("missing grpc-status"));
                    self.log_response_trailer(&status);
                    Poll::Ready(Err(status))
                } else if self.status_requirement == StatusRequirement::InitialOk {
                    if let Err(status) = self.reader.finish() {
                        self.log_response_trailer(&status);
                        return Poll::Ready(Err(status));
                    }
                    self.log_response_trailer(&Status::ok());
                    Poll::Ready(Ok(()))
                } else {
                    self.log_response_trailer(&Status::from_code(Code::Ok));
                    Poll::Ready(Ok(()))
                }
            }
            Poll::Ready(Ok(Some(map))) => {
                // Classify the success block once for status and metadata.
                let ok = header_pool::ok_trailer_kind(&map);
                let mut status = if ok.is_some()
                    || (self.status_requirement == StatusRequirement::InitialOk
                        && !map.contains_key(GRPC_STATUS))
                {
                    Status::ok()
                } else {
                    status_from(&map, Some(&map))
                };
                if self.retry_throttle.is_some() && status.code() != Code::Ok {
                    self.peer_error = has_error_status(&map);
                }
                if self.status_requirement != StatusRequirement::Optional {
                    if let Err(framing_error) = self.reader.finish() {
                        if self.status_requirement == StatusRequirement::InitialOk
                            || !has_error_status(&map)
                        {
                            self.peer_error = false;
                            status = framing_error;
                        }
                    }
                }
                self.trailers = metadata_from_trailers(map, ok);
                self.log_response_trailer(&status);
                if status.code() == Code::Ok {
                    Poll::Ready(Ok(()))
                } else {
                    Poll::Ready(Err(status))
                }
            }
        }
    }

    /// Log the response trailer exactly once, when this stream reads
    /// responses. Request streams end in a half-close instead.
    fn log_response_trailer(&self, status: &Status) {
        if let Some(tap) = self
            .tap
            .as_ref()
            .filter(|tap| matches!(tap.role(), Logger::Client))
        {
            tap.log_trailer(&self.trailers, status);
        }
    }

    /// Trailing metadata, available once the stream has ended.
    pub(crate) fn trailers(&self) -> &Metadata {
        &self.trailers
    }
}

/// Refuse a reply coding this channel will not inflate.
///
/// A coding the registry does not know is refused even when inbound
/// compression is on: failing the gunzip with `Internal` would hide a
/// negotiation bug as a data error. A known coding is refused only when
/// the channel opted out of inbound compression.
pub(crate) fn refuse_encoding_reply(token: Option<&str>, accept_gzip: bool) -> Result<(), Status> {
    let Some(token) = token else {
        return Ok(());
    };
    if CompressionAlgorithm::parse(token).is_none() {
        #[cfg(feature = "zstd")]
        let accepted = "identity, gzip, deflate, and zstd";
        #[cfg(not(feature = "zstd"))]
        let accepted = "identity, gzip, and deflate";
        return Err(Status::unimplemented(format!(
            "grpc-encoding {token} not supported; this client accepts {accepted}"
        )));
    }
    if !accept_gzip {
        return Err(Status::unimplemented(
            "grpc-encoding not supported; this client accepts identity",
        ));
    }
    Ok(())
}

/// Map a non-200 response without waiting on an arbitrary error body.
///
/// An explicit grpc-status in the initial headers takes precedence, including
/// malformed values, which retain the normal UNKNOWN parsing result. This
/// cannot observe a status delivered only in later HTTP trailers.
#[cold]
#[inline(never)]
pub(crate) fn status_from_http_error(http_status: StatusCode, headers: &HeaderMap) -> Status {
    if let Some(value) = headers.get(GRPC_STATUS) {
        let mut status = status_from(headers, None);
        if value
            .to_str()
            .ok()
            .and_then(|raw| raw.parse::<i32>().ok())
            .is_none()
        {
            *status.metadata_mut() = Metadata::from_headers(headers);
        }
        return status;
    }

    let code = match http_status {
        StatusCode::BAD_REQUEST => Code::Internal,
        StatusCode::UNAUTHORIZED => Code::Unauthenticated,
        StatusCode::FORBIDDEN => Code::PermissionDenied,
        StatusCode::NOT_FOUND => Code::Unimplemented,
        StatusCode::TOO_MANY_REQUESTS
        | StatusCode::BAD_GATEWAY
        | StatusCode::SERVICE_UNAVAILABLE
        | StatusCode::GATEWAY_TIMEOUT => Code::Unavailable,
        _ => Code::Unknown,
    };
    let mut status = Status::new(code, format!("http {http_status}"));
    status.set_peer_metadata(Metadata::from_headers(headers));
    status
}

struct PreparedUnary {
    parts: http::response::Parts,
    body: backend::RecvStream,
    codec: Option<crate::compression::CompressionAlgorithm>,
    stock_response: Option<ResponseKind>,
    encoding: Option<String>,
}

fn prepare_unary(
    response: http::Response<backend::RecvStream>,
    accept_gzip: bool,
    mut tap: Option<&CallLogger>,
) -> Result<(PreparedUnary, Option<&CallLogger>), Status> {
    if response.status() != StatusCode::OK {
        let status = status_from_http_error(response.status(), response.headers());
        if status.code() != Code::Ok {
            if let Some(tap) = tap {
                tap.log_trailer_from(status.metadata(), &status, || response.body().tcp_peer());
            }
            return Err(status);
        }
    }
    let (parts, body) = response.into_parts();
    if body.is_end_stream() {
        let status = status_from(&parts.headers, None);
        if let Some(tap) = tap.take() {
            tap.log_trailer_from(
                &Metadata::from_owned_headers(parts.headers.clone()),
                &status,
                || body.tcp_peer(),
            );
        }
        if status.code() != Code::Ok {
            return Err(status);
        }
    }
    if let Some(tap) = tap {
        tap.log_server_header_from(&Metadata::from_owned_headers(parts.headers.clone()), || {
            body.tcp_peer()
        });
    }
    let stock_response = header_pool::response_kind(&parts.headers);
    let encoding = if stock_response.is_some() {
        None
    } else {
        grpc_encoding(&parts.headers).map(str::to_owned)
    };
    if let Err(status) = refuse_encoding_reply(encoding.as_deref(), accept_gzip) {
        if let Some(tap) = tap {
            tap.log_trailer(&Metadata::new(), &status);
        }
        return Err(status);
    }
    let codec = inbound_codec_from_token(encoding.as_deref());
    Ok((
        PreparedUnary {
            parts,
            body,
            codec,
            stock_response,
            encoding,
        },
        tap,
    ))
}

pub(crate) fn finish_unary<Resp: CodecMessage>(
    response: http::Response<backend::RecvStream>,
    wire: &Wire,
    tap: Option<&CallLogger>,
    cancel: &RpcCancel,
) -> impl Future<Output = Result<crate::request::Response<Resp>, Status>> {
    match prepare_unary(response, wire.accept_gzip, tap) {
        Err(status) => Either::Left(std::future::ready(Err(status))),
        Ok((prepared, tap)) => Either::Right(complete_unary::<Resp>(prepared, wire, tap, cancel)),
    }
}

async fn complete_unary<Resp: CodecMessage>(
    prepared: PreparedUnary,
    wire: &Wire,
    tap: Option<&CallLogger>,
    cancel: &RpcCancel,
) -> Result<crate::request::Response<Resp>, Status> {
    let PreparedUnary {
        parts,
        mut body,
        codec,
        stock_response,
        encoding,
    } = prepared;
    let non_200_initial_ok = parts.status != StatusCode::OK;
    let framed = read_one_message::<Resp>(
        &mut body,
        wire.limits,
        wire.accept_gzip,
        codec,
        tap,
        Some(UnaryResponse {
            cancel,
            prefer_error_trailer: !non_200_initial_ok,
        }),
    )
    .await;
    let framed = match framed {
        Ok(framed) => framed,
        Err(status) => {
            // A local cancellation already has its own event.
            if let Some(tap) = tap {
                if status.code() != Code::Cancelled
                    || !cancel.is_cancelled()
                    || status.is_peer_error()
                {
                    tap.log_trailer(status.metadata(), &status);
                }
            }
            return Err(status);
        }
    };
    let trailers = match read_trailers(&mut body).await {
        Ok(trailers) => trailers,
        Err(status) => {
            if let Some(tap) = tap {
                tap.log_trailer(&Metadata::new(), &status);
            }
            return Err(status);
        }
    };
    let (status, trailers_md) = match trailers {
        Some(map) => {
            let ok = header_pool::ok_trailer_kind(&map);
            let status = if ok.is_some() {
                Status::ok()
            } else if non_200_initial_ok {
                if map.contains_key(GRPC_STATUS) {
                    status_from(&map, Some(&map))
                } else {
                    status_from(&parts.headers, None)
                }
            } else {
                status_from(&parts.headers, Some(&map))
            };
            let trailers_md = metadata_from_trailers(map, ok);
            (status, trailers_md)
        }
        None => (status_from(&parts.headers, None), Metadata::new()),
    };
    let status = if status.code() == Code::Ok && framed.is_none() {
        Status::internal("Missing response message.")
    } else {
        status
    };
    let header_md = metadata_from_response(parts.headers, stock_response);
    if let Some(tap) = tap {
        tap.log_trailer(&trailers_md, &status);
    }
    if status.code() != Code::Ok {
        return Err(status);
    }
    let framed = framed.ok_or_else(|| Status::internal("Missing response message."))?;
    Ok(crate::request::Response::from_parts_compress(
        framed.message,
        header_md,
        trailers_md,
        framed.compressed,
    )
    .with_encoding(encoding))
}

pub(crate) fn finish_stream<Resp: CodecMessage + Send + 'static>(
    response: http::Response<backend::RecvStream>,
    limits: MessageLimits,
    deadline: Option<tokio::time::Instant>,
    accept_gzip: bool,
    mut tap: Option<CallLogger>,
) -> Result<crate::request::Response<Streaming<Resp>>, Status> {
    let mut non_200_initial_ok = false;
    if response.status() != StatusCode::OK {
        let status = status_from_http_error(response.status(), response.headers());
        if status.code() != Code::Ok {
            if let Some(tap) = &tap {
                tap.log_trailer_from(status.metadata(), &status, || response.body().tcp_peer());
            }
            return Err(status);
        }
        non_200_initial_ok = true;
    }
    let (parts, body) = response.into_parts();
    let trailers_only = body.is_end_stream();
    if trailers_only {
        // Trailers-Only: the status is in the headers and there is no stream.
        let status = status_from(&parts.headers, None);
        // A queued head can be ready before the timer driver runs. Select
        // success against the clock here, before invoking an inline logger.
        if status.code() == Code::Ok && deadline.is_some_and(|at| tokio::time::Instant::now() >= at)
        {
            return Err(Status::deadline_exceeded());
        }
        if let Some(tap) = tap.take() {
            tap.log_trailer_from(
                &Metadata::from_owned_headers(parts.headers.clone()),
                &status,
                || body.tcp_peer(),
            );
        }
        if status.code() != Code::Ok {
            return Err(status);
        }
    }
    // Neither cached response shape carries grpc-encoding.
    let stock_response = header_pool::response_kind(&parts.headers);
    let encoding_token = if stock_response.is_some() {
        None
    } else {
        grpc_encoding(&parts.headers)
    };
    if let Err(status) = refuse_encoding_reply(encoding_token, accept_gzip) {
        if let Some(tap) = &tap {
            tap.log_server_header_from(
                &Metadata::from_owned_headers(parts.headers.clone()),
                || body.tcp_peer(),
            );
            tap.log_trailer(&Metadata::new(), &status);
        }
        return Err(status);
    }
    let encoding = encoding_token.map(str::to_owned);
    let codec = inbound_codec_from_token(encoding_token);
    let header_md = metadata_from_response(parts.headers, stock_response);
    if let Some(tap) = &tap {
        tap.log_server_header_from(&header_md, || body.tcp_peer());
    }
    let requirement = if trailers_only {
        StatusRequirement::TrailersOnlyOk
    } else if non_200_initial_ok {
        StatusRequirement::InitialOk
    } else {
        StatusRequirement::Trailers
    };
    let stream = WireStream::<Resp>::with_status(
        body,
        limits,
        deadline,
        accept_gzip,
        codec,
        tap,
        requirement,
    );
    Ok(crate::request::Response::from_parts(
        Streaming::from_wire(stream),
        header_md,
        Metadata::new(),
    )
    .with_encoding(encoding))
}

fn metadata_from_response(map: HeaderMap, stock: Option<ResponseKind>) -> Metadata {
    if let Some(kind) = stock {
        header_pool::recycle_received_response(map, kind);
        Metadata::new()
    } else {
        Metadata::from_owned_headers(map)
    }
}

fn metadata_from_trailers(map: HeaderMap, ok: Option<OkTrailer>) -> Metadata {
    if let Some(kind) = ok {
        header_pool::recycle_received_ok_trailer(map, kind);
        Metadata::new()
    } else {
        Metadata::from_owned_headers(map)
    }
}

pub(crate) fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    if !bytes.contains(&b'%') {
        return s.to_owned();
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'%' {
            let hi = bytes.get(i + 1).copied().and_then(hex_value);
            let lo = bytes.get(i + 2).copied().and_then(hex_value);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_response_pool_preserves_metadata_and_limits_retention() {
        use http::HeaderValue;

        let mut map = HeaderMap::new();
        map.insert("content-type", HeaderValue::from_static("application/grpc"));
        let kind = header_pool::response_kind(&map);
        assert_eq!(kind, Some(ResponseKind::Bare));
        assert!(metadata_from_response(map, kind).is_empty());
        let mut map = header_pool::take_matching_response(ResponseKind::Bare).unwrap();

        map.get_mut("content-type").unwrap().set_sensitive(true);
        assert_eq!(header_pool::response_kind(&map), None);
        map.get_mut("content-type").unwrap().set_sensitive(false);
        map.insert("x-context", HeaderValue::from_static("kept"));
        let kind = header_pool::response_kind(&map);
        assert_eq!(kind, None);
        assert_eq!(
            metadata_from_response(map, kind).get("x-context"),
            Some("kept")
        );

        let mut large = HeaderMap::with_capacity(64);
        large.insert("content-type", HeaderValue::from_static("application/grpc"));
        let kind = header_pool::response_kind(&large);
        assert_eq!(kind, Some(ResponseKind::Bare));
        assert!(metadata_from_response(large, kind).is_empty());
        assert!(header_pool::take_matching_response(ResponseKind::Bare).is_none());
    }

    fn framed(payload: &[u8]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(codec::HEADER_LEN + payload.len());
        buf.push(0);
        buf.extend_from_slice(
            &u32::try_from(payload.len())
                .expect("test len fits u32")
                .to_be_bytes(),
        );
        buf.extend_from_slice(payload);
        buf
    }

    #[test]
    fn empty_message_ok_trailer_preserves_metadata_and_binary_log() {
        use crate::binlog::{BinaryLogFilter, BinaryLogger, Payload, Trailer, VecSink};
        use std::sync::Arc;

        let mut map = header_pool::make_stock(header_pool::Slot::Trailers);
        map.insert("grpc-message", http::HeaderValue::from_static(""));
        let parsed = status_from(&HeaderMap::new(), Some(&map));
        assert_eq!(parsed.code(), Code::Ok);
        assert_eq!(parsed.message(), "");
        let original = Metadata::from_headers(&map);
        let kind = header_pool::ok_trailer_kind(&map);
        assert_eq!(kind, Some(OkTrailer::EmptyMessage));
        let recycled = metadata_from_trailers(map, kind);
        assert!(recycled.is_empty());
        assert_eq!(recycled.get_raw("grpc-message"), None);
        assert!(header_pool::take_matching_ok_trailer(OkTrailer::EmptyMessage).is_some());

        let sink = Arc::new(VecSink::new());
        let logger = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
        for (metadata, status) in [(&original, parsed), (&recycled, Status::ok())] {
            let call = logger
                .start_call("/test.Echo/Call", Logger::Client)
                .unwrap();
            call.log_trailer(metadata, &status);
        }
        let records = sink.records();
        assert_eq!(records.len(), 2);
        for record in records {
            assert_eq!(
                record.entry.payload,
                Some(Payload::Trailer(Trailer::default()))
            );
            assert!(!record.entry.payload_truncated);
        }
    }

    #[test]
    fn pushback_values_are_parsed_from_headers_and_trailers() {
        use http::HeaderValue;
        use std::time::Duration;

        let cases: &[(&[u8], Pushback)] = &[
            (b"-1", Pushback::DoNotRetry),
            (b"-2", Pushback::DoNotRetry),
            (b"-2147483648", Pushback::DoNotRetry),
            (b"-2147483649", Pushback::DoNotRetry),
            (b"garbage", Pushback::DoNotRetry),
            (b"", Pushback::DoNotRetry),
            (b"\xff", Pushback::DoNotRetry),
            (b"2147483648", Pushback::DoNotRetry),
            (b"0", Pushback::Delay(Duration::ZERO)),
            (b"00", Pushback::DoNotRetry),
            (b"+0", Pushback::DoNotRetry),
            (b"-0", Pushback::DoNotRetry),
            (b"0001", Pushback::DoNotRetry),
            (b"+1", Pushback::DoNotRetry),
            (
                b"2147483647",
                Pushback::Delay(Duration::from_millis(2_147_483_647)),
            ),
        ];
        for &(raw, expected) in cases {
            let mut block = HeaderMap::new();
            block.insert(GRPC_STATUS, HeaderValue::from_static("14"));
            block.insert(
                GRPC_RETRY_PUSHBACK_MS,
                HeaderValue::from_bytes(raw).expect("valid HTTP header bytes"),
            );
            for trailers in [false, true] {
                let empty = HeaderMap::new();
                let status = if trailers {
                    status_from(&empty, Some(&block))
                } else {
                    status_from(&block, None)
                };
                assert_eq!(status.code(), Code::Unavailable);
                assert_eq!(
                    status.retry_pushback(),
                    Some(expected),
                    "raw={raw:?}, trailers={trailers}"
                );
            }
        }

        let mut block = HeaderMap::new();
        block.insert(GRPC_STATUS, HeaderValue::from_static("14"));
        for (first, second) in [("0", "1"), ("-2", "0"), ("0", "-2")] {
            drop(block.remove(GRPC_RETRY_PUSHBACK_MS));
            block.append(
                GRPC_RETRY_PUSHBACK_MS,
                HeaderValue::from_str(first).expect("value"),
            );
            block.append(
                GRPC_RETRY_PUSHBACK_MS,
                HeaderValue::from_str(second).expect("value"),
            );
            assert_eq!(
                status_from(&block, None).retry_pushback(),
                Some(Pushback::DoNotRetry),
                "duplicate values {first:?} and {second:?}"
            );
            assert_eq!(
                status_from(&HeaderMap::new(), Some(&block)).retry_pushback(),
                Some(Pushback::DoNotRetry),
            );
        }
        drop(block.remove(GRPC_RETRY_PUSHBACK_MS));
        assert_eq!(status_from(&block, None).retry_pushback(), None);
    }

    #[test]
    fn fragmented_frame_does_not_copy_following_whole_frames() {
        let first = framed(b"first");
        let second = framed(&vec![0xCD; 64 * 1024]);
        let mut tail = BytesMut::new();
        tail.extend_from_slice(first.get(3..).expect("first tail"));
        tail.extend_from_slice(&second);
        let tail = tail.freeze();
        let second_payload = tail
            .as_ptr()
            .wrapping_add(first.len() - 3 + codec::HEADER_LEN);
        let mut reader = FrameReader::new(MessageLimits::unlimited());
        reader.push(Bytes::copy_from_slice(
            first.get(..3).expect("split header"),
        ));
        assert!(reader.next_frame().expect("partial header").is_none());
        reader.push(tail.clone());
        let got = reader.next_frame().expect("frame").expect("first");
        assert_eq!(got.payload.as_ref(), b"first");
        assert!(reader.carry.is_empty());
        let got = reader.next_frame().expect("frame").expect("second");
        assert_eq!(got.payload.as_ptr(), second_payload);
        assert_eq!(got.payload.as_ref(), vec![0xCD; 64 * 1024]);
        assert!(reader.next_frame().expect("clean end").is_none());
        reader.finish().expect("no remainder");
    }

    #[test]
    fn identity_body_remains_shared_when_only_its_header_spans_data() {
        let body = vec![0xAB; 256 * 1024 + 9];
        let wire = framed(&body);
        for split in 1..=codec::HEADER_LEN {
            let (header, rest) = wire.split_at(split);
            let mut last = rest.to_vec();
            last.extend_from_slice(&framed(b"tail"));
            let last = Bytes::from(last);
            let pointer = last.as_ptr().wrapping_add(codec::HEADER_LEN - split);
            let mut reader = FrameReader::new(MessageLimits::unlimited());
            reader.push(Bytes::copy_from_slice(header));
            assert!(reader.next_frame().expect("initial DATA").is_none());
            reader.push(last);
            let first = reader.next_frame().expect("frame").expect("identity");
            assert!(!first.compressed);
            assert_eq!(first.payload.as_ptr(), pointer);
            assert_eq!(first.payload.as_ref(), body);
            let tail = reader.next_frame().expect("frame").expect("tail");
            assert_eq!(tail.payload.as_ref(), b"tail");
            assert_eq!(first.payload.as_ref(), body);
            reader.finish().expect("complete input");
        }
    }

    #[test]
    fn compressed_body_remains_shared_when_only_its_header_spans_data() {
        let body = vec![0xAB; 128 * 1024];
        let limits = MessageLimits::default();
        for algorithm in [CompressionAlgorithm::Gzip, CompressionAlgorithm::Deflate] {
            let encoded = algorithm.encode_level(&body, 0).expect("store");
            let wire = codec::encode(&encoded, true).expect("frame");
            for split in 1..=codec::HEADER_LEN {
                let (header, rest) = wire.split_at(split);
                let mut last = rest.to_vec();
                last.extend_from_slice(&framed(b"tail"));
                let last = Bytes::from(last);
                let pointer = last.as_ptr().wrapping_add(codec::HEADER_LEN - split);
                let mut reader = FrameReader::new(limits);
                reader.push(Bytes::copy_from_slice(header));
                assert!(reader.next_frame().expect("header").is_none());
                reader.push(last);
                let first = reader.next_frame().expect("frame").expect("compressed");
                assert!(first.compressed);
                assert_eq!(first.payload.as_ptr(), pointer);
                assert!(reader.carry.capacity() < 1024, "no body reservation");
                let tail = reader.next_frame().expect("frame").expect("tail");
                assert_eq!(tail.payload.as_ref(), b"tail");
                let decoded = decode_frame::<RawMessage>(first, limits, true, Some(algorithm))
                    .expect("decode held payload");
                assert_eq!(decoded.message.0.as_ref(), body);
                reader.finish().expect("complete input");
            }
        }
    }

    #[test]
    fn shared_split_frame_releases_a_short_carry_tail() {
        let half = MAX_RETAINED_SMALL_CARRY_BYTES;
        let first = framed(&vec![0xAB; 2 * half - codec::HEADER_LEN - 8]);
        for compressed in [false, true] {
            let mut reader = FrameReader::new(MessageLimits::default());
            // Split the envelope, then grow halfway through the large frame.
            // The completed payload can leave a short tail on a large buffer.
            for chunk in [&first[..1], &first[1..half]] {
                reader.push(Bytes::copy_from_slice(chunk));
                assert!(reader.next_frame().expect("incomplete frame").is_none());
            }
            reader.push(Bytes::copy_from_slice(&first[half..]));
            let held = reader.next_frame().expect("valid frame").expect("first");
            let body = Bytes::from_static(&[0xCD; 4096]);
            let header = codec::encode(&body, compressed).expect("encode");
            reader.push(header.slice(..codec::HEADER_LEN));
            assert!(reader.next_frame().expect("header").is_none());
            reader.push(body.clone());
            let next = reader.next_frame().expect("valid frame").expect("second");
            assert_eq!(next.payload.as_ptr(), body.as_ptr());
            assert_eq!(held.payload.as_ref(), &first[codec::HEADER_LEN..]);
            drop(held);
            assert!(!reader.carry.try_reclaim(MAX_RETAINED_SMALL_CARRY_BYTES + 1));
            reader.finish().expect("complete input");
        }
    }

    #[test]
    fn small_body_is_detached_from_a_large_trailing_chunk() {
        for (len, compressed) in [(16, false), (4096, false), (16, true), (4096, true)] {
            let body = vec![0xAB; len];
            let wire = codec::encode(&body, compressed).expect("frame");
            let (header, rest) = wire.split_at(codec::HEADER_LEN);
            let mut last = rest.to_vec();
            last.extend_from_slice(&framed(&vec![0xBC; 128 * 1024]));
            let last = Bytes::from(last);
            let pointer = last.as_ptr();
            let mut reader = FrameReader::new(MessageLimits::unlimited());
            reader.push(Bytes::copy_from_slice(header));
            assert!(reader.next_frame().expect("initial DATA").is_none());
            reader.push(last);
            let first = reader.next_frame().expect("frame").expect("first");
            assert_eq!(first.compressed, compressed);
            assert_ne!(first.payload.as_ptr(), pointer);
            assert_eq!(first.payload.as_ref(), body);
            let tail = reader.next_frame().expect("frame").expect("tail");
            assert_eq!(tail.payload.len(), 128 * 1024);
            assert_eq!(first.payload.as_ref(), body);
            reader.finish().expect("complete input");
        }
    }

    #[test]
    fn split_hostile_header_is_rejected_before_copying_its_body() {
        for invalid_flag in [false, true] {
            let mut wire = framed(&vec![0xAB; 64 * 1024]);
            if invalid_flag {
                *wire.first_mut().expect("flag") = 2;
            } else {
                wire.get_mut(1..codec::HEADER_LEN)
                    .expect("length")
                    .copy_from_slice(&u32::MAX.to_be_bytes());
            }
            let mut reader = FrameReader::new(MessageLimits::default());
            reader.push(Bytes::copy_from_slice(
                wire.get(..3).expect("header prefix"),
            ));
            assert!(reader.next_frame().expect("partial header").is_none());
            reader.push(Bytes::copy_from_slice(
                wire.get(3..).expect("header and body"),
            ));
            assert!(reader.next_frame().is_err());
            assert_eq!(reader.carry.len(), codec::HEADER_LEN);
            assert!(reader.carry.capacity() < 1024);
        }
    }

    #[test]
    fn fragmented_compressed_frame_avoids_a_final_geometric_growth() {
        let payload = vec![0xAB; 1024 * 1024 + 17];
        let mut wire = framed(&payload);
        *wire.first_mut().expect("flag") = 1;
        let frame_len = wire.len();
        let mut reader =
            FrameReader::new(MessageLimits::unlimited().with_max_decoding(payload.len()));
        let mut anticipated = None;
        let mut received = None;
        for chunk in wire.chunks(16 * 1024) {
            reader.push(Bytes::copy_from_slice(chunk));
            if let Some(frame) = reader.next_frame().expect("valid frame") {
                received = Some(frame);
                continue;
            }
            if reader.carry.len() * 2 >= frame_len {
                assert!(reader.carry.capacity() >= frame_len);
                assert!(reader.carry.capacity() < frame_len + 16 * 1024);
                if let Some((pointer, capacity)) = anticipated {
                    assert_eq!(reader.carry.as_ptr(), pointer);
                    assert_eq!(reader.carry.capacity(), capacity);
                } else {
                    anticipated = Some((reader.carry.as_ptr(), reader.carry.capacity()));
                }
            }
        }
        let frame = received.expect("complete frame");
        assert!(frame.compressed);
        assert_eq!(frame.payload.as_ref(), payload);
        assert_eq!(
            frame.payload.as_ptr(),
            anticipated
                .expect("growth before completion")
                .0
                .wrapping_add(codec::HEADER_LEN),
            "the final bytes must not trigger another allocation"
        );
        assert!(reader.next_frame().expect("no following frame").is_none());
        reader.finish().expect("complete input");
    }

    #[test]
    fn compressed_length_claims_do_not_reserve_before_observed_body_bytes() {
        for limits in [MessageLimits::default(), MessageLimits::unlimited()] {
            // The full frame also fits 32-bit usize; it must not need memory
            // proportional to this claim after receiving only one body byte.
            let wire = [1, 0x7f, 0xff, 0xff, 0xff, 7];
            let mut reader = FrameReader::new(limits);
            reader.push(Bytes::copy_from_slice(&wire[..3]));
            assert!(reader.next_frame().expect("partial header").is_none());
            reader.push(Bytes::copy_from_slice(&wire[3..]));
            let result = reader.next_frame();
            if limits.max_decoding().is_some() {
                assert_eq!(
                    result.expect_err("cap checked first").code(),
                    Code::ResourceExhausted
                );
                assert_eq!(reader.carry.len(), codec::HEADER_LEN);
                assert_eq!(reader.chunk.as_ref(), &[7]);
            } else {
                assert!(result.expect("valid unlimited claim").is_none());
                assert_eq!(reader.carry.as_ref(), wire);
            }
            assert!(reader.carry.capacity() < 1024);
        }
    }

    #[test]
    fn compressed_fragment_keeps_following_empty_and_identity_frames_shared() {
        let payload = vec![0xAB; 64 * 1024 + 17];
        let mut first = framed(&payload);
        *first.first_mut().expect("flag") = 1;
        let empty = [1, 0, 0, 0, 0];
        let plain = framed(&vec![0xCD; 64 * 1024]);
        let split = first.len() - 23;
        let mut tail = BytesMut::from(first.get(split..).expect("first tail"));
        tail.extend_from_slice(&empty);
        tail.extend_from_slice(&plain);
        let tail = tail.freeze();
        let plain_pointer = tail
            .as_ptr()
            .wrapping_add(23 + empty.len() + codec::HEADER_LEN);
        let mut reader = FrameReader::new(MessageLimits::unlimited());
        for chunk in first.get(..split).expect("first prefix").chunks(4096) {
            reader.push(Bytes::copy_from_slice(chunk));
            assert!(reader.next_frame().expect("partial frame").is_none());
        }
        reader.push(tail);
        let retained = reader.next_frame().expect("valid frame").expect("first");
        assert!(retained.compressed);
        assert_eq!(retained.payload.as_ref(), payload);
        let empty = reader.next_frame().expect("valid empty").expect("second");
        assert!(empty.compressed);
        assert!(empty.payload.is_empty());
        let plain = reader.next_frame().expect("valid identity").expect("third");
        assert!(!plain.compressed);
        assert_eq!(plain.payload.as_ptr(), plain_pointer);
        assert_eq!(plain.payload.as_ref(), vec![0xCD; 64 * 1024]);
        assert_eq!(
            retained.payload.as_ref(),
            payload,
            "later frames preserve retained input"
        );
        assert!(reader.next_frame().expect("clean end").is_none());
        reader.finish().expect("complete input");
    }

    #[test]
    fn native_data_tail_anticipates_only_compressed_input() {
        for compressed in [false, true] {
            let payload = vec![0xAB; 1024 * 1024 + 17];
            let mut wire = framed(&payload);
            *wire.first_mut().expect("flag") = u8::from(compressed);
            let mut reader = FrameReader::new(MessageLimits::unlimited());
            reader.push(Bytes::copy_from_slice(&wire[..1024 * 1024]));
            assert!(reader.next_frame().expect("first DATA chunk").is_none());
            assert!(
                reader.carry.is_empty(),
                "the first DATA chunk is still shared"
            );
            reader.push(Bytes::copy_from_slice(&wire[1024 * 1024..]));
            if compressed {
                assert!(reader.carry.capacity() >= wire.len());
                assert!(reader.carry.capacity() < wire.len() + 16 * 1024);
            } else {
                assert!(
                    reader.carry.capacity() < wire.len(),
                    "identity has not reserved the tail"
                );
            }
            let pointer = reader.carry.as_ptr();
            let frame = reader.next_frame().expect("valid frame").expect("complete");
            assert_eq!(frame.compressed, compressed);
            assert_eq!(frame.payload.as_ref(), payload);
            if compressed {
                assert_eq!(
                    frame.payload.as_ptr(),
                    pointer.wrapping_add(codec::HEADER_LEN)
                );
            }
            reader.finish().expect("no trailing bytes");
        }
    }

    #[test]
    fn before_copy_anticipation_preserves_deferred_flag_and_cap_errors() {
        for (flag, limit, code) in [
            (2, 2 * 1024 * 1024, Code::Internal),
            (1, 65536, Code::ResourceExhausted),
            (0, 65536, Code::ResourceExhausted),
        ] {
            let mut first = framed(&vec![0xAB; 1024 * 1024 + 17]);
            *first.first_mut().expect("flag") = flag;
            first.truncate(16384);
            let mut reader = FrameReader::new(MessageLimits::unlimited().with_max_decoding(limit));
            reader.push(Bytes::from(first));
            reader.push(Bytes::from_static(&[7]));
            assert!(
                reader.carry.capacity() < 65536,
                "no rejected claim reservation"
            );
            assert_eq!(
                reader.next_frame().expect_err("same deferred error").code(),
                code
            );
            assert_eq!(
                reader.chunk.as_ref(),
                &[7],
                "body not consumed after rejection"
            );
        }
    }

    #[test]
    fn large_identity_stages_chunks_and_assembles_once_without_overshoot() {
        let payload = vec![0xAB; 8 * 1024 * 1024 + 9];
        let wire = framed(&payload);
        let mut reader = FrameReader::new(MessageLimits::unlimited());
        let mut frame = None;
        for (index, chunk) in wire.chunks(1024 * 1024).enumerate() {
            reader.push(Bytes::copy_from_slice(chunk));
            if let Some(done) = reader.next_frame().expect("valid fragment") {
                frame = Some(done);
            } else if index == 7 {
                assert_eq!(reader.carry.len(), 0);
                assert_eq!(reader.carry.capacity(), 0);
                assert_eq!(reader.staged_len + reader.chunk.len(), 8 * 1024 * 1024);
            }
        }
        let frame = frame.expect("complete identity frame");
        let first_ptr = frame.payload.as_ptr();
        assert!(!frame.compressed);
        assert_eq!(frame.payload.as_ref(), payload);
        assert_eq!(reader.carry.capacity(), 0);
        reader.finish().expect("complete input");

        // Dropping the completed frame allows carry to reclaim the exact
        // payload-sized backing buffer (not a 16 MiB geometric doubling).
        drop(frame);
        assert!(reader.carry.try_reclaim(payload.len()));
        assert_eq!(
            reader.carry.capacity(),
            payload.len(),
            "exact payload-sized allocation without 2x overshoot"
        );
        let mut second = None;
        for chunk in wire.chunks(1024 * 1024) {
            reader.push(Bytes::copy_from_slice(chunk));
            if let Some(done) = reader.next_frame().expect("valid second fragment") {
                second = Some(done);
            }
        }
        let second = second.expect("second complete identity frame");
        assert_eq!(
            second.payload.as_ptr(),
            first_ptr,
            "reclaimed exact backing"
        );
        assert_eq!(second.payload.as_ref(), payload);
        reader.finish().expect("complete second input");
    }

    #[test]
    fn staging_limit_spill_reserves_only_the_current_frame() {
        // Start with a bare header. Fill all staging slots and leave two
        // payload bytes, one in each of the last two DATA chunks.
        let len = (MAX_STAGED_CHUNKS - 1) * STAGE_MIN_CHUNK_BYTES + 2;
        let mut header = vec![0];
        header.extend_from_slice(&u32::try_from(len).expect("length").to_be_bytes());
        let mut reader = FrameReader::new(MessageLimits::default());
        reader.push(Bytes::from(header));
        let segment = Bytes::from_static(&[0xAA; STAGE_MIN_CHUNK_BYTES]);
        for _ in 1..MAX_STAGED_CHUNKS {
            assert!(reader.next_frame().expect("incomplete").is_none());
            reader.push(segment.clone());
        }
        assert!(reader.next_frame().expect("penultimate chunk").is_none());
        reader.push(Bytes::from_static(&[0xBB]));
        assert!(reader.next_frame().expect("final byte missing").is_none());
        assert_eq!(reader.staged.len(), MAX_STAGED_CHUNKS);

        let mut last = vec![0xCC];
        last.extend_from_slice(&framed(&vec![0xDD; 512 * 1024]));
        let last = Bytes::from(last);
        let tail = last.as_ptr().wrapping_add(1 + codec::HEADER_LEN);
        reader.push(last);
        assert_eq!(reader.carry.capacity(), codec::HEADER_LEN + len);
        let first = reader.next_frame().expect("valid frame").expect("first");
        assert_eq!(first.payload.len(), len);
        assert_eq!(&first.payload[len - 3..], &[0xAA, 0xBB, 0xCC]);
        let next = reader.next_frame().expect("valid frame").expect("second");
        assert_eq!(next.payload.as_ptr(), tail, "following bytes remain shared");
        assert_eq!(next.payload.len(), 512 * 1024);
        reader.finish().expect("complete input");
    }

    #[test]
    fn staged_identity_spills_to_carry_on_tiny_drip_without_preallocating_claim() {
        let payload = vec![0x5A; 256 * 1024];
        let wire = framed(&payload);
        let mut reader = FrameReader::new(MessageLimits::unlimited());
        reader.push(Bytes::copy_from_slice(&wire[..8 * 1024]));
        assert!(reader.next_frame().expect("first 8 KiB").is_none());
        reader.push(Bytes::copy_from_slice(&wire[8 * 1024..16 * 1024]));
        assert!(reader.next_frame().expect("staged second 8 KiB").is_none());
        assert!(!reader.staged.is_empty());
        assert_eq!(reader.carry.capacity(), 0);

        // Trickle two small chunks (< 4 KiB) so staging falls back to carry
        // using only observed bytes rather than the 256 KiB header claim.
        reader.push(Bytes::copy_from_slice(&wire[16 * 1024..16 * 1024 + 64]));
        assert!(reader.next_frame().expect("small chunk 1").is_none());
        reader.push(Bytes::copy_from_slice(
            &wire[16 * 1024 + 64..16 * 1024 + 128],
        ));
        assert!(reader.next_frame().expect("small chunk 2").is_none());
        assert!(reader.staged.is_empty());
        assert!(reader.carry.capacity() < 32 * 1024);

        reader.push(Bytes::copy_from_slice(&wire[16 * 1024 + 128..]));
        let frame = reader
            .next_frame()
            .expect("remaining bytes")
            .expect("complete spilled frame");
        assert_eq!(frame.payload.as_ref(), payload);
        reader.finish().expect("clean finish");
    }

    #[test]
    fn cold_header_claims_never_anticipate_large_storage() {
        for compressed in [false, true] {
            let mut header = vec![u8::from(compressed)];
            header.extend_from_slice(&(8 * 1024 * 1024u32 + 9).to_be_bytes());
            let mut reader = FrameReader::new(MessageLimits::unlimited());
            reader.push(Bytes::from(header));
            assert!(reader.next_frame().expect("header alone").is_none());
            reader.push(Bytes::from_static(&[7]));
            assert!(
                reader
                    .next_frame()
                    .expect("one observed body byte")
                    .is_none()
            );
            assert!(reader.carry.capacity() < 1024);
        }
    }

    #[test]
    fn native_fragment_carry_reclaims_unique_backing_and_preserves_shared_frames() {
        fn receive(reader: &mut FrameReader, wire: &[u8]) -> Frame {
            reader.push(Bytes::copy_from_slice(&wire[..1024 * 1024]));
            assert!(reader.next_frame().expect("first DATA").is_none());
            reader.push(Bytes::copy_from_slice(&wire[1024 * 1024..]));
            reader
                .next_frame()
                .expect("tail DATA")
                .expect("complete frame")
        }
        let payload = vec![0xAB; 1024 * 1024 + 17];
        let mut wire = framed(&payload);
        *wire.first_mut().expect("flag") = 1;
        let mut reader = FrameReader::new(MessageLimits::unlimited());
        let first = receive(&mut reader, &wire);
        let pointer = first.payload.as_ptr();
        drop(first);
        let held = receive(&mut reader, &wire);
        assert_eq!(held.payload.as_ptr(), pointer, "reuse unique backing");
        let next = receive(&mut reader, &wire);
        assert_ne!(
            next.payload.as_ptr(),
            pointer,
            "a held frame prevents reclaim"
        );
        assert_eq!(held.payload.as_ref(), payload);
        assert_eq!(next.payload.as_ref(), payload);
        reader.finish().expect("complete input");
    }

    #[derive(Debug, PartialEq, Eq)]
    struct RawMessage(Bytes);

    impl CodecMessage for RawMessage {
        fn encoded_len(&self) -> usize {
            self.0.len()
        }

        fn encode_payload<W: pbrs::WireOut>(&self, out: &mut W) -> Result<(), Status> {
            out.put_slice(&self.0);
            Ok(())
        }

        fn decode_payload(payload: Bytes) -> Result<Self, Status> {
            Ok(Self(payload))
        }

        fn empty() -> Self {
            Self(Bytes::new())
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct OwnedMessage(Vec<u8>);

    impl CodecMessage for OwnedMessage {
        fn encoded_len(&self) -> usize {
            self.0.len()
        }

        fn encode_payload<W: pbrs::WireOut>(&self, out: &mut W) -> Result<(), Status> {
            out.put_slice(&self.0);
            Ok(())
        }

        fn decode_payload(payload: Bytes) -> Result<Self, Status> {
            Ok(Self(payload.to_vec()))
        }

        fn decode_payload_reusable(payload: &mut Bytes) -> Result<Self, Status> {
            use bytes::Buf;
            let message = Self(payload.to_vec());
            payload.advance(payload.len());
            Ok(message)
        }

        fn empty() -> Self {
            Self(Vec::new())
        }
    }

    fn compressed(payload: &[u8]) -> Frame {
        Frame {
            compressed: true,
            payload: CompressionAlgorithm::Gzip
                .encode(payload)
                .expect("gzip")
                .into(),
        }
    }

    #[test]
    fn cold_short_messages_do_not_start_a_workspace_but_warm_short_messages_reuse_it() {
        let limits = MessageLimits::unlimited().with_max_decoding(131072);
        let mut workspace = None;
        for length in [
            0,
            1,
            1024,
            DECODE_LOOKAHEAD_BYTES - 1,
            DECODE_LOOKAHEAD_BYTES,
        ] {
            let payload = vec![7; length];
            assert_eq!(
                decode_stream_frame::<OwnedMessage>(
                    compressed(&payload),
                    limits,
                    true,
                    Some(CompressionAlgorithm::Gzip),
                    &mut workspace,
                )
                .expect("cold short decode")
                .message
                .0,
                payload
            );
            assert!(
                workspace.is_none(),
                "cold short output must not start a cache"
            );
        }

        let payload = vec![9; DECODE_LOOKAHEAD_BYTES + 1];
        assert_eq!(
            decode_stream_frame::<OwnedMessage>(
                compressed(&payload),
                limits,
                true,
                Some(CompressionAlgorithm::Gzip),
                &mut workspace,
            )
            .expect("large decode starts retention")
            .message
            .0,
            payload
        );
        let retained = workspace.as_ref().expect("large owned output retained");
        let pointer = retained.buffer.as_ptr();
        let capacity = retained.buffer.capacity();
        for length in [17, 0, 1024] {
            let payload = vec![11; length];
            assert_eq!(
                decode_stream_frame::<OwnedMessage>(
                    compressed(&payload),
                    limits,
                    true,
                    Some(CompressionAlgorithm::Gzip),
                    &mut workspace,
                )
                .expect("warm short decode")
                .message
                .0,
                payload
            );
            let retained = workspace.as_ref().expect("short output keeps warm storage");
            assert_eq!(retained.buffer.as_ptr(), pointer);
            assert_eq!(retained.buffer.capacity(), capacity);
        }
    }

    #[test]
    fn owned_stream_decode_reuses_the_allocation_and_discards_it_on_error() {
        let limits = MessageLimits::unlimited().with_max_decoding(131072);
        let mut workspace = None;
        let first = vec![7; 65539];
        assert_eq!(
            decode_stream_frame::<OwnedMessage>(
                compressed(&first),
                limits,
                true,
                Some(CompressionAlgorithm::Gzip),
                &mut workspace,
            )
            .expect("owned decode")
            .message
            .0,
            first
        );
        let retained = workspace
            .as_ref()
            .expect("uniquely owned decode output is retained");
        let pointer = retained.buffer.as_ptr();
        let capacity = retained.buffer.capacity();
        for length in [1, 8193, 0, 65539] {
            let next = vec![9; length];
            assert_eq!(
                decode_stream_frame::<OwnedMessage>(
                    compressed(&next),
                    MessageLimits::unlimited().with_max_decoding(length),
                    true,
                    Some(CompressionAlgorithm::Gzip),
                    &mut workspace,
                )
                .expect("decode with smaller allowance")
                .message
                .0,
                next
            );
            let retained = workspace.as_ref().expect("same allocation retained");
            assert_eq!(retained.buffer.as_ptr(), pointer);
            assert_eq!(retained.buffer.capacity(), capacity);
        }
        let mut bad = compressed(&first);
        let mut payload = bad.payload.to_vec();
        payload.pop();
        bad.payload = payload.into();
        assert_eq!(
            decode_stream_frame::<OwnedMessage>(
                bad,
                limits,
                true,
                Some(CompressionAlgorithm::Gzip),
                &mut workspace,
            )
            .expect_err("truncated checksum after a warm cache")
            .code(),
            Code::Internal
        );
        assert!(workspace.is_none());
    }

    #[test]
    fn retained_input_and_uncompressed_messages_do_not_create_a_workspace() {
        let limits = MessageLimits::default();
        let mut workspace = None;
        let first = decode_stream_frame::<RawMessage>(
            compressed(&vec![7; 65539]),
            limits,
            true,
            Some(CompressionAlgorithm::Gzip),
            &mut workspace,
        )
        .expect("retained input")
        .message;
        let pointer = first.0.as_ptr();
        assert!(
            workspace.is_none(),
            "default codecs retain the original ownership behavior"
        );
        let second = decode_stream_frame::<RawMessage>(
            compressed(&vec![9; 65539]),
            limits,
            true,
            Some(CompressionAlgorithm::Gzip),
            &mut workspace,
        )
        .expect("later message")
        .message;
        assert!(workspace.is_none());
        assert_eq!(first.0.as_ptr(), pointer);
        assert_eq!(first.0.as_ref(), vec![7; 65539]);
        assert_eq!(second.0.as_ref(), vec![9; 65539]);
        let frame = Frame {
            compressed: false,
            payload: Bytes::from_static(b"plain"),
        };
        assert_eq!(
            decode_stream_frame::<OwnedMessage>(
                frame,
                limits,
                true,
                Some(CompressionAlgorithm::Gzip),
                &mut workspace,
            )
            .expect("uncompressed decode")
            .message
            .0,
            b"plain"
        );
        assert!(workspace.is_none());
    }

    #[test]
    fn consumed_unique_bytes_recover_the_entire_original_allocation() {
        use bytes::Buf;

        // Cover both Bytes representations: exact-size boxed storage and a
        // Vec with spare capacity. No owner is dropped between conversions.
        for capacity in [65539, 131072] {
            let mut original = Vec::with_capacity(capacity);
            original.resize(65539, 7);
            let pointer = original.as_ptr();
            let capacity = original.capacity();
            let mut payload = Bytes::from(original);
            let length = payload.len();
            payload.advance(length);
            assert!(payload.is_empty());
            let recovered: Vec<u8> = payload
                .try_into_mut()
                .expect("the consumed cursor still uniquely owns the allocation")
                .into();
            assert!(recovered.is_empty());
            assert_eq!(recovered.as_ptr(), pointer);
            assert_eq!(recovered.capacity(), capacity);
        }
    }

    #[test]
    fn compressed_frames_require_a_negotiated_encoding() {
        let limits = MessageLimits::default();
        let payload = Bytes::from_static(b"message");
        for token in [None, Some("identity"), Some("")] {
            let codec = inbound_codec_from_token(token);
            assert!(codec.is_none());
            let frame = Frame {
                compressed: true,
                payload: CompressionAlgorithm::Gzip
                    .encode(&payload)
                    .expect("gzip")
                    .into(),
            };
            let status = decode_frame::<RawMessage>(frame, limits, true, codec)
                .expect_err("flag one without a coding");
            assert_eq!(status.code(), Code::Internal);
        }
        for codec in [CompressionAlgorithm::Gzip, CompressionAlgorithm::Deflate] {
            let frame = Frame {
                compressed: true,
                payload: codec.encode(&payload).expect("compress").into(),
            };
            assert_eq!(
                decode_frame::<RawMessage>(frame, limits, true, Some(codec))
                    .expect("negotiated coding")
                    .message,
                RawMessage(payload.clone())
            );
            // A named coding does not require every message to be compressed.
            let frame = Frame {
                compressed: false,
                payload: payload.clone(),
            };
            assert_eq!(
                decode_frame::<RawMessage>(frame, limits, true, Some(codec))
                    .expect("per-message identity")
                    .message,
                RawMessage(payload.clone())
            );
        }
    }

    #[test]
    fn spanning_frame_pops_intact() {
        // A frame split across three chunks reassembles with an intact
        // payload, whatever the split points (including inside the header).
        for split in [1, 4, 5, 6, 64] {
            let wire = framed(&vec![0xABu8; 300]);
            let (a, rest) = wire.split_at(split.min(wire.len() - 1));
            let (b, c) = rest.split_at(rest.len() / 2);
            let mut reader = FrameReader::new(MessageLimits::new());
            reader.push(Bytes::copy_from_slice(a));
            assert!(reader.next_frame().expect("frame").is_none());
            reader.push(Bytes::copy_from_slice(b));
            reader.push(Bytes::copy_from_slice(c));
            let frame = reader.next_frame().expect("frame").expect("one frame");
            assert!(!frame.compressed);
            assert_eq!(frame.payload.as_ref(), vec![0xABu8; 300]);
            assert!(reader.next_frame().expect("frame").is_none());
        }
    }

    #[test]
    fn hostile_header_still_errors_at_pop() {
        // A length past the decode limit surfaces at pop (reserve-once was
        // reverted; see the NOTE on push).
        let mut wire = framed(&[9u8; 16]);
        wire[1..5].copy_from_slice(&u32::MAX.to_be_bytes());
        let mut reader = FrameReader::new(MessageLimits::new());
        reader.push(Bytes::copy_from_slice(&wire[..8]));
        reader.push(Bytes::copy_from_slice(&wire[8..]));
        assert!(reader.next_frame().is_err());
    }
}
