//! Outbound message framing: length-prefix encoding.

use super::spares::Spares;
use crate::codec;
use crate::codec::CodecMessage;
use crate::compression::CompressionAlgorithm;
use crate::limits::MessageLimits;
use crate::status::Status;
use crate::workspace::RetainedEncodeLease;
use bytes::{BufMut, Bytes, BytesMut};
use pbrs::rt::WireOut;
use std::io::{self, Write};
use std::sync::Arc;

/// Segmented outbound sink (PK-11): small writes accumulate in `head`;
/// large shared field buffers handed to `put_shared` become their own
/// segments without copying. With no shared field the sink holds exactly
/// one segment and behaves like the old single buffer.
pub(crate) struct SegSink {
    head: BytesMut,
    // head drops before the charge for its complete original backing.
    head_lease: Option<RetainedEncodeLease>,
    /// Where the buffer of `head` came from and goes back to.
    lender: Option<Arc<Spares>>,
    segs: Vec<Bytes>,
    total_len: usize,
    shared_len: usize,
}

/// Rollback point for a failed message encode inside a batch.
pub(crate) struct SinkCheckpoint {
    segs: usize,
    head: usize,
    total_len: usize,
    shared_len: usize,
}

impl SegSink {
    pub(crate) fn new() -> Self {
        Self {
            head: BytesMut::new(),
            head_lease: None,
            lender: None,
            segs: Vec::new(),
            total_len: 0,
            shared_len: 0,
        }
    }

    /// Activate idle output. A shared suffix remains usable for this encode,
    /// but a late release and growth can preserve a hidden prefix. Only a
    /// fully reclaimed backing can be charged by its visible capacity again.
    #[must_use]
    pub(crate) fn prepare_encode(&mut self) -> bool {
        let Some(lease) = self.head_lease.take() else {
            return true;
        };
        debug_assert!(self.head.is_empty());
        let reclaimed = self.head.try_reclaim(lease.capacity());
        crate::workspace::note_output_reclaim(reclaimed);
        reclaimed
    }

    /// Whether this empty sink holds an idle retained buffer that is still
    /// shared with an unretired outbound HTTP/2 DATA frame.
    ///
    /// When the transport has already dropped the previous frame, `try_reclaim`
    /// succeeds immediately in place; otherwise the lease stays intact while
    /// the caller waits for `poll_send_drained`.
    pub(crate) fn needs_reclaim_flush(&mut self) -> bool {
        let Some(lease) = self.head_lease.as_ref() else {
            return false;
        };
        debug_assert!(self.head.is_empty() && self.segs.is_empty());
        !self.head.try_reclaim(lease.capacity())
    }

    pub(crate) fn take_reusing(&mut self, can_retain: bool) -> SegFrame {
        let capacity = self.head.capacity();
        if can_retain
            && self.segs.is_empty()
            && !self.head.is_empty()
            && capacity > MAX_RETAINED_SCRATCH_BYTES
        {
            debug_assert!(self.head_lease.is_none());
            if let Some(lease) = RetainedEncodeLease::try_acquire(capacity) {
                let length = self.head.len();
                let first = self.head.split_to(length).freeze();
                self.head_lease = Some(lease);
                self.total_len = 0;
                self.shared_len = 0;
                return SegFrame {
                    first,
                    rest: Vec::new(),
                    total_len: length,
                };
            }
        }
        // Declined/oversized retention drops the mutable owner before its
        // lease; any immutable output remains active transport ownership.
        std::mem::replace(self, Self::new()).finish()
    }

    #[cfg(test)]
    pub(crate) fn output_cache_state(&self) -> (usize, Option<usize>) {
        (
            self.head.capacity(),
            self.head_lease.as_ref().map(RetainedEncodeLease::capacity),
        )
    }

    /// Start an empty sink in a buffer that `spares` will reuse.
    pub(crate) fn borrow_head(&mut self, n: usize, spares: &Arc<Spares>) {
        if self.head.capacity() == 0 {
            self.head = spares.take(n);
            self.lender = Some(Arc::clone(spares));
        }
    }

    pub(crate) fn reserve(&mut self, n: usize) {
        self.head.reserve(n);
    }

    /// First buffer for a frame. An empty head has nothing to preserve, so
    /// this allocates the `Vec` directly instead of going through `reserve`.
    pub(crate) fn reserve_new(&mut self, n: usize) {
        if self.head.capacity() == 0 {
            self.head = BytesMut::with_capacity(n);
        } else {
            self.head.reserve(n);
        }
    }

    /// Total bytes sunk so far (copied + shared).
    pub(crate) fn len(&self) -> usize {
        self.total_len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.total_len == 0
    }

    /// Bytes retained as shared segments (never copied).
    pub(crate) fn shared_len(&self) -> usize {
        self.shared_len
    }

    /// Byte count and slices for the current frame, including its five-byte prefix.
    pub(crate) fn segments_since(
        &self,
        cp: &SinkCheckpoint,
    ) -> (usize, impl Iterator<Item = &[u8]>) {
        let segs = self.segs.get(cp.segs..).unwrap_or_default();
        // If encoding froze the head, the bytes buffered at the checkpoint moved into
        // the first new segment. Otherwise it is still in the live head.
        let mut previous_head = cp.head;
        let segments = segs
            .iter()
            .map(AsRef::as_ref)
            .chain(std::iter::once(self.head.as_ref()))
            .map(move |segment| segment.split_at(std::mem::take(&mut previous_head)).1);
        (self.total_len - cp.total_len, segments)
    }

    /// Direct access to the live head for the compressed path, which must
    /// patch its length prefix after encoding.
    pub(crate) fn head_mut(&mut self) -> &mut BytesMut {
        &mut self.head
    }

    /// Bytes appended straight to the head (compressed path bypass).
    pub(crate) fn note_head_wrote(&mut self, n: usize) {
        self.total_len += n;
    }

    pub(crate) fn checkpoint(&self) -> SinkCheckpoint {
        SinkCheckpoint {
            segs: self.segs.len(),
            head: self.head.len(),
            total_len: self.total_len,
            shared_len: self.shared_len,
        }
    }

    pub(crate) fn rollback(&mut self, cp: &SinkCheckpoint) {
        if let Some(first_added) = self.segs.get(cp.segs) {
            // put_shared freezes the live head before adding its shared
            // segment. Its first new segment therefore starts with the head
            // from this checkpoint, followed by any partial message bytes.
            // Recover that prefix before removing the failed message's
            // segments. Copy only on this error path; checkpoints allocate
            // nothing during successful encoding.
            self.head = BytesMut::from(first_added.get(..cp.head).unwrap_or_default());
        } else {
            self.head.truncate(cp.head);
        }
        self.segs.truncate(cp.segs);
        self.total_len = cp.total_len;
        self.shared_len = cp.shared_len;
    }

    pub(crate) fn freeze_head(&mut self) {
        if !self.head.is_empty() {
            let head = self.take_head();
            self.segs.push(head);
        }
    }

    fn take_head(&mut self) -> Bytes {
        let head = std::mem::take(&mut self.head);
        match self.lender.take() {
            Some(spares) => spares.freeze(head),
            None => head.freeze(),
        }
    }

    pub(crate) fn finish(mut self) -> SegFrame {
        if self.segs.is_empty() {
            // Fast path: nothing was ever shared, so the head is the whole
            // frame and no segment Vec was ever allocated.
            let first = self.take_head();
            let total_len = first.len();
            // `Vec::new` and `BytesMut::new` own no heap. Dropping them is a
            // kind check and a capacity check on every frame.
            if self.segs.capacity() == 0 && self.head_lease.is_none() {
                let _empty = std::mem::ManuallyDrop::new(self);
            }
            return SegFrame {
                first,
                rest: Vec::new(),
                total_len,
            };
        }
        self.freeze_head();
        // Keep the sink's allocation. Collecting the tail can allocate a
        // second vector for a prefix and one shared field.
        let first = self.segs.remove(0);
        SegFrame {
            first,
            rest: self.segs,
            total_len: self.total_len,
        }
    }
}

