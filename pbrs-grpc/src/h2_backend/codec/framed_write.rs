use crate::h2_backend::codec::UserError;
use crate::h2_backend::codec::UserError::*;
use crate::h2_backend::frame::{self, Frame, FrameSize};
use crate::h2_backend::hpack;
use crate::h2_backend::tracing;

use bytes::{Buf, BufMut, BytesMut};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use std::io::{self, Cursor, IoSlice};

// A macro to get around a method needing to borrow &mut self
macro_rules! limited_write_buf {
    ($self:expr) => {{
        let limit = $self.max_frame_size() + frame::HEADER_LEN;
        $self.buf.get_mut().limit(limit)
    }};
}

#[derive(Debug)]
pub struct FramedWrite<T, B> {
    /// Upstream `AsyncWrite`
    inner: T,
    final_flush_done: bool,
    /// Set when a frame is buffered. Cleared after `poll_flush` succeeds.
    /// An empty, already-flushed codec does not touch the socket again.
    needs_flush: bool,

    encoder: Encoder<B>,
}

#[derive(Debug)]
struct Encoder<B> {
    /// HPACK encoder
    hpack: hpack::Encoder,

    /// Write buffer
    ///
    /// TODO: Should this be a ring buffer?
    buf: Cursor<BytesMut>,

    /// Rest of a header block that did not fit one frame.
    next: Option<frame::Continuation>,

    /// Large DATA payloads to write from their owner, in wire order. Each
    /// goes between two parts of `buf`.
    chained: Vec<Chained<B>>,

    /// Payload bytes in `chained` when each frame joined.
    chained_bytes: usize,

    /// The last chained DATA has an unsent tail that must go back to its
    /// stream before anything else is written.
    partial: bool,

    /// Written data frames, waiting for the prioritizer to reclaim them.
    written: Vec<frame::Data<B>>,

    /// Max frame size, this is specified by the peer
    max_frame_size: FrameSize,

    vectored: bool,
}

#[derive(Debug)]
struct Chained<B> {
    /// The current part of the payload follows `buf` up to here.
    head_end: usize,
    /// Payload bytes left in this part.
    part: usize,
    /// A payload over the frame limit becomes several DATA frames. Each later
    /// part has this size, except the last, and only its header in `buf`.
    step: usize,
    frame: frame::Data<B>,
}

impl<B: Buf> Chained<B> {
    /// Add the unwritten bytes from `at` on. Returns where the next frame
    /// continues in `bytes`, or `None` if something here did not fit.
    fn collect<'a>(
        &'a self,
        bytes: &'a [u8],
        mut at: usize,
        slices: &mut [IoSlice<'a>; MAX_SLICES],
        len: &mut usize,
    ) -> Option<usize> {
        if at < self.head_end {
            *slices.get_mut(*len)? = IoSlice::new(&bytes[at..self.head_end]);
            *len += 1;
            at = self.head_end;
        }
        let payload = self.frame.payload();
        let total = payload.remaining();
        if total == 0 {
            return Some(at);
        }
        if total == self.part {
            let free = (*len + 2).min(MAX_SLICES);
            let pieces = payload.chunks_vectored(&mut slices[*len..free]);
            let added = &slices[*len..*len + pieces];
            let size: usize = added.iter().map(|slice| slice.len()).sum();
            *len += pieces;
            // A `Buf` may expose only a prefix. What follows it has to wait
            // for the next write.
            return (size == total).then_some(at);
        }
        let mut body = payload.chunk();
        let mut left = total;
        let mut part = self.part;
        loop {
            let piece = body.get(..part).unwrap_or(body);
            *slices.get_mut(*len)? = IoSlice::new(piece);
            *len += 1;
            if piece.len() < part {
                return None;
            }
            body = &body[part..];
            left -= part;
            if left == 0 {
                return Some(at);
            }
            *slices.get_mut(*len)? = IoSlice::new(&bytes[at..at + frame::HEADER_LEN]);
            *len += 1;
            at += frame::HEADER_LEN;
            part = left.min(self.step);
        }
    }

    /// Consume `left` written bytes from `at` on. Returns what remains of both.
    fn advance(&mut self, mut at: usize, mut left: usize) -> (usize, usize) {
        loop {
            let head = left.min(self.head_end.saturating_sub(at));
            at += head;
            left -= head;
            let body = left.min(self.part);
            if body > 0 {
                self.frame.payload_mut().advance(body);
                self.part -= body;
                left -= body;
            }
            let rest = self.frame.payload().remaining();
            if self.part > 0 || rest == 0 {
                return (at, left);
            }
            self.head_end += frame::HEADER_LEN;
            self.part = rest.min(self.step);
        }
    }
}

/// Most DATA payloads to hand to the socket in one write.
///
/// A receiver that keeps up sleeps between writes, and waking it can take
/// the sender longer than copying 64 KiB. Messages that are already queued
/// therefore share a write.
const MAX_CHAINED: usize = 8;

/// No more frames join a write that has this much DATA. A kernel send is not
/// interruptible, so this also bounds the delay of the next control frame.
const MAX_CHAINED_BYTES: usize = 512 * 1024;

/// Messages below this size are written one at a time. Joining writes of
/// 32 KiB lost up to 20%: the receiver then waited for each larger write.
const MIN_JOIN_BYTES: usize = 48 * 1024;

/// Most of one stream's queued DATA to send before another stream has a turn,
/// unless the peer accepts larger frames than this.
const MAX_RUN: usize = 128 * 1024;

/// Most DATA of one stream in one turn: whole frames, up to [`MAX_RUN`] or one
/// frame. Up to [`super::MAX_DATA_PREFIX`] more may join if it ends the DATA.
pub(crate) const fn max_run(frame_len: usize) -> usize {
    if frame_len < MAX_RUN {
        MAX_RUN / frame_len * frame_len
    } else {
        frame_len
    }
}

/// Bounds the scratch space on the stack. The rest waits for the next write.
const MAX_SLICES: usize = 64;

/// Initialize the connection with this amount of write buffer.
///
/// The minimum MAX_FRAME_SIZE is 16kb, so always be able to send a HEADERS
/// frame that big.
const DEFAULT_BUFFER_CAPACITY: usize = 16 * 1_024;

/// Enough room for another small frame after copying a DATA payload.
const SMALL_PAYLOAD: usize = 4096;
const MIN_BUFFER_CAPACITY: usize = SMALL_PAYLOAD + frame::HEADER_LEN;

/// A short protobuf prefix can join the DATA header before the large tail.
const MAX_VECTORED_PREFIX: usize = 256;