impl WireOut for SegSink {
    fn put_u8(&mut self, b: u8) {
        BufMut::put_u8(&mut self.head, b);
        self.total_len += 1;
    }

    fn put_slice(&mut self, data: &[u8]) {
        BufMut::put_slice(&mut self.head, data);
        self.total_len += data.len();
    }

    fn write_contiguous<R>(&mut self, write: impl FnOnce(&mut BytesMut) -> R) -> R {
        let before = self.head.len();
        let result = write(&mut self.head);
        self.total_len += self.head.len() - before;
        result
    }

    fn put_shared(&mut self, b: &Bytes) {
        crate::copy_counts::note_shared(b.len());
        self.freeze_head();
        self.total_len += b.len();
        self.shared_len += b.len();
        self.segs.push(b.clone());
    }

    fn supports_shared(&self) -> bool {
        true
    }
}

/// Idle plaintext for one compressed stream. Release the allocation before
/// its charge. Large buffers are retained only for append-only codecs.
pub(crate) struct EncodeScratch {
    bytes: Vec<u8>,
    lease: Option<RetainedEncodeLease>,
}

const MAX_RETAINED_SCRATCH_BYTES: usize = 64 * 1024;

impl EncodeScratch {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Vec::new(),
            lease: None,
        }
    }

    pub(crate) fn discard(&mut self) {
        *self = Self::new();
    }

    fn with_payload<T: CodecMessage, R>(
        &mut self,
        msg: &T,
        len: usize,
        use_payload: impl FnOnce(&[u8]) -> Result<R, Status>,
    ) -> Result<R, Status> {
        // Releasing the idle charge activates the workspace. Leave the cache
        // empty until both the codec and compressor have succeeded.
        let large = self.lease.take().is_some() || len > MAX_RETAINED_SCRATCH_BYTES;
        let bytes = std::mem::take(&mut self.bytes);
        let (result, bytes) = with_plaintext(bytes, msg, len, use_payload)?;
        if bytes.capacity() <= MAX_RETAINED_SCRATCH_BYTES {
            self.bytes = bytes;
        } else if T::ENCODE_APPEND_ONLY && large {
            if let Some(lease) = RetainedEncodeLease::try_acquire(bytes.capacity()) {
                self.lease = Some(lease);
                self.bytes = bytes;
            }
        }
        Ok(result)
    }
}

struct Plaintext(BytesMut);

impl WireOut for Plaintext {
    fn put_u8(&mut self, byte: u8) {
        BufMut::put_u8(&mut self.0, byte);
    }

    fn put_slice(&mut self, data: &[u8]) {
        WireOut::put_slice(&mut self.0, data);
    }

    fn write_contiguous<R>(&mut self, write: impl FnOnce(&mut BytesMut) -> R) -> R {
        write(&mut self.0)
    }
}

/// Keep only whole Vec allocations in either cache. A contiguous codec can
/// replace its BytesMut with a tiny suffix of a much larger backing. After
/// clear, conversion recovers that allocation or releases a shared suffix.
fn with_plaintext<T: CodecMessage, R>(
    mut bytes: Vec<u8>,
    msg: &T,
    len: usize,
    use_payload: impl FnOnce(&[u8]) -> Result<R, Status>,
) -> Result<(R, Vec<u8>), Status> {
    debug_assert!(bytes.is_empty());
    let consume = |body: &[u8]| {
        crate::copy_counts::note_serialize(body.len());
        use_payload(body)
    };
    if T::ENCODE_APPEND_ONLY {
        bytes.reserve(len);
        msg.encode_payload_bufmut(&mut bytes)?;
        let result = consume(&bytes)?;
        bytes.clear();
        return Ok((result, bytes));
    }

    // from_iter can reuse the idle Vec. Reserve even if it did not.
    let mut plain = Plaintext(BytesMut::from_iter(bytes));
    plain.0.reserve(len);
    msg.encode_payload(&mut plain)?;
    let result = consume(&plain.0)?;
    plain.0.clear();
    Ok((result, Vec::from(plain.0)))
}

/// One framed gRPC message as an ordered segment list (PK-11).
///
/// The first segment is stored inline so the unsegmented case costs no
/// extra allocation versus the old contiguous frame.
#[derive(Clone, Debug)]
pub(crate) struct SegFrame {
    first: Bytes,
    rest: Vec<Bytes>,
    total_len: usize,
}

impl SegFrame {
    pub(crate) fn single(frame: Bytes) -> Self {
        let total_len = frame.len();
        Self {
            first: frame,
            rest: Vec::new(),
            total_len,
        }
    }

    pub(crate) fn total_len(&self) -> usize {
        self.total_len
    }

    pub(crate) fn seg_count(&self) -> usize {
        1 + self.rest.len()
    }

    pub(crate) fn segments(&self) -> impl Iterator<Item = &Bytes> {
        std::iter::once(&self.first).chain(self.rest.iter())
    }

    pub(crate) fn into_segments(self) -> impl Iterator<Item = Bytes> {
        std::iter::once(self.first).chain(self.rest)
    }

    /// The one-segment frame. The empty `rest` vec owns no heap.
    pub(crate) fn into_first(self) -> Bytes {
        let SegFrame { first, rest, .. } = self;
        if rest.capacity() == 0 {
            let _empty = std::mem::ManuallyDrop::new(rest);
        }
        first
    }

    #[cfg(test)]
    pub(crate) fn concat(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.total_len);
        for seg in self.segments() {
            out.extend_from_slice(seg);
        }
        out
    }
}

/// Account for a stream message and its header without wrapping the budget.
/// Configured encoding limits retain precedence when the addition overflows.
#[inline]
pub(crate) fn checked_budget_frame_len(len: usize, limits: MessageLimits) -> Result<usize, Status> {
    match len.checked_add(codec::HEADER_LEN) {
        Some(total) => Ok(total),
        None => Err(frame_length_overflow(len, limits)),
    }
}

#[cold]
#[inline(never)]
fn frame_length_overflow(len: usize, limits: MessageLimits) -> Status {
    limits
        .check_encode(len)
        .err()
        .unwrap_or_else(|| Status::internal("message too large"))
}

/// Validate identity framing and its contiguous reservation before allocating.
#[inline]
fn identity_frame_size(
    len: usize,
    shared_len: usize,
    existing_head: usize,
) -> Result<(u32, usize), Status> {
    let prefix = u32::try_from(len).map_err(|_| Status::internal("message too large"))?;
    let _ = len
        .checked_add(codec::HEADER_LEN)
        .ok_or_else(|| Status::internal("message too large"))?;
    let need = len
        .saturating_sub(shared_len)
        .checked_add(codec::HEADER_LEN)
        .ok_or_else(|| Status::internal("message too large"))?;
    // BytesMut's contiguous allocation must fit in isize::MAX, including
    // already buffered bytes when appending to a batch.
    if need > (usize::MAX >> 1).saturating_sub(existing_head) {
        return Err(Status::internal("message too large"));
    }
    Ok((prefix, need))
}

/// Serialize straight into the framed buffer: one allocation, no intermediate
/// `Vec`, and the length prefix is known before encoding starts.
///
/// Large shared bytes fields are retained as extra segments instead of
/// being copied (PK-11); the concatenated bytes are identical.
#[cfg(test)]
pub(crate) fn frame_from_msg<T: CodecMessage>(msg: &T, len: usize) -> Result<SegFrame, Status> {
    checked_frame_from_msg(msg, len, || Ok(()))
}