// TODO: Make generic
impl<T, B> FramedWrite<T, B>
where
    T: AsyncWrite + Unpin,
    B: Buf,
{
    pub fn new(inner: T) -> FramedWrite<T, B> {
        let vectored = inner.is_write_vectored();
        FramedWrite {
            inner,
            final_flush_done: false,
            needs_flush: false,
            encoder: Encoder {
                hpack: hpack::Encoder::default(),
                buf: Cursor::new(BytesMut::with_capacity(DEFAULT_BUFFER_CAPACITY)),
                next: None,
                chained: Vec::new(),
                chained_bytes: 0,
                partial: false,
                written: Vec::new(),
                max_frame_size: frame::DEFAULT_MAX_FRAME_SIZE,
                vectored,
            },
        }
    }

    /// Returns `Ready` when `send` is able to accept a frame
    ///
    /// Calling this function may result in the current contents of the buffer
    /// to be flushed to `T`.
    pub fn poll_ready(&mut self, cx: &mut Context) -> Poll<io::Result<()>> {
        if !self.encoder.has_capacity() {
            // Try flushing
            ready!(self.flush(cx))?;

            if !self.encoder.has_capacity() {
                return Poll::Pending;
            }
        }

        Poll::Ready(Ok(()))
    }

    /// Returns whether a frame can be buffered without first flushing the
    /// underlying I/O object.
    pub(crate) fn has_capacity(&self) -> bool {
        self.encoder.has_capacity()
    }

    /// A previous `buffer` has not been flushed yet.
    #[inline]
    pub(crate) fn has_pending_flush(&self) -> bool {
        self.needs_flush
    }

    /// Buffer a frame.
    ///
    /// `poll_ready` must be called first to ensure that a frame may be
    /// accepted.
    pub fn buffer(&mut self, item: Frame<B>) -> Result<(), UserError> {
        self.needs_flush = true;
        self.encoder.buffer(item)
    }

    /// A flow-controlled slice keeps ownership of the unsent payload.
    #[inline(always)]
    pub(crate) fn buffer_data(
        &mut self,
        item: frame::Data<B>,
        partial: bool,
    ) -> Result<(), UserError> {
        self.needs_flush = true;
        self.encoder.buffer_data(item, partial)
    }

    /// Buffer a HEADERS frame the caller already matched.
    pub(crate) fn buffer_headers(&mut self, item: Box<frame::Headers>) -> Result<(), UserError> {
        self.needs_flush = true;
        self.encoder.buffer_headers(item)
    }

    /// Append a bare success trailer after a complete DATA. A single
    /// grpc-status field including any table update always fits a frame.
    pub(crate) fn buffer_status(&mut self, status: Box<frame::Headers>) {
        debug_assert!(status.is_stock_trailers() && status.is_end_stream());
        let mut buf = limited_write_buf!(self.encoder);
        let continuation = frame::Headers::encode_box(status, &mut self.encoder.hpack, &mut buf);
        assert!(continuation.is_none(), "unexpected status continuation");
    }

    /// Flush buffered data to the wire
    pub fn flush(&mut self, cx: &mut Context) -> Poll<io::Result<()>> {
        if !self.needs_flush {
            return Poll::Ready(Ok(()));
        }
        loop {
            while !self.encoder.is_empty() {
                let n = ready!(self.encoder.poll_write(cx, &mut self.inner))?;
                if n == 0 {
                    // No progress is possible; retrying would busy-loop.
                    return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
                }
            }

            match self.encoder.unset_frame() {
                ControlFlow::Continue => (),
                ControlFlow::Break => break,
            }
        }

        // Flush the upstream
        ready!(Pin::new(&mut self.inner).poll_flush(cx))?;
        self.needs_flush = false;

        Poll::Ready(Ok(()))
    }

    /// Close the codec
    pub fn shutdown(&mut self, cx: &mut Context) -> Poll<io::Result<()>> {
        if !self.final_flush_done {
            ready!(self.flush(cx))?;
            self.final_flush_done = true;
        }
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[must_use]
enum ControlFlow {
    Continue,
    Break,
}

impl<B> Encoder<B>
where
    B: Buf,
{
    /// Clear the bytes just written. A finished DATA frame is parked for
    /// reclaim; a header write leaves `next` empty. Continuation is the only
    /// arm that encodes again, so it stays out of this call.
    #[inline]
    fn unset_frame(&mut self) -> ControlFlow {
        self.buf.set_position(0);
        self.buf.get_mut().clear();

        if !self.chained.is_empty() {
            self.written
                .extend(self.chained.drain(..).map(|chained| chained.frame));
            self.chained_bytes = 0;
            self.partial = false;
        }
        match self.next.take() {
            Some(frame) => self.queue_continuation(frame),
            None => ControlFlow::Break,
        }
    }

    /// Write as much as the socket takes in one call, and advance past it.
    fn poll_write<T: AsyncWrite + Unpin>(
        &mut self,
        cx: &mut Context,
        io: &mut T,
    ) -> Poll<io::Result<usize>> {
        let start = self.buf.position() as usize;
        let n = {
            let bytes = self.buf.get_ref();
            let mut slices = [IoSlice::new(&[]); MAX_SLICES];
            let mut len = 0;
            let mut at = start;
            let mut whole = true;
            for chained in &self.chained {
                match chained.collect(bytes, at, &mut slices, &mut len) {
                    Some(next) => at = next,
                    None => {
                        whole = false;
                        break;
                    }
                }
            }
            if whole && at < bytes.len() && len < MAX_SLICES {
                slices[len] = IoSlice::new(&bytes[at..]);
                len += 1;
            }
            let io = Pin::new(io);
            if len > 1 && self.vectored {
                ready!(io.poll_write_vectored(cx, &slices[..len]))?
            } else {
                ready!(io.poll_write(cx, &slices[0]))?
            }
        };
        let (mut at, mut left) = (start, n);
        for chained in &mut self.chained {
            (at, left) = chained.advance(at, left);
            if left == 0 {
                break;
            }
        }
        self.buf.set_position((at + left) as u64);
        Poll::Ready(Ok(n))
    }

    #[cold]
    #[inline(never)]
    fn queue_continuation(&mut self, frame: frame::Continuation) -> ControlFlow {
        let mut buf = limited_write_buf!(self);
        if let Some(continuation) = frame.encode(&mut buf) {
            self.next = Some(continuation);
        }
        ControlFlow::Continue
    }

    fn buffer(&mut self, item: Frame<B>) -> Result<(), UserError> {
        // The caller already checked. Release builds do not repeat it.
        debug_assert!(self.has_capacity());

        match item {
            Frame::Data(v) => self.buffer_data(v, false)?,
            Frame::Headers(v) => self.buffer_headers(v)?,
            Frame::PushPromise(v) => {
                let mut buf = limited_write_buf!(self);
                if let Some(continuation) = (*v).encode(&mut self.hpack, &mut buf) {
                    self.next = Some(continuation);
                }
            }
            Frame::Settings(v) => {
                v.encode(self.buf.get_mut());
                tracing::trace!(rem = self.buf.remaining(), "encoded settings");
            }
            Frame::GoAway(v) => {
                v.encode(self.buf.get_mut());
                tracing::trace!(rem = self.buf.remaining(), "encoded go_away");
            }
            Frame::Ping(v) => {
                v.encode(self.buf.get_mut());
                tracing::trace!(rem = self.buf.remaining(), "encoded ping");
            }
            Frame::WindowUpdate(v) => {
                v.encode(self.buf.get_mut());
                tracing::trace!(rem = self.buf.remaining(), "encoded window_update");
            }

            Frame::Priority(_) => {
                /*
                v.encode(self.buf.get_mut());
                tracing::trace!("encoded priority; rem={:?}", self.buf.remaining());
                */
                unimplemented!();
            }
            Frame::Reset(v) => {
                v.encode(self.buf.get_mut());
                tracing::trace!(rem = self.buf.remaining(), "encoded reset");
            }
        }

        Ok(())
    }

    // Preserve the chained owner's lifetime when a send is split by
    // stream credit or frame size. A complete frame can share the current
    // buffer with its trailers if it leaves a small frame of headroom.
    #[inline]
    fn chain(&self, len: usize, partial: bool) -> bool {
        len >= SMALL_PAYLOAD
            && (partial
                || self.buf.get_ref().len() + frame::HEADER_LEN + len + MIN_BUFFER_CAPACITY
                    > DEFAULT_BUFFER_CAPACITY)
    }

    #[inline(always)]
    fn buffer_data(&mut self, mut v: frame::Data<B>, partial: bool) -> Result<(), UserError> {
        // Ensure that the payload is not greater than the max frame.
        let len = v.payload().remaining();

        let max = self.max_frame_size();
        if len > max_run(max) + super::MAX_DATA_PREFIX {
            return Err(PayloadTooBig);
        }

        if len > max || self.chain(len, partial) {
            self.chain_data(v, len, partial);
        } else {
            v.encode_chunk(self.buf.get_mut());

            // The chunk has been fully encoded, so there is no need to
            // keep it around
            assert_eq!(v.payload().remaining(), 0, "chunk not fully encoded");

            // Save off the last frame...
            self.written.push(v);
        }
        Ok(())
    }

    /// Keep the payload with its owner until it is written. The room for the
    /// headers was proved by `has_capacity`.
    fn chain_data(&mut self, mut v: frame::Data<B>, len: usize, partial: bool) {
        let step = self.max_frame_size();
        // Every frame must be large enough to replenish the receiver's
        // framing budget, so an odd size goes first and borrows from the last.
        let mut part = len - (len.div_ceil(step) - 1) * step;
        if part < len {
            part = part.max(crate::h2_backend::proto::DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD);
        }
        let end = v.is_end_stream();
        v.set_end_stream(end && part == len);
        let buf = self.buf.get_mut();
        buf.extend_from_slice(&v.head().encoded(part));
        let mut left = len - part;
        if left > 0 && part <= super::MAX_DATA_PREFIX {
            // Short enough to copy beside its header.
            buf.put(v.payload_mut().take(part));
            part = left.min(step);
            left -= part;
            v.set_end_stream(end && left == 0);
            buf.extend_from_slice(&v.head().encoded(part));
        }
        part -= self.copy_data_prefix(v.payload_mut(), part);
        let head_end = self.buf.get_ref().len();
        while left > 0 {
            let next = left.min(step);
            left -= next;
            v.set_end_stream(end && left == 0);
            let head = v.head().encoded(next);
            self.buf.get_mut().extend_from_slice(&head);
        }
        self.chained_bytes += v.payload().remaining();
        self.partial = partial;
        self.chained.push(Chained {
            head_end,
            part,
            step,
            frame: v,
        });
    }

    /// Returns how many of the next `part` bytes were copied.
    #[inline]
    fn copy_data_prefix(&mut self, payload: &mut B, part: usize) -> usize {
        if self.buf.get_ref().remaining() >= SMALL_PAYLOAD {
            return 0;
        }
        let first = payload.chunk().len();
        if first == payload.remaining() {
            return 0;
        }
        let headroom = SMALL_PAYLOAD - self.buf.remaining();
        // For vectored writes, absorbing just the leading protobuf prefix
        // lets a contiguous large tail use the existing two-slice write.
        // Preserve the bounded prefill for nonvectored or larger chunks.
        let copy_len = if self.vectored && first <= MAX_VECTORED_PREFIX {
            headroom.min(first)
        } else {
            headroom
        };
        let copy_len = copy_len.min(part).min(payload.remaining());
        self.buf.get_mut().put(payload.take(copy_len));
        copy_len
    }

    fn buffer_headers(&mut self, v: Box<frame::Headers>) -> Result<(), UserError> {
        let mut buf = limited_write_buf!(self);
        if let Some(continuation) = frame::Headers::encode_box(v, &mut self.hpack, &mut buf) {
            self.next = Some(continuation);
        }
        Ok(())
    }

    fn has_capacity(&self) -> bool {
        self.next.is_none()
            && (self.chained.is_empty() || self.can_join())
            && (self.buf.get_ref().capacity() - self.buf.get_ref().len() >= MIN_BUFFER_CAPACITY)
    }

    /// Whether another frame can share the write of a chained DATA.
    fn can_join(&self) -> bool {
        self.vectored
            && !self.partial
            && self.chained.len() < MAX_CHAINED
            && self.chained_bytes >= self.chained.len() * MIN_JOIN_BYTES
            && self.chained_bytes < MAX_CHAINED_BYTES
    }

    fn is_empty(&self) -> bool {
        !self.buf.has_remaining()
            && self
                .chained
                .iter()
                .all(|chained| !chained.frame.payload().has_remaining())
    }
}

impl<B> Encoder<B> {
    fn max_frame_size(&self) -> usize {
        self.max_frame_size as usize
    }
}

impl<T, B> FramedWrite<T, B> {
    /// Returns the max frame size that can be sent
    pub fn max_frame_size(&self) -> usize {
        self.encoder.max_frame_size()
    }

    /// Set the peer's max frame size.
    pub fn set_max_frame_size(&mut self, val: usize) {
        assert!(val <= frame::MAX_MAX_FRAME_SIZE as usize);
        self.encoder.max_frame_size = val as FrameSize;
    }

    /// Set the peer's header table size.
    pub fn set_header_table_size(&mut self, val: usize) {
        self.encoder.hpack.update_max_size(val);
    }

    /// Retrieve a data frame that has been sent, newest first. Only the
    /// newest can have an unsent tail.
    pub fn take_last_data_frame(&mut self) -> Option<frame::Data<B>> {
        self.encoder.written.pop()
    }

    /// Whether flush left a data frame for the prioritizer to reclaim.
    pub fn has_last_data_frame(&self) -> bool {
        !self.encoder.written.is_empty()
    }

    pub fn get_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}

impl<T: AsyncRead + Unpin, B> AsyncRead for FramedWrite<T, B> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

// We never project the Pin to `B`.
impl<T: Unpin, B> Unpin for FramedWrite<T, B> {}

#[cfg(any())]
mod unstable {
    use super::*;

    impl<T, B> FramedWrite<T, B> {
        pub fn get_ref(&self) -> &T {
            &self.inner
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "check encoded HTTP/2 bytes and leading-copy lengths"
)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use std::future::poll_fn;

    struct ShortWriter {
        bytes: Vec<u8>,
        vectored: bool,
        /// Most bytes to accept at a time.
        limit: usize,
        writes: usize,
    }

    impl ShortWriter {
        fn new(vectored: bool, limit: usize) -> Self {
            Self {
                bytes: Vec::new(),
                vectored,
                limit,
                writes: 0,
            }
        }
    }

    impl AsyncWrite for ShortWriter {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            let len = bytes.len().min(self.limit);
            self.writes += 1;
            self.bytes.extend(bytes.iter().take(len));
            Poll::Ready(Ok(len))
        }

        fn poll_write_vectored(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            slices: &[IoSlice<'_>],
        ) -> Poll<io::Result<usize>> {
            let (start, limit) = (self.bytes.len(), self.limit);
            self.writes += 1;
            self.bytes
                .extend(slices.iter().flat_map(|slice| slice.iter()).take(limit));
            Poll::Ready(Ok(self.bytes.len() - start))
        }

        fn is_write_vectored(&self) -> bool {
            self.vectored
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[tokio::test]
    async fn medium_data_leaves_a_trailer_slot_without_growing_the_buffer() {
        for vectored in [false, true] {
            let io = ShortWriter::new(vectored, 11);
            let mut writer = FramedWrite::new(io);
            let len = DEFAULT_BUFFER_CAPACITY - (MIN_BUFFER_CAPACITY + frame::HEADER_LEN);
            assert!(!writer.encoder.chain(len, false));
            assert!(writer.encoder.chain(len, true));
            assert!(writer.encoder.chain(len + 1, false));
            let bytes = Bytes::from(vec![0x7b; len]);
            let stream = 1_u32.into();
            writer
                .buffer_data(frame::Data::new(stream, bytes.clone()), false)
                .unwrap();
            assert!(writer.has_capacity());
            let sent = writer.take_last_data_frame().expect("copied DATA");
            assert!(!sent.payload().has_remaining());
            let mut trailers = http::HeaderMap::new();
            trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
            writer
                .buffer_headers(frame::Headers::trailers_boxed(stream, trailers))
                .unwrap();
            assert_eq!(
                writer.encoder.buf.get_ref().capacity(),
                DEFAULT_BUFFER_CAPACITY
            );
            poll_fn(|cx| writer.flush(cx)).await.unwrap();
            let written = &writer.inner.bytes;
            let end = frame::HEADER_LEN + len;
            assert_eq!(written.get(frame::HEADER_LEN..end), Some(bytes.as_ref()));
            assert_eq!(written.get(end + 3), Some(&1), "HEADERS");
            assert_eq!(written.get(end + 4), Some(&5), "END_STREAM | END_HEADERS");
        }
    }

    #[tokio::test]
    async fn chained_data_can_start_with_a_short_nonterminal_prefix() {
        for vectored in [false, true] {
            for extra in [1, 97, super::super::MAX_DATA_PREFIX] {
                for eos in [false, true] {
                    let mut writer = FramedWrite::new(ShortWriter::new(vectored, 11));
                    let stream = 1_u32.into();
                    let first =
                        extra.max(crate::h2_backend::proto::DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD);
                    let rest = 16384 + extra - first;
                    let body = Bytes::from(vec![0x7b; first]).chain(Bytes::from(vec![0x12; rest]));
                    let mut data = frame::Data::new(stream, body);
                    data.set_end_stream(eos);
                    writer.buffer_data(data, false).unwrap();
                    assert!(!writer.has_capacity());
                    poll_fn(|cx| writer.flush(cx)).await.unwrap();
                    assert!(
                        !writer
                            .take_last_data_frame()
                            .unwrap()
                            .payload()
                            .has_remaining()
                    );
                    assert!(writer.has_capacity());
                    let mut bytes = &writer.inner.bytes[..];
                    for (n, end, mark) in [(first, false, 0x7b), (rest, eos, 0x12)] {
                        assert_eq!(bytes.get_uint(3) as usize, n);
                        assert_eq!(bytes.get_u8(), 0);
                        assert_eq!(bytes.get_u8(), u8::from(end));
                        assert_eq!(bytes.get_u32(), 1);
                        assert!(bytes.get(..n).unwrap().iter().all(|b| *b == mark));
                        bytes.advance(n);
                    }
                    assert!(bytes.is_empty());
                }
            }
        }
    }

    #[tokio::test]
    async fn joined_status_follows_all_payload_chunks_through_short_writes() {
        for vectored in [false, true] {
            for chunk in [17, 8192] {
                let mut writer = FramedWrite::new(ShortWriter::new(vectored, 11));
                let stream = 1_u32.into();
                let body =
                    Bytes::from(vec![0x7b; chunk]).chain(Bytes::from(vec![0x12; 16384 - chunk]));
                writer
                    .buffer_data(frame::Data::new(stream, body), false)
                    .unwrap();
                let mut trailers = http::HeaderMap::new();
                trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
                writer.buffer_status(frame::Headers::trailers_boxed(stream, trailers));
                let head_end = writer.encoder.chained[0].head_end;
                assert!(writer.encoder.buf.get_ref().len() > head_end);
                assert!(!writer.has_capacity());
                poll_fn(|cx| writer.flush(cx)).await.unwrap();
                assert!(
                    !writer
                        .take_last_data_frame()
                        .unwrap()
                        .payload()
                        .has_remaining()
                );
                assert!(writer.has_capacity());
                let written = &writer.inner.bytes;
                let payload = written
                    .get(frame::HEADER_LEN..frame::HEADER_LEN + 16384)
                    .unwrap();
                assert!(payload.iter().take(chunk).all(|byte| *byte == 0x7b));
                assert!(payload.iter().skip(chunk).all(|byte| *byte == 0x12));
                let end = frame::HEADER_LEN + 16384;
                assert_eq!(written.get(end + 3), Some(&1));
                assert_eq!(written.get(end + 4), Some(&5));
            }
        }
    }

    /// Split a written buffer into frames.
    fn frames(mut bytes: &[u8]) -> Vec<(u8, u8, u32, Vec<u8>)> {
        let mut out = Vec::new();
        while bytes.has_remaining() {
            let len = bytes.get_uint(3) as usize;
            let (kind, flags, id) = (bytes.get_u8(), bytes.get_u8(), bytes.get_u32());
            out.push((kind, flags, id, bytes.copy_to_bytes(len).to_vec()));
        }
        out
    }

    #[tokio::test]
    async fn queued_messages_share_one_write_and_keep_their_order() {
        for (vectored, limit) in [(true, usize::MAX), (true, 11), (true, 20_000), (false, 9_000)] {
            let mut writer = FramedWrite::new(ShortWriter::new(vectored, limit));
            let mut expected = Vec::new();
            let mut sent = 0;
            for (id, len) in [(1_u32, 65_541), (3, 40), (5, 60_000), (1, 65_536), (7, 31)] {
                if !writer.has_capacity() {
                    poll_fn(|cx| writer.flush(cx)).await.unwrap();
                }
                let fill = id as u8;
                let body = Bytes::from(vec![fill; 30]).chain(Bytes::from(vec![fill; len - 30]));
                writer
                    .buffer_data(frame::Data::new(id.into(), body), false)
                    .unwrap();
                expected.push((id, vec![fill; len]));
                sent += 1;
            }
            poll_fn(|cx| writer.flush(cx)).await.unwrap();
            if limit == usize::MAX {
                assert_eq!(writer.inner.writes, 1, "one write for every message");
            }
            let mut written = Vec::<(u32, Vec<u8>)>::new();
            for (kind, _, id, body) in frames(&writer.inner.bytes) {
                assert_eq!(kind, 0);
                assert!(body.len() <= 16_384);
                match written.last_mut() {
                    Some((last, bytes)) if *last == id => bytes.extend(body),
                    _ => written.push((id, body)),
                }
            }
            assert!(written == expected, "vectored {vectored}, limit {limit}");
            while let Some(frame) = writer.take_last_data_frame() {
                assert!(!frame.payload().has_remaining());
                sent -= 1;
            }
            assert_eq!(sent, 0, "every payload comes back");
        }
    }

    #[tokio::test]
    async fn a_message_over_the_frame_limit_becomes_full_frames() {
        const MAX: usize = 16_384;
        for vectored in [false, true] {
            for (len, sizes) in [
                (MAX + 1, vec![256, MAX - 255]),
                (3 * MAX, vec![MAX; 3]),
                (4 * MAX + 5, vec![256, MAX, MAX, MAX, MAX - 251]),
                (2 * MAX + 5_000, vec![5_000, MAX, MAX]),
            ] {
                let mut writer = FramedWrite::new(ShortWriter::new(vectored, 7_000));
                let mut data = frame::Data::new(1_u32.into(), Bytes::from(vec![0x7b; len]));
                data.set_end_stream(true);
                writer.buffer_data(data, false).unwrap();
                poll_fn(|cx| writer.flush(cx)).await.unwrap();
                let frames = frames(&writer.inner.bytes);
                let found: Vec<_> = frames.iter().map(|frame| frame.3.len()).collect();
                assert_eq!(found, sizes);
                let ends: Vec<_> = frames.iter().map(|frame| frame.1).collect();
                assert_eq!(ends.iter().sum::<u8>(), 1);
                assert_eq!(ends.last(), Some(&1), "END_STREAM only on the last");
            }
        }
    }

    #[tokio::test]
    async fn nothing_joins_a_frame_whose_tail_must_come_back() {
        let mut writer = FramedWrite::new(ShortWriter::new(true, 11));
        let data = || frame::Data::new(1_u32.into(), Bytes::from(vec![0x7b; 65_536]));
        let short = frame::Data::new(1_u32.into(), Bytes::from(vec![0x7b; 16_384]));
        writer.buffer_data(short, false).unwrap();
        assert!(!writer.has_capacity(), "too short to share a write");
        poll_fn(|cx| writer.flush(cx)).await.unwrap();
        writer.buffer_data(data(), false).unwrap();
        assert!(writer.has_capacity());
        writer.buffer_data(data(), true).unwrap();
        assert!(!writer.has_capacity());
        poll_fn(|cx| writer.flush(cx)).await.unwrap();
        assert!(writer.has_capacity());
    }

    #[tokio::test]
    async fn data_prefill_retains_large_tail_with_a_short_vectored_prefix() {
        const PREFIX: &[u8] = b"gRPC and protobuf prefix";
        let tail = Bytes::from(vec![0xab; 12 * 1024]);
        for optimized in [false, true] {
            for vectored in [false, true] {
                for prefix in [b"".as_slice(), PREFIX] {
                    let io = ShortWriter::new(vectored, 11);
                    let mut writer = FramedWrite::new(io);
                    let body = Bytes::from_static(prefix).chain(tail.clone());
                    let mut data = frame::Data::new(1_u32.into(), body);
                    data.set_end_stream(true);
                    if optimized {
                        writer.buffer_data(data, false).unwrap();
                    } else {
                        writer.buffer(Frame::Data(data)).unwrap();
                    }
                    let expected_head = if vectored || prefix.is_empty() {
                        frame::HEADER_LEN + prefix.len()
                    } else {
                        SMALL_PAYLOAD
                    };
                    assert_eq!(writer.encoder.buf.get_ref().len(), expected_head);
                    poll_fn(|cx| writer.flush(cx)).await.unwrap();
                    let encoded = &writer.inner.bytes;
                    let payload = encoded.get(frame::HEADER_LEN..).expect("DATA header");
                    assert_eq!(encoded.get(4).copied(), Some(1), "END_STREAM");
                    assert_eq!(payload.len(), prefix.len() + tail.len());
                    assert!(payload.starts_with(prefix));
                    assert_eq!(payload.get(prefix.len()..).unwrap(), tail.as_ref());
                }
            }
        }
    }
}