fn checked_frame_from_msg<T: CodecMessage>(
    msg: &T,
    len: usize,
    check: impl FnOnce() -> Result<(), Status>,
) -> Result<SegFrame, Status> {
    let shared = msg.shared_bytes_len();
    check()?;
    let (prefix, need) = identity_frame_size(len, shared, 0)?;
    let mut sink = SegSink::new();
    sink.reserve_new(need);
    write_uncompressed_prefix(&mut sink, prefix);
    msg.encode_payload(&mut sink)?;
    let shared = sink.shared_len();
    let frame = sink.finish();
    crate::copy_counts::note_encode(len.saturating_sub(shared));
    Ok(frame)
}

thread_local! {
    static UNARY_PLAIN_SCRATCH: std::cell::Cell<Vec<u8>> =
        const { std::cell::Cell::new(Vec::new()) };
}

pub(crate) fn encode_msg<T: CodecMessage>(
    msg: &T,
    codec: Option<CompressionAlgorithm>,
    limits: MessageLimits,
    gzip_level: u32,
) -> Result<SegFrame, Status> {
    encode_msg_checked(msg, codec, limits, gzip_level, || Ok(()))
}

/// A synchronous size callback may finish after the call has ended.
pub(crate) fn encode_msg_checked<T: CodecMessage>(
    msg: &T,
    codec: Option<CompressionAlgorithm>,
    limits: MessageLimits,
    gzip_level: u32,
    mut check: impl FnMut() -> Result<(), Status>,
) -> Result<SegFrame, Status> {
    let len = msg.encoded_len();
    check()?;
    limits.check_encode(len)?;
    let Some(codec) = codec else {
        return checked_frame_from_msg(msg, len, check);
    };
    // Compression materializes the plaintext in a contiguous allocation. A
    // u32 wire limit does not apply to plaintext, but this allocation must be
    // representable on the host before asking the codec to create it.
    if len > usize::MAX >> 1 {
        return Err(Status::internal("message too large"));
    }
    if len <= MAX_RETAINED_SCRATCH_BYTES {
        let bytes = UNARY_PLAIN_SCRATCH.with(std::cell::Cell::take);
        let mut buf = BytesMut::new();
        let (_, cache) = with_plaintext(bytes, msg, len, |body| {
            append_compressed(&mut buf, body, codec, gzip_level)
        })?;
        if cache.capacity() <= MAX_RETAINED_SCRATCH_BYTES {
            UNARY_PLAIN_SCRATCH.with(|slot| {
                // A reentrant encode may have returned a larger buffer.
                let existing = slot.take();
                slot.set(if cache.capacity() >= existing.capacity() {
                    cache
                } else {
                    existing
                });
            });
        }
        return Ok(SegFrame::single(buf.freeze()));
    }
    let body = msg.encode_to_vec()?;
    crate::copy_counts::note_serialize(body.len());
    let mut buf = BytesMut::new();
    append_compressed(&mut buf, &body, codec, gzip_level)?;
    Ok(SegFrame::single(buf.freeze()))
}

const COMPRESSED_LOOKAHEAD_BYTES: usize = 4096;

/// Grow toward the known plaintext size once output reaches half that size.
/// Smaller output grows normally, including highly compressed multi-MiB bodies.
/// This is a capacity hint, not a codec bound: unusual output
/// can still grow normally. A half-size initial guess previously doubled just
/// short of a complete incompressible frame, then doubled again for its footer.
struct CompressedWriter<'a> {
    buffer: &'a mut BytesMut,
    growth_target: usize,
    grow_after: usize,
}

impl Write for CompressedWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buffer.capacity() - self.buffer.len() < data.len() {
            let additional = if self.buffer.len().saturating_add(data.len()) >= self.grow_after {
                self.growth_target.saturating_sub(self.buffer.len())
            } else {
                data.len()
            };
            self.buffer.reserve(additional.max(data.len()));
        }
        self.buffer.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Compress directly into the final frame. Small messages keep their existing
/// capacity policy; large output starts small and grows only when needed.
fn append_compressed(
    buffer: &mut BytesMut,
    body: &[u8],
    codec: CompressionAlgorithm,
    level: u32,
) -> Result<usize, Status> {
    let initial = codec::HEADER_LEN + (body.len() / 2 + 32).min(COMPRESSED_LOOKAHEAD_BYTES);
    if buffer.capacity() == 0 {
        *buffer = BytesMut::with_capacity(initial);
    } else {
        buffer.reserve(initial);
    }
    let at = buffer.len();
    BufMut::put_u8(buffer, 1);
    buffer.put_u32(0);
    if body.len() <= COMPRESSED_LOOKAHEAD_BYTES {
        codec.encode_into(body, level, &mut (&mut *buffer).writer())?;
    } else {
        let growth_target = buffer
            .len()
            .saturating_add(body.len())
            .saturating_add(body.len() / 16)
            .saturating_add(64);
        let grow_after = buffer.len().saturating_add((body.len() / 8).max(32 * 1024));
        codec.encode_into(
            body,
            level,
            &mut CompressedWriter {
                buffer,
                growth_target,
                grow_after,
            },
        )?;
    }
    let len = u32::try_from(buffer.len() - at - codec::HEADER_LEN)
        .map_err(|_| Status::internal("message too large"))?;
    patch_frame_len(buffer, at, len);
    Ok(buffer.len() - at)
}

/// Write `len` into the length prefix of the frame starting at `at`.
///
/// `split_at_mut` rather than indexing: `clippy::indexing_slicing` is
/// denied in this crate.
fn patch_frame_len(buf: &mut BytesMut, at: usize, len: u32) {
    let (_, tail) = buf.split_at_mut(at);
    let (_, tail) = tail.split_at_mut(1);
    let (len_bytes, _) = tail.split_at_mut(4);
    len_bytes.copy_from_slice(&len.to_be_bytes());
}

/// Minimum stream batch size before handing accumulated output to HTTP/2.
pub(crate) const STREAM_BATCH_BYTES: usize = 32 * 1024;

/// Target slab size when encoding a finite, already-closed client upload.
///
/// Closed uploads already reside in caller memory, so coalescing small frames
/// into bounded 256 KiB slabs cuts per-segment HTTP/2 queue overhead without
/// pre-allocating a multi-megabyte contiguous buffer across the whole stream.
pub(crate) const CLOSED_UPLOAD_SLAB_BYTES: usize = 256 * 1024;

/// Hard rotation ceiling for a single mutable `head` slab during closed upload
/// coalescing before freezing it into `segs` and starting a fresh buffer.
const MAX_CLOSED_UPLOAD_HEAD_BYTES: usize = 4 * 1024 * 1024;

/// Sizes already supplied by the codec and the current queue depth.
#[derive(Clone, Copy)]
pub(crate) struct FrameBatchHint {
    pub(crate) encoded_len: usize,
    pub(super) shared: usize,
    ready_messages: usize,
}

impl FrameBatchHint {
    /// Query the identity codec once. Uploads can stop after this callback,
    /// before allocating an output buffer or invoking the payload encoder.
    pub(crate) fn measured<T: CodecMessage>(
        item: &crate::stream::Framed<T>,
        len: usize,
        ready_messages: usize,
    ) -> Self {
        Self::new(&item.message, item.compressed, len, ready_messages)
    }

    fn new<T: CodecMessage>(
        msg: &T,
        compressed: bool,
        encoded_len: usize,
        ready_messages: usize,
    ) -> Self {
        let shared = if compressed {
            0
        } else {
            msg.shared_bytes_len()
        };
        Self {
            encoded_len,
            shared,
            ready_messages,
        }
    }

    #[cfg(test)]
    fn ready<T: CodecMessage>(msg: &T, codec: Option<CompressionAlgorithm>, count: usize) -> Self {
        Self::new(msg, codec.is_some(), msg.encoded_len(), count)
    }
}

/// The uncompressed path serializes straight into `sink`, so a batch of `n`
/// messages costs one head buffer rather than `n`; large shared fields
/// become segments of their own.
pub(crate) fn append_frame_with_ready<T: CodecMessage>(
    sink: &mut SegSink,
    scratch: &mut EncodeScratch,
    msg: &T,
    codec: Option<CompressionAlgorithm>,
    limits: MessageLimits,
    gzip_level: u32,
    hint: FrameBatchHint,
) -> Result<(), Status> {
    append_frame_in_mode(sink, scratch, msg, codec, limits, gzip_level, hint, false)
}

pub(crate) fn append_frame_closed_upload<T: CodecMessage>(
    sink: &mut SegSink,
    scratch: &mut EncodeScratch,
    msg: &T,
    codec: Option<CompressionAlgorithm>,
    limits: MessageLimits,
    gzip_level: u32,
    hint: FrameBatchHint,
) -> Result<(), Status> {
    append_frame_in_mode(sink, scratch, msg, codec, limits, gzip_level, hint, true)
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal frame encoder shared by streaming and closed-upload paths"
)]
fn append_frame_in_mode<T: CodecMessage>(
    sink: &mut SegSink,
    scratch: &mut EncodeScratch,
    msg: &T,
    codec: Option<CompressionAlgorithm>,
    limits: MessageLimits,
    gzip_level: u32,
    hint: FrameBatchHint,
    closed_upload: bool,
) -> Result<(), Status> {
    let FrameBatchHint {
        encoded_len: len,
        shared,
        ready_messages,
    } = hint;
    limits.check_encode(len)?;
    if let Some(codec) = codec {
        if len > usize::MAX >> 1 {
            return Err(Status::internal("message too large"));
        }
        if closed_upload {
            let worst_case = codec::HEADER_LEN
                .saturating_add(len)
                .saturating_add(len / 16)
                .saturating_add(64);
            if !sink.head.is_empty()
                && ((sink.head.len() >= CLOSED_UPLOAD_SLAB_BYTES / 2
                    && sink.head.capacity().saturating_sub(sink.head.len()) < worst_case)
                    || sink.head.len().saturating_add(worst_case) > MAX_CLOSED_UPLOAD_HEAD_BYTES)
            {
                sink.freeze_head();
            }
            if sink.head.capacity() == 0 && ready_messages > 1 {
                let per_msg_est =
                    codec::HEADER_LEN + (len / 2 + 32).min(COMPRESSED_LOOKAHEAD_BYTES);
                if per_msg_est < CLOSED_UPLOAD_SLAB_BYTES {
                    sink.reserve_new(
                        per_msg_est
                            .saturating_mul(ready_messages)
                            .min(CLOSED_UPLOAD_SLAB_BYTES),
                    );
                }
            }
        }
        return scratch.with_payload(msg, len, |body| {
            let wrote = append_compressed(sink.head_mut(), body, codec, gzip_level)?;
            sink.note_head_wrote(wrote);
            Ok(())
        });
    }
    if closed_upload {
        let need_est = len.saturating_sub(shared).saturating_add(codec::HEADER_LEN);
        if !sink.head.is_empty()
            && ((sink.head.len() >= CLOSED_UPLOAD_SLAB_BYTES / 2
                && sink.head.capacity().saturating_sub(sink.head.len()) < need_est)
                || sink.head.len().saturating_add(need_est) > MAX_CLOSED_UPLOAD_HEAD_BYTES)
        {
            sink.freeze_head();
        }
        let (prefix, need) = identity_frame_size(len, shared, sink.head.len())?;
        // The first shared field freezes this head. Spare capacity would
        // stay attached to the prefix instead of serving later messages.
        if sink.head.capacity() == 0
            && shared == 0
            && ready_messages > 1
            && need < CLOSED_UPLOAD_SLAB_BYTES
        {
            sink.reserve_new(
                need.saturating_mul(ready_messages)
                    .min(CLOSED_UPLOAD_SLAB_BYTES),
            );
        } else if sink.head.capacity() == 0 {
            sink.reserve_new(need);
        } else {
            sink.reserve(need);
        }
        write_uncompressed_prefix(sink, prefix);
        msg.encode_payload(sink)?;
        return Ok(());
    }
    let (prefix, need) = identity_frame_size(len, shared, sink.head.len())?;
    // Estimate from the ready burst and a bounded producer hint.
    // Round up to include the frame that crosses the byte target.
    // A shared segment freezes the head and cannot reuse its spare space.
    if sink.is_empty() && shared == 0 && need <= 8 * 1024 {
        let frames = ready_messages.clamp(1, STREAM_BATCH_BYTES.div_ceil(need));
        sink.reserve_new(need * frames);
    } else {
        sink.reserve(need);
    }
    write_uncompressed_prefix(sink, prefix);
    msg.encode_payload(sink)?;
    Ok(())
}

#[cfg(test)]
fn append_frame<T: CodecMessage>(
    sink: &mut SegSink,
    scratch: &mut EncodeScratch,
    msg: &T,
    codec: Option<CompressionAlgorithm>,
    limits: MessageLimits,
    gzip_level: u32,
) -> Result<(), Status> {
    append_frame_with_ready(
        sink,
        scratch,
        msg,
        codec,
        limits,
        gzip_level,
        FrameBatchHint::ready(msg, codec, 4),
    )
}

/// Compression flag plus the 4-byte length, written into the reserved head.
#[inline(always)]
fn write_uncompressed_prefix(sink: &mut SegSink, prefix: u32) {
    crate::grpc_prefix::write_uncompressed(sink.head_mut(), prefix);
    sink.note_head_wrote(codec::HEADER_LEN);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Payload;

    const ONE_MIB: usize = 1024 * 1024;

    #[test]
    fn large_compressed_output_preserves_bytes_without_geometric_overshoot() {
        let mut noise = vec![0u8; ONE_MIB];
        let mut state = 0x8f67_31abu32;
        for byte in &mut noise {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *byte = state.to_le_bytes().first().copied().unwrap_or_default();
        }
        let algorithms = [CompressionAlgorithm::Gzip, CompressionAlgorithm::Deflate];
        #[cfg(feature = "zstd")]
        let algorithms = algorithms.into_iter().chain([CompressionAlgorithm::Zstd]);
        for algorithm in algorithms {
            for body in [vec![0u8; ONE_MIB], noise.clone(), vec![0u8; 5 * ONE_MIB]] {
                let mut frame = BytesMut::new();
                append_compressed(&mut frame, &body, algorithm, 6).expect("framed output");
                // A well-compressed payload should not reserve a half-megabyte
                // slab; incompressible output should not grow to two megabytes.
                if body.iter().all(|byte| *byte == 0) {
                    assert!(frame.capacity() < 64 * 1024);
                } else {
                    assert!(frame.capacity() < ONE_MIB + ONE_MIB / 4);
                }
                let framed = codec::pop(&mut frame).expect("framing").expect("complete");
                assert!(frame.is_empty());
                let mut reference = Vec::new();
                algorithm
                    .encode_into(&body, 6, &mut reference)
                    .expect("independent encoder");
                assert_eq!(framed.payload.as_ref(), reference);
                assert_eq!(algorithm.decode(&framed.payload).expect("decode"), body);
            }
        }
    }

    #[test]
    fn compressed_output_growth_hint_is_not_an_output_limit() {
        let mut buffer = BytesMut::new();
        let mut writer = CompressedWriter {
            buffer: &mut buffer,
            growth_target: 17,
            grow_after: 0,
        };
        for data in [b"prefix".as_slice(), &[0xAB; 8192], b"suffix".as_slice()] {
            writer.write_all(data).expect("hint can be exceeded");
        }
        let expected = [b"prefix".as_slice(), &[0xAB; 8192], b"suffix".as_slice()].concat();
        assert_eq!(buffer.as_ref(), expected);
    }

    struct HugeMessage(usize);

    impl CodecMessage for HugeMessage {
        fn encoded_len(&self) -> usize {
            self.0
        }
        fn encode_payload<W: WireOut>(&self, _: &mut W) -> Result<(), Status> {
            panic!("unrepresentable identity frame must be rejected before encoding")
        }
        fn decode_payload(_: Bytes) -> Result<Self, Status> {
            Ok(Self(0))
        }
        fn empty() -> Self {
            Self(0)
        }
    }

    #[test]
    fn budget_length_overflow_preserves_limits_and_allows_compressed_plaintext() {
        let unlimited = MessageLimits::unlimited();
        let capped = unlimited.with_max_encoding(16);
        assert_eq!(
            checked_budget_frame_len(0, unlimited).expect("empty"),
            codec::HEADER_LEN
        );
        assert_eq!(
            checked_budget_frame_len(usize::MAX, unlimited)
                .expect_err("overflow")
                .code(),
            crate::Code::Internal
        );
        assert_eq!(
            checked_budget_frame_len(usize::MAX, capped)
                .expect_err("cap precedence")
                .code(),
            crate::Code::ResourceExhausted
        );
        // The uncompressed size is not the u32 wire prefix for compressed
        // frames. Merely charging the stream budget must not reject it.
        if let Ok(beyond_wire) = usize::try_from(u64::from(u32::MAX) + 1) {
            assert_eq!(
                checked_budget_frame_len(beyond_wire, unlimited).expect("representable budget"),
                beyond_wire + codec::HEADER_LEN
            );
        }
    }

    #[test]
    fn identity_frame_is_validated_before_reservation_and_encoding() {
        let huge = HugeMessage(usize::MAX);
        assert_eq!(
            frame_from_msg(&huge, huge.encoded_len())
                .expect_err("unrepresentable frame")
                .code(),
            crate::Code::Internal
        );
        if let Ok(beyond_wire) = usize::try_from(u64::from(u32::MAX) + 1) {
            let beyond_wire = HugeMessage(beyond_wire);
            assert_eq!(
                frame_from_msg(&beyond_wire, beyond_wire.encoded_len())
                    .expect_err("u32 wire length")
                    .code(),
                crate::Code::Internal
            );
        }
        assert_eq!(
            encode_msg(
                &huge,
                Some(CompressionAlgorithm::Gzip),
                MessageLimits::unlimited(),
                0
            )
            .expect_err("unrepresentable compressed plaintext")
            .code(),
            crate::Code::Internal
        );
        let mut scratch = EncodeScratch::new();
        let mut sink = SegSink::new();
        assert_eq!(
            append_frame(
                &mut sink,
                &mut scratch,
                &huge,
                Some(CompressionAlgorithm::Gzip),
                MessageLimits::unlimited(),
                0
            )
            .expect_err("unrepresentable compressed plaintext")
            .code(),
            crate::Code::Internal
        );
        let small = ContiguousMessage(1);
        append_frame(
            &mut sink,
            &mut scratch,
            &small,
            None,
            MessageLimits::unlimited(),
            0,
        )
        .expect("previous frame");
        let prior = sink.head.to_vec();
        let prior_len = sink.len();
        assert_eq!(
            append_frame(
                &mut sink,
                &mut scratch,
                &huge,
                None,
                MessageLimits::unlimited(),
                0
            )
            .expect_err("unrepresentable frame")
            .code(),
            crate::Code::Internal
        );
        assert_eq!(sink.head.as_ref(), prior);
        assert_eq!(sink.len(), prior_len);
        assert_eq!(
            append_frame(
                &mut sink,
                &mut scratch,
                &huge,
                None,
                MessageLimits::unlimited().with_max_encoding(16),
                0
            )
            .expect_err("configured limit")
            .code(),
            crate::Code::ResourceExhausted
        );
        // A reservation must also fit in the platform's contiguous allocation
        // limit after any already-buffered bytes, including on 32-bit hosts.
        let max_alloc = usize::MAX >> 1;
        assert!(identity_frame_size(0, 0, max_alloc - codec::HEADER_LEN).is_ok());
        assert!(identity_frame_size(0, 0, max_alloc - codec::HEADER_LEN + 1).is_err());
    }

    struct ContiguousMessage(usize);

    impl CodecMessage for ContiguousMessage {
        fn encoded_len(&self) -> usize {
            self.0
        }

        fn encode_payload<W: WireOut>(&self, out: &mut W) -> Result<(), Status> {
            out.write_contiguous(|buf| {
                // A temporary created by WireOut's generic fallback would
                // have no capacity. Legacy codecs must retain direct access.
                assert!(buf.capacity() - buf.len() >= self.0);
                buf.resize(buf.len() + self.0, 0xAB);
            });
            Ok(())
        }

        fn encode_payload_bufmut<B: BufMut>(&self, _: &mut B) -> Result<(), Status> {
            panic!("legacy contiguous codecs must not enter the append-only path");
        }

        fn decode_payload(payload: Bytes) -> Result<Self, Status> {
            Ok(Self(payload.len()))
        }

        fn empty() -> Self {
            Self(0)
        }
    }

    struct ShiftedInput<const APPEND: bool> {
        len: usize,
        fail: bool,
        share: bool,
        prefix: std::cell::Cell<Option<BytesMut>>,
    }

    impl<const APPEND: bool> CodecMessage for ShiftedInput<APPEND> {
        const ENCODE_APPEND_ONLY: bool = APPEND;

        fn encoded_len(&self) -> usize {
            self.len
        }

        fn encode_payload<W: WireOut>(&self, out: &mut W) -> Result<(), Status> {
            out.write_contiguous(|buf| {
                assert!(buf.is_empty());
                let mut backing = BytesMut::zeroed(ONE_MIB + self.len);
                let prefix = backing.split_to(ONE_MIB);
                if self.share {
                    self.prefix.set(Some(prefix));
                }
                *buf = backing;
            });
            if self.fail {
                Err(Status::internal("intentional codec failure"))
            } else {
                Ok(())
            }
        }

        fn decode_payload(_: Bytes) -> Result<Self, Status> {
            Ok(Self::empty())
        }

        fn empty() -> Self {
            Self {
                len: 0,
                fail: false,
                share: false,
                prefix: Default::default(),
            }
        }
    }

    fn check_plain_cache<const APPEND: bool, B: Into<Vec<u8>>>(
        mut run: impl FnMut(&ShiftedInput<APPEND>) -> B,
    ) {
        for share in [false, true] {
            for (len, fail) in [(1, false), (0, false), (64 * 1024, false), (1, true)] {
                let msg = ShiftedInput {
                    len,
                    fail,
                    share,
                    ..ShiftedInput::empty()
                };
                let cached = run(&msg);
                // Release the codec's remaining alias before measuring the
                // full allocation. A live alias would force a copy instead.
                drop(msg);
                let backing = cached.into();
                assert!(backing.capacity() <= MAX_RETAINED_SCRATCH_BYTES);
            }
        }
    }

    #[test]
    fn compressed_stream_scratch_cannot_retain_a_hidden_prefix() {
        fn check<const APPEND: bool>() {
            check_plain_cache::<APPEND, _>(|msg| {
                let mut scratch = EncodeScratch::new();
                let result = scratch.with_payload(msg, msg.len, |bytes| {
                    assert_eq!(bytes.len(), msg.len);
                    Ok(())
                });
                assert_eq!(result.is_err(), msg.fail);
                scratch.bytes
            });
        }
        check::<false>();
        check::<true>();
    }

    #[test]
    fn compressed_unary_scratch_cannot_retain_a_hidden_prefix() {
        fn check<const APPEND: bool>() {
            check_plain_cache::<APPEND, _>(|msg| {
                let result = encode_msg(
                    msg,
                    Some(CompressionAlgorithm::Gzip),
                    MessageLimits::unlimited(),
                    1,
                );
                assert_eq!(result.is_err(), msg.fail);
                UNARY_PLAIN_SCRATCH.with(|slot| slot.take())
            });
        }
        check::<false>();
        check::<true>();
    }

    #[test]
    fn generated_small_plaintext_stays_reusable_on_both_paths() {
        let mut message = Payload::new();
        message.set_body(vec![1; 1024]);
        let len = message.encoded_len();
        let mut scratch = EncodeScratch::new();
        scratch
            .with_payload(&message, len, |_| Ok(()))
            .expect("stream");
        assert!(scratch.bytes.is_empty() && scratch.bytes.capacity() >= len);

        encode_msg(
            &message,
            Some(CompressionAlgorithm::Gzip),
            MessageLimits::unlimited(),
            1,
        )
        .expect("unary");
        let bytes = UNARY_PLAIN_SCRATCH.with(std::cell::Cell::take);
        assert!(bytes.is_empty() && bytes.capacity() >= len);
    }

    #[test]
    fn generated_large_scratch_is_reused_across_flushes_and_mixed_sizes() {
        const { assert!(<Payload as CodecMessage>::ENCODE_APPEND_ONLY) };
        let mut scratch = EncodeScratch::new();
        let mut previous = None;
        for size in [ONE_MIB, ONE_MIB, 17, 0, ONE_MIB] {
            let mut message = Payload::new();
            message.set_body(vec![0xAB; size]);
            let expected = pbrs::Serialize::serialize(&message).expect("payload");
            let pointer = scratch
                .with_payload(&message, expected.len(), |body| {
                    assert_eq!(body, expected);
                    Ok(body.as_ptr())
                })
                .expect("serialize");
            if let Some(previous) = previous {
                assert_eq!(pointer, previous, "same canonical allocation reused");
            }
            previous = Some(pointer);
            assert!(scratch.bytes.is_empty());
            assert!(scratch.lease.is_some());
            assert_eq!(scratch.bytes.as_ptr(), pointer);
        }
    }

    #[test]
    fn custom_contiguous_codecs_keep_direct_encoding_and_release_large_scratch() {
        let mut scratch = EncodeScratch::new();
        for size in [32, ONE_MIB, 0, 70 * 1024, 7] {
            scratch
                .with_payload(&ContiguousMessage(size), size, |body| {
                    assert_eq!(body.len(), size);
                    assert!(body.iter().all(|byte| *byte == 0xAB));
                    Ok(())
                })
                .expect("legacy contiguous codec");
            assert!(scratch.lease.is_none());
            assert!(scratch.bytes.capacity() <= MAX_RETAINED_SCRATCH_BYTES);
        }
    }

    #[test]
    fn oversize_retention_is_a_successful_cache_miss() {
        let mut message = Payload::new();
        message.set_body(vec![0xAB; 5 * ONE_MIB]);
        let mut scratch = EncodeScratch::new();
        let len = message.encoded_len();
        scratch
            .with_payload(&message, len, |body| {
                assert_eq!(body.len(), len);
                Ok(())
            })
            .expect("message limits and cache limits are independent");
        assert!(scratch.lease.is_none());
        assert_eq!(scratch.bytes.capacity(), 0);
    }

    struct FailingAppend(u8);

    impl CodecMessage for FailingAppend {
        const ENCODE_APPEND_ONLY: bool = true;

        fn encoded_len(&self) -> usize {
            ONE_MIB
        }

        fn encode_payload<W: WireOut>(&self, _: &mut W) -> Result<(), Status> {
            panic!("large append-capable codecs must use their direct encoder");
        }

        fn encode_payload_bufmut<B: BufMut>(&self, out: &mut B) -> Result<(), Status> {
            out.put_u8(0xAB);
            match self.0 {
                1 => Err(Status::internal("partial encode")),
                2 => panic!("codec panic"),
                _ => Ok(()),
            }
        }

        fn decode_payload(_: Bytes) -> Result<Self, Status> {
            Ok(Self(0))
        }

        fn empty() -> Self {
            Self(0)
        }
    }

    #[test]
    fn encode_and_compressor_failures_discard_warm_scratch_even_when_unwinding() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        for mode in 1..=4 {
            let mut scratch = EncodeScratch::new();
            scratch
                .with_payload(&FailingAppend(0), ONE_MIB, |_| Ok(()))
                .expect("warm scratch");
            assert!(scratch.lease.is_some());
            let result = catch_unwind(AssertUnwindSafe(|| {
                scratch.with_payload(&FailingAppend(mode), ONE_MIB, |_| match mode {
                    3 => Err(Status::internal("compressor failure")),
                    4 => panic!("compressor panic"),
                    _ => Ok(()),
                })
            }));
            if mode == 2 || mode == 4 {
                assert!(result.is_err());
            } else {
                assert!(result.expect("error without panic").is_err());
            }
            assert!(scratch.lease.is_none());
            assert_eq!(scratch.bytes.capacity(), 0);
            scratch
                .with_payload(&FailingAppend(0), ONE_MIB, |body| {
                    assert_eq!(body, [0xAB]);
                    Ok(())
                })
                .expect("reuse after caught error");
        }
    }

    #[test]
    fn single_ready_identity_frame_uses_exact_capacity_at_boundaries() {
        for size in [0, 1, 1024, 8186, 8187, 8188, 32762, 32763, 32764, 65536] {
            // A flush transfers the old sink to HTTP/2, so the next turn has
            // another fresh sink even when the outbound stream stays alive.
            let mut scratch = EncodeScratch::new();
            for _ in 0..2 {
                let mut sink = SegSink::new();
                let message = ContiguousMessage(size);
                append_frame_with_ready(
                    &mut sink,
                    &mut scratch,
                    &message,
                    None,
                    MessageLimits::unlimited(),
                    0,
                    FrameBatchHint::ready(&message, None, 1),
                )
                .expect("single ready frame");
                assert_eq!(sink.head.capacity(), codec::HEADER_LEN + size);
                let expected = frame_from_msg(&message, size).expect("single frame");
                assert_eq!(sink.finish().concat(), expected.concat());
            }
        }
    }

    #[test]
    fn ready_burst_reserves_through_the_first_flush_without_growth() {
        for size in [0, 1, 1024, 8187] {
            let message = ContiguousMessage(size);
            let frame = frame_from_msg(&message, size).expect("frame").concat();
            for count in [2, 3, 4, 8, 64, usize::MAX] {
                let mut sink = SegSink::new();
                let mut scratch = EncodeScratch::new();
                let mut messages = 0;
                let mut capacity = 0;
                while messages < count && sink.len() < STREAM_BATCH_BYTES {
                    append_frame_with_ready(
                        &mut sink,
                        &mut scratch,
                        &message,
                        None,
                        MessageLimits::unlimited(),
                        0,
                        FrameBatchHint::ready(&message, None, count - messages),
                    )
                    .expect("ready frame");
                    if messages == 0 {
                        capacity = sink.head.capacity();
                    }
                    assert_eq!(sink.head.capacity(), capacity);
                    messages += 1;
                }
                assert_eq!(capacity, frame.len() * messages);
                assert!(capacity < STREAM_BATCH_BYTES + frame.len());
                assert_eq!(sink.finish().concat(), frame.repeat(messages));
            }
        }
    }

    #[test]
    fn mixed_burst_grows_on_demand_and_keeps_valid_frames_on_limit_error() {
        let mut sink = SegSink::new();
        let mut scratch = EncodeScratch::new();
        let mut expected = Vec::new();
        let sizes = [1, 2048, 8192, 33, 32768];
        for (index, size) in sizes.into_iter().enumerate() {
            let message = ContiguousMessage(size);
            let result = append_frame_with_ready(
                &mut sink,
                &mut scratch,
                &message,
                None,
                MessageLimits::unlimited().with_max_encoding(8192),
                0,
                FrameBatchHint::ready(&message, None, sizes.len() - index),
            );
            if size > 8192 {
                assert_eq!(
                    result.expect_err("encode limit").code(),
                    crate::Code::ResourceExhausted
                );
            } else {
                result.expect("valid frame");
                expected.extend(frame_from_msg(&message, size).expect("frame").concat());
            }
        }
        assert_eq!(sink.finish().concat(), expected);
    }

    #[test]
    fn ready_hint_preserves_shared_segments_and_compressed_frames() {
        for ready in [0, 1, 2, 3, 4, 64, usize::MAX] {
            for size in [0, 32, 1024, 8192, 32768, 65536] {
                let mut message = Payload::new();
                message.set_body(vec![0xAB; size]);
                for compression in [None, Some(CompressionAlgorithm::Gzip)] {
                    let mut before = SegSink::new();
                    let mut after = SegSink::new();
                    append_frame(
                        &mut before,
                        &mut EncodeScratch::new(),
                        &message,
                        compression,
                        MessageLimits::unlimited(),
                        6,
                    )
                    .expect("existing shared or compressed frame");
                    append_frame_with_ready(
                        &mut after,
                        &mut EncodeScratch::new(),
                        &message,
                        compression,
                        MessageLimits::unlimited(),
                        6,
                        FrameBatchHint::ready(&message, compression, ready),
                    )
                    .expect("ready shared or compressed frame");
                    let before = before.finish();
                    let after = after.finish();
                    assert_eq!(after.seg_count(), before.seg_count());
                    assert_eq!(after.concat(), before.concat());
                }
            }
        }
    }

    fn big_payload() -> Payload {
        let mut p = Payload::new();
        p.set_body(vec![0xABu8; ONE_MIB]);
        p
    }

    #[test]
    fn segments_concat_to_identical_frame() {
        // PK-11 differential: segmented bytes == contiguous encoding.
        let msg = big_payload();
        let len = pbrs::Serialize::serialized_len(&msg);
        let frame = frame_from_msg(&msg, len).expect("frame");
        assert!(frame.seg_count() > 1);
        assert_eq!(frame.total_len(), codec::HEADER_LEN + len);
        let mut expect = Vec::with_capacity(codec::HEADER_LEN + len);
        expect.push(0);
        expect.extend_from_slice(&u32::try_from(len).expect("test len fits u32").to_be_bytes());
        expect.extend_from_slice(&pbrs::Serialize::serialize(&msg).expect("serialize"));
        assert_eq!(frame.concat(), expect);
    }

    #[test]
    fn four_small_frames_match_separate_encodes() {
        let mut p = Payload::new();
        p.set_body(vec![0xABu8; 32]);
        let len = pbrs::Serialize::serialized_len(&p);
        let mut sink = SegSink::new();
        let mut scratch = EncodeScratch::new();
        for _ in 0..4 {
            append_frame(
                &mut sink,
                &mut scratch,
                &p,
                None,
                MessageLimits::default(),
                0,
            )
            .expect("append");
        }
        let batched = sink.finish();
        let mut expect = Vec::new();
        for _ in 0..4 {
            expect.extend(frame_from_msg(&p, len).expect("frame").concat());
        }
        assert_eq!(batched.concat(), expect);
        assert_eq!(batched.seg_count(), 1);
    }

    #[test]
    fn compressed_batches_match_independent_message_encodes() {
        for compression in [CompressionAlgorithm::Gzip, CompressionAlgorithm::Deflate] {
            for level in [0, 1, 9] {
                let mut scratch = EncodeScratch::new();
                let mut sink = SegSink::new();
                let mut expected = Vec::new();
                // Reuse after both growth and a large-message allocation release.
                for size in [0, 1, 1024, 70 * 1024, 2, 0] {
                    let mut message = Payload::new();
                    message.set_body(vec![0xAB; size]);
                    append_frame(
                        &mut sink,
                        &mut scratch,
                        &message,
                        Some(compression),
                        MessageLimits::unlimited(),
                        level,
                    )
                    .expect("batched frame");
                    expected.extend(
                        encode_msg(
                            &message,
                            Some(compression),
                            MessageLimits::unlimited(),
                            level,
                        )
                        .expect("independent frame")
                        .concat(),
                    );
                }
                assert_eq!(sink.finish().concat(), expected);
                assert!(
                    scratch.bytes.capacity() <= MAX_RETAINED_SCRATCH_BYTES
                        || scratch.lease.is_some()
                );
            }
        }
    }

    #[test]
    #[cfg(feature = "prost")]
    fn compressed_prost_batches_match_independent_message_encodes() {
        #[derive(Clone, PartialEq, prost::Message)]
        struct Sample {
            #[prost(bytes = "vec", tag = "1")]
            payload: Vec<u8>,
        }
        let mut scratch = EncodeScratch::new();
        let mut sink = SegSink::new();
        let mut expected = Vec::new();
        for size in [1024, 0, 32, 4096] {
            let message = crate::codec::prost::Message(Sample {
                payload: vec![0xAB; size],
            });
            append_frame(
                &mut sink,
                &mut scratch,
                &message,
                Some(CompressionAlgorithm::Gzip),
                MessageLimits::unlimited(),
                1,
            )
            .expect("batched prost frame");
            expected.extend(
                encode_msg(
                    &message,
                    Some(CompressionAlgorithm::Gzip),
                    MessageLimits::unlimited(),
                    1,
                )
                .expect("independent prost frame")
                .concat(),
            );
        }
        assert_eq!(sink.finish().concat(), expected);
    }

    #[test]
    #[cfg(feature = "prost")]
    fn reusable_large_frames_match_separate_encodes_for_both_message_families() {
        #[derive(Clone, PartialEq, prost::Message)]
        struct Sample {
            #[prost(bytes = "vec", tag = "1")]
            payload: Vec<u8>,
        }

        fn check<T: CodecMessage>(
            message: &T,
            scratch: &mut EncodeScratch,
            compression: CompressionAlgorithm,
        ) {
            let mut sink = SegSink::new();
            append_frame(
                &mut sink,
                scratch,
                message,
                Some(compression),
                MessageLimits::unlimited(),
                6,
            )
            .expect("reusable compressed frame");
            let expected = encode_msg(message, Some(compression), MessageLimits::unlimited(), 6)
                .expect("independent compressed frame");
            assert_eq!(sink.finish().concat(), expected.concat());
        }

        let algorithms = [CompressionAlgorithm::Gzip, CompressionAlgorithm::Deflate];
        #[cfg(feature = "zstd")]
        let algorithms = algorithms.into_iter().chain([CompressionAlgorithm::Zstd]);
        for compression in algorithms {
            for noise in [false, true] {
                let mut native_scratch = EncodeScratch::new();
                let mut prost_scratch = EncodeScratch::new();
                for size in [ONE_MIB, 0, 1, 70 * 1024, ONE_MIB] {
                    let mut state = 0x1234_5678u32;
                    let body: Vec<u8> = (0..size)
                        .map(|_| {
                            state ^= state << 13;
                            state ^= state >> 17;
                            state ^= state << 5;
                            if noise {
                                state.to_le_bytes().first().copied().unwrap_or_default()
                            } else {
                                0
                            }
                        })
                        .collect();
                    let mut native = Payload::new();
                    native.set_body(body.clone());
                    check(&native, &mut native_scratch, compression);
                    check(
                        &crate::codec::prost::Message(Sample { payload: body }),
                        &mut prost_scratch,
                        compression,
                    );
                }
            }
        }
    }

    #[test]
    fn small_message_stays_single_segment() {
        // Fast-path guard: nothing over the threshold, one segment.
        let mut p = Payload::new();
        p.set_body(vec![0xABu8; 16]);
        let len = pbrs::Serialize::serialized_len(&p);
        let frame = frame_from_msg(&p, len).expect("frame");
        assert_eq!(frame.seg_count(), 1);
        assert_eq!(frame.total_len(), codec::HEADER_LEN + len);
    }

    #[test]
    #[cfg(feature = "copy-counts")]
    fn shared_send_removes_outbound_copy() {
        // SB-13: the 1 MiB field is witnessed as shared, and the encode
        // counter excludes it (only small head bytes remain). Lower bounds
        // for shared (parallel tests can only inflate); a generous upper
        // bound for encode (parallel tiny encodes add at most KiBs, while
        // a regression to full-copy would add the whole MiB).
        use crate::copy_counts::copy_counts;

        let msg = big_payload();
        let len = pbrs::Serialize::serialized_len(&msg);
        let before = copy_counts();
        let frame = frame_from_msg(&msg, len).expect("frame");
        let after = copy_counts();
        assert_eq!(frame.total_len(), codec::HEADER_LEN + len);
        assert!(after.shared_segments - before.shared_segments >= 1);
        assert!(after.shared_bytes - before.shared_bytes >= ONE_MIB as u64);
        assert!(after.encode_bytes - before.encode_bytes < 100_000);
    }

    #[test]
    fn closed_upload_reserves_only_one_prefix_before_a_shared_field() {
        let mut message = Payload::new();
        message.set_body(vec![42; pbrs::rt::SHARED_SEND_THRESHOLD]);
        let expected = frame_from_msg(&message, message.encoded_len())
            .expect("reference frame")
            .concat();
        for ready in [1, 16, 128, usize::MAX] {
            let mut sink = SegSink::new();
            append_frame_closed_upload(
                &mut sink,
                &mut EncodeScratch::new(),
                &message,
                None,
                MessageLimits::unlimited(),
                0,
                FrameBatchHint::ready(&message, None, ready),
            )
            .expect("closed upload");
            let frame = sink.finish();
            assert_eq!(frame.concat(), expected);
            assert_eq!(frame.seg_count(), 2);
            assert_eq!(frame.rest[0].as_ptr(), message.body().as_ptr());
            let prefix = frame.first.try_into_mut().expect("owned prefix");
            assert_eq!(prefix.capacity(), prefix.len(), "ready={ready}");
        }
    }

    #[test]
    fn a_shared_field_keeps_the_sinks_segment_allocation() {
        let payload = Bytes::from(vec![42; pbrs::rt::SHARED_SEND_THRESHOLD]);
        let mut sink = SegSink::new();
        write_uncompressed_prefix(&mut sink, u32::try_from(payload.len()).unwrap());
        sink.put_shared(&payload);
        let allocation = sink.segs.as_ptr();
        let frame = sink.finish();
        assert_eq!(frame.rest.as_ptr(), allocation);
        assert_eq!(frame.total_len(), payload.len() + codec::HEADER_LEN);
        assert_eq!(frame.rest.len(), 1);
        assert_eq!(frame.rest[0].as_ptr(), payload.as_ptr());
    }

    #[test]
    fn retained_output_charges_full_backing_and_reclaims_after_frame_drop() {
        let payload = vec![0xAB; 131073];
        let mut sink = SegSink::new();
        sink.reserve_new(payload.len() * 2);
        sink.put_slice(&payload);
        let capacity = sink.head.capacity();
        let pointer = sink.head.as_ptr();
        let frame = sink.take_reusing(true);
        assert_eq!(frame.first.as_ref(), payload);
        assert!(sink.head.is_empty());
        assert!(sink.head.capacity() < capacity);
        assert_eq!(sink.output_cache_state().1, Some(capacity));
        drop(frame);
        assert!(sink.prepare_encode());
        assert!(sink.head_lease.is_none());
        assert_eq!(sink.head.as_ptr(), pointer);
        assert_eq!(sink.head.capacity(), capacity);
        sink.put_slice(&payload);
        let next = sink.take_reusing(true);
        assert_eq!(next.first.as_ptr(), pointer);
        assert_eq!(next.first.as_ref(), payload);
    }

    #[test]
    fn retained_immutable_output_survives_an_independent_next_encode() {
        let payload = vec![0xAB; 131073];
        let mut sink = SegSink::new();
        sink.reserve_new(payload.len() * 2);
        sink.put_slice(&payload);
        let first = sink.take_reusing(true);
        let pointer = first.first.as_ptr();
        let can_retain = sink.prepare_encode();
        assert!(!can_retain);
        assert!(sink.head_lease.is_none());
        assert!(
            sink.head.capacity() > 0,
            "shared spare tail remains available"
        );
        let next = vec![0xCD; payload.len()];
        sink.reserve_new(next.len());
        sink.put_slice(&next);
        let second = sink.take_reusing(can_retain);
        assert_eq!(sink.output_cache_state(), (0, None));
        assert_eq!(second.first.as_ref(), next);
        assert_eq!(first.first.as_ptr(), pointer);
        assert_eq!(first.first.as_ref(), payload);
    }

    #[test]
    fn late_reclaim_can_hide_a_large_prefix_from_the_capacity_limit() {
        const MIB: usize = 1024 * 1024;
        let mut sink = SegSink::new();
        sink.reserve_new(3 * MIB);
        sink.put_slice(&vec![0xAB; 5 * MIB / 2]);
        let first = sink.take_reusing(true);
        assert_eq!(sink.output_cache_state().1, Some(3 * MIB));
        let can_retain = sink.prepare_encode();
        assert!(!can_retain);
        drop(first);

        // Growing the newly unique suffix can double the backing without
        // rebasing it. The suffix still appears to fit the 4 MiB limit.
        sink.reserve(3 * MIB + 1);
        sink.put_slice(b"x");
        let visible = sink.head.capacity();
        assert!(visible < 4 * MIB);
        let frame = sink.take_reusing(can_retain);
        assert_eq!(sink.output_cache_state(), (0, None));
        let mut backing = frame.first.try_into_mut().expect("frame owns the backing");
        assert!(backing.try_reclaim(4 * MIB));
        assert!(backing.capacity() > 4 * MIB);
        assert_eq!(backing.as_ref(), b"x");
    }

    #[test]
    fn oversized_backing_is_not_retained_for_a_short_output() {
        let mut sink = SegSink::new();
        sink.reserve_new(4 * 1024 * 1024 + 1);
        sink.put_slice(b"x");
        let frame = sink.take_reusing(true);
        assert_eq!(frame.first.as_ref(), b"x");
        assert!(sink.head_lease.is_none());
        assert_eq!(sink.head.capacity(), 0);
    }
}
