use crate::h2_backend::frame::{self, Frame, Kind, Reason};
use crate::h2_backend::frame::{
    DEFAULT_MAX_FRAME_SIZE, DEFAULT_SETTINGS_HEADER_TABLE_SIZE, MAX_MAX_FRAME_SIZE,
};
use crate::h2_backend::proto::Error;

use crate::h2_backend::hpack;
use crate::h2_backend::tracing;

use futures_core::Stream;

use bytes::{Buf, BufMut, BytesMut};

use std::collections::VecDeque;
use std::fmt;
use std::io;

use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::AsyncRead;
use tokio_util::codec::Decoder;
use tokio_util::io::poll_read_buf;

// 16 MB "sane default" taken from golang http2
const DEFAULT_SETTINGS_MAX_HEADER_LIST_SIZE: usize = 16 << 20;

#[derive(Debug)]
pub struct FramedRead<T> {
    inner: T,
    decoder: H2FrameDecoder,
    buf: BytesMut,
    terminated: bool,
    // An oversized allocation can later hold many small frames. Keep its
    // history until the exhausted buffer rolls over.
    oversized: bool,

    // Wire length of the last DATA frame. Large ones usually repeat. Zero
    // after a run of other frames.
    last_data: usize,
    other_frames: u8,

    // Read buffers whose frames an application may still hold. Reusing one
    // avoids faulting in fresh pages for every large message.
    spares: VecDeque<BytesMut>,

    // hpack decoder state
    hpack: hpack::Decoder,

    max_header_list_size: usize,

    max_continuation_frames: usize,

    partial: Option<Partial>,
}

/// Partially loaded headers frame
#[derive(Debug)]
struct Partial {
    /// Empty frame
    frame: Continuable,

    /// Partial header payload
    buf: BytesMut,

    continuation_frames_count: usize,
}

const INITIAL_READ_BUFFER_CAPACITY: usize = 68 * 1024;
// One DATA frame of the default limit and a short one. Larger frames can
// still use the full negotiated size while a read is in progress.
const IDLE_READ_BUFFER_LIMIT: usize =
    crate::config::DEFAULT_MAX_FRAME_SIZE as usize + frame::HEADER_LEN + SHORT_FRAME_ROOM;

#[derive(Debug)]
enum Continuable {
    Headers(frame::Headers),
    PushPromise(frame::PushPromise),
}

impl<T> FramedRead<T> {
    pub fn new(io: T) -> FramedRead<T> {
        // The connection installs its HTTP/2 frame limit before reading.
        let max_frame_len = 8 * 1024 * 1024;
        let max_header_list_size = DEFAULT_SETTINGS_MAX_HEADER_LIST_SIZE;
        let max_continuation_frames =
            calc_max_continuation_frames(max_header_list_size, max_frame_len);
        FramedRead {
            inner: io,
            decoder: H2FrameDecoder::new(max_frame_len),
            buf: BytesMut::with_capacity(INITIAL_READ_BUFFER_CAPACITY),
            terminated: false,
            oversized: false,
            last_data: 0,
            other_frames: 0,
            spares: VecDeque::new(),
            hpack: hpack::Decoder::new(DEFAULT_SETTINGS_HEADER_TABLE_SIZE),
            max_header_list_size,
            max_continuation_frames,
            partial: None,
        }
    }

    #[inline]
    pub(super) fn has_spare_buffers(&self) -> bool {
        !self.spares.is_empty()
    }

    pub(super) fn release_spare_buffers(&mut self) {
        self.spares = VecDeque::new();
        self.last_data = 0;
    }

    pub fn get_ref(&self) -> &T {
        &self.inner
    }

    pub fn get_mut(&mut self) -> &mut T {
        &mut self.inner
    }

    /// Returns the current max frame size setting
    #[inline]
    pub fn max_frame_size(&self) -> usize {
        self.decoder.max_frame_len
    }

    /// Updates the max frame size setting.
    ///
    /// Must be within 16,384 and 16,777,215.
    #[inline]
    pub fn set_max_frame_size(&mut self, val: usize) {
        assert!(DEFAULT_MAX_FRAME_SIZE as usize <= val && val <= MAX_MAX_FRAME_SIZE as usize);
        self.decoder.max_frame_len = val;
        // Update max CONTINUATION frames too, since its based on this
        self.max_continuation_frames = calc_max_continuation_frames(self.max_header_list_size, val);
    }

    /// Update the max header list size setting.
    #[inline]
    pub fn set_max_header_list_size(&mut self, val: usize) {
        self.max_header_list_size = val;
        // Update max CONTINUATION frames too, since its based on this
        self.max_continuation_frames = calc_max_continuation_frames(val, self.max_frame_size());
    }

    /// Update the header table size setting.
    #[inline]
    pub fn set_header_table_size(&mut self, val: usize) {
        self.hpack.queue_size_update(val);
    }
}

fn calc_max_continuation_frames(header_max: usize, frame_max: usize) -> usize {
    // At least this many frames needed to use max header list size
    let min_frames_for_list = (header_max / frame_max).max(1);
    // Some padding for imperfectly packed frames
    // 25% without floats
    let padding = min_frames_for_list >> 2;
    min_frames_for_list.saturating_add(padding).max(5)
}

/// Decodes a frame.
///
/// This method is intentionally de-generified and outlined because it is very large.
/// SETTINGS, PING, and the other control kinds stay in a cold function so the
/// DATA and HEADERS path does not reserve their stack.
#[inline(never)]
fn decode_frame(
    hpack: &mut hpack::Decoder,
    max_header_list_size: usize,
    max_continuation_frames: usize,
    partial_inout: &mut Option<Partial>,
    mut bytes: BytesMut,
) -> Result<Option<Frame>, Error> {
    // Parse the head
    let head = frame::Head::parse(&bytes);

    if partial_inout.is_some() && head.kind() != Kind::Continuation {
        return Err(expected_continuation(head.kind()));
    }

    let kind = head.kind();

    macro_rules! header_block {
        ($frame:ident, $head:ident, $bytes:ident) => ({
            // Drop the frame header
            $bytes.advance(frame::HEADER_LEN);

            // `Headers::load` already boxes the empty block beside its
            // literal. Boxing again would copy the 288-byte frame.
            let (mut frame, mut payload) = match frame::$frame::load($head, $bytes) {
                Ok((headers, payload)) => (headers, payload),
                Err(frame::Error::InvalidDependencyId) => {
                    proto_err!(stream: "invalid HEADERS dependency ID");
                    // A stream cannot depend on itself. An endpoint MUST
                    // treat this as a stream error (Section 5.4.2) of type
                    // `PROTOCOL_ERROR`.
                    return Err(Error::library_reset($head.stream_id(), Reason::PROTOCOL_ERROR));
                },
                Err(e) => {
                    proto_err!(conn: "failed to load frame; err={:?}", e);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            };

            let is_end_headers = frame.is_end_headers();

            // Load the HPACK encoded headers
            match frame.load_hpack(&mut payload, max_header_list_size, hpack) {
                Ok(_) => {},
                Err(frame::Error::Hpack(hpack::DecoderError::NeedMore(_))) if !is_end_headers => {},
                Err(frame::Error::MalformedMessage) => {
                    let id = $head.stream_id();
                    proto_err!(stream: "malformed header block; stream={:?}", id);
                    return Err(Error::library_reset(id, Reason::PROTOCOL_ERROR));
                },
                Err(frame::Error::HeaderListWayTooLarge) => {
                    proto_err!(conn: "decoded header list size over abuse limit");
                    return Err(Error::library_go_away_data(
                        Reason::ENHANCE_YOUR_CALM,
                        "header_list_way_too_large",
                    ));
                },
                Err(e) => {
                    proto_err!(conn: "failed HPACK decoding; err={:?}", e);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            }

            if is_end_headers {
                Frame::$frame(frame)
            } else {
                tracing::trace!("loaded partial header block");
                // Defer returning the frame
                *partial_inout = Some(Partial {
                    frame: Continuable::$frame(*frame),
                    buf: payload,
                    continuation_frames_count: 0,
                });

                return Ok(None);
            }
        });
    }

    let frame = match kind {
        Kind::Data => {
            bytes.advance(frame::HEADER_LEN);
            let res = frame::Data::load(head, bytes.freeze());

            // TODO: Should this always be connection level? Probably not...
            res.map_err(data_frame_load_failed)?.into()
        }
        Kind::Headers => header_block!(Headers, head, bytes),
        _ => {
            return decode_frame_other(
                hpack,
                max_header_list_size,
                max_continuation_frames,
                partial_inout,
                head,
                bytes,
            );
        }
    };

    Ok(Some(frame))
}

/// Control frames. A gRPC connection's steady state is DATA and HEADERS.
#[cold]
#[inline(never)]
fn decode_frame_other(
    hpack: &mut hpack::Decoder,
    max_header_list_size: usize,
    max_continuation_frames: usize,
    partial_inout: &mut Option<Partial>,
    head: frame::Head,
    mut bytes: BytesMut,
) -> Result<Option<Frame>, Error> {
    macro_rules! header_block {
        ($frame:ident, $head:ident, $bytes:ident) => ({
            $bytes.advance(frame::HEADER_LEN);
            let (mut frame, mut payload) = match frame::$frame::load($head, $bytes) {
                Ok(res) => res,
                Err(frame::Error::InvalidDependencyId) => {
                    proto_err!(stream: "invalid HEADERS dependency ID");
                    return Err(Error::library_reset($head.stream_id(), Reason::PROTOCOL_ERROR));
                },
                Err(e) => {
                    proto_err!(conn: "failed to load frame; err={:?}", e);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            };
            let is_end_headers = frame.is_end_headers();
            match frame.load_hpack(&mut payload, max_header_list_size, hpack) {
                Ok(_) => {},
                Err(frame::Error::Hpack(hpack::DecoderError::NeedMore(_))) if !is_end_headers => {},
                Err(frame::Error::MalformedMessage) => {
                    let id = $head.stream_id();
                    proto_err!(stream: "malformed header block; stream={:?}", id);
                    return Err(Error::library_reset(id, Reason::PROTOCOL_ERROR));
                },
                Err(frame::Error::HeaderListWayTooLarge) => {
                    proto_err!(conn: "decoded header list size over abuse limit");
                    return Err(Error::library_go_away_data(
                        Reason::ENHANCE_YOUR_CALM,
                        "header_list_way_too_large",
                    ));
                },
                Err(e) => {
                    proto_err!(conn: "failed HPACK decoding; err={:?}", e);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            }
            if is_end_headers {
                frame.into()
            } else {
                tracing::trace!("loaded partial header block");
                *partial_inout = Some(Partial {
                    frame: Continuable::$frame(frame),
                    buf: payload,
                    continuation_frames_count: 0,
                });
                return Ok(None);
            }
        });
    }

    let frame = match head.kind() {
        Kind::Settings => frame::Settings::load(head, &bytes[frame::HEADER_LEN..])
            .map_err(Error::library_go_away)?
            .into(),
        Kind::Ping => frame::Ping::load(head, &bytes[frame::HEADER_LEN..])
            .map_err(Error::library_go_away)?
            .into(),
        Kind::WindowUpdate => {
            let res = frame::WindowUpdate::load(head, &bytes[frame::HEADER_LEN..]);
            res.map_err(|e| {
                proto_err!(conn: "failed to load WINDOW_UPDATE frame; err={:?}", e);
                Error::library_go_away(Reason::PROTOCOL_ERROR)
            })?
            .into()
        }
        Kind::Reset => {
            let res = frame::Reset::load(head, &bytes[frame::HEADER_LEN..]);
            res.map_err(|e| {
                proto_err!(conn: "failed to load RESET frame; err={:?}", e);
                Error::library_go_away(Reason::PROTOCOL_ERROR)
            })?
            .into()
        }
        Kind::GoAway => {
            let res = frame::GoAway::load(&bytes[frame::HEADER_LEN..]);
            res.map_err(|e| {
                proto_err!(conn: "failed to load GO_AWAY frame; err={:?}", e);
                Error::library_go_away(Reason::PROTOCOL_ERROR)
            })?
            .into()
        }
        Kind::PushPromise => header_block!(PushPromise, head, bytes),
        Kind::Priority => {
            if head.stream_id() == 0 {
                // Invalid stream identifier
                proto_err!(conn: "invalid stream ID 0");
                return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
            }

            match frame::Priority::load(head, &bytes[frame::HEADER_LEN..]) {
                Ok(frame) => frame.into(),
                Err(frame::Error::InvalidDependencyId) => {
                    // A stream cannot depend on itself. An endpoint MUST
                    // treat this as a stream error (Section 5.4.2) of type
                    // `PROTOCOL_ERROR`.
                    let id = head.stream_id();
                    proto_err!(stream: "PRIORITY invalid dependency ID; stream={:?}", id);
                    return Err(Error::library_reset(id, Reason::PROTOCOL_ERROR));
                }
                Err(e) => {
                    proto_err!(conn: "failed to load PRIORITY frame; err={:?};", e);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            }
        }
        Kind::Continuation => {
            let is_end_headers = (head.flag() & 0x4) == 0x4;

            let mut partial = match partial_inout.take() {
                Some(partial) => partial,
                None => {
                    proto_err!(conn: "received unexpected CONTINUATION frame");
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            };

            // The stream identifiers must match
            if partial.frame.stream_id() != head.stream_id() {
                proto_err!(conn: "CONTINUATION frame stream ID does not match previous frame stream ID");
                return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
            }

            // Check for CONTINUATION flood
            if is_end_headers {
                partial.continuation_frames_count = 0;
            } else {
                let cnt = partial.continuation_frames_count + 1;
                if cnt > max_continuation_frames {
                    tracing::debug!("too_many_continuations, max = {}", max_continuation_frames);
                    return Err(Error::library_go_away_data(
                        Reason::ENHANCE_YOUR_CALM,
                        "too_many_continuations",
                    ));
                } else {
                    partial.continuation_frames_count = cnt;
                }
            }

            // Extend the buf
            if partial.buf.is_empty() {
                partial.buf = bytes.split_off(frame::HEADER_LEN);
            } else {
                if partial.frame.is_over_size() {
                    // If there was left over bytes previously, they may be
                    // needed to continue decoding, even though we will
                    // be ignoring this frame. This is done to keep the HPACK
                    // decoder state up-to-date.
                    //
                    // Still, we need to be careful, because if a malicious
                    // attacker were to try to send a gigantic string, such
                    // that it fits over multiple header blocks, we could
                    // grow memory uncontrollably again, and that'd be a shame.
                    //
                    // Instead, we use a simple heuristic to determine if
                    // we should continue to ignore decoding, or to tell
                    // the attacker to go away.
                    if partial.buf.len() + bytes.len() > max_header_list_size {
                        proto_err!(conn: "CONTINUATION frame header block size over ignorable limit");
                        return Err(Error::library_go_away(Reason::COMPRESSION_ERROR));
                    }
                }
                partial.buf.extend_from_slice(&bytes[frame::HEADER_LEN..]);
            }

            match partial
                .frame
                .load_hpack(&mut partial.buf, max_header_list_size, hpack)
            {
                Ok(_) => {}
                Err(frame::Error::Hpack(hpack::DecoderError::NeedMore(_))) if !is_end_headers => {}
                Err(frame::Error::MalformedMessage) => {
                    let id = head.stream_id();
                    proto_err!(stream: "malformed CONTINUATION frame; stream={:?}", id);
                    return Err(Error::library_reset(id, Reason::PROTOCOL_ERROR));
                }
                Err(frame::Error::HeaderListWayTooLarge) => {
                    proto_err!(conn: "decoded CONTINUATION header list size over abuse limit");
                    return Err(Error::library_go_away_data(
                        Reason::ENHANCE_YOUR_CALM,
                        "header_list_way_too_large",
                    ));
                }
                Err(e) => {
                    proto_err!(conn: "failed HPACK decoding; err={:?}", e);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            }

            if is_end_headers {
                partial.frame.into()
            } else {
                *partial_inout = Some(partial);
                return Ok(None);
            }
        }
        Kind::Unknown => {
            // Unknown frames are ignored
            return Ok(None);
        }
        Kind::Data | Kind::Headers => {
            unreachable!("DATA and HEADERS are decoded before the control-frame path");
        }
    };

    Ok(Some(frame))
}

#[cold]
#[inline(never)]
fn expected_continuation(kind: Kind) -> Error {
    proto_err!(conn: "expected CONTINUATION, got {:?}", kind);
    Error::library_go_away(Reason::PROTOCOL_ERROR)
}

#[cold]
#[inline(never)]
fn data_frame_load_failed(err: frame::Error) -> Error {
    proto_err!(conn: "failed to load DATA frame; err={:?}", err);
    Error::library_go_away(Reason::PROTOCOL_ERROR)
}

impl<T: AsyncRead + Unpin> FramedRead<T> {
    fn poll_frame(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<Option<BytesMut>>> {
        loop {
            if let Some(bytes) = self.decoder.decode(&mut self.buf)? {
                self.oversized |= bytes.len() >= INITIAL_READ_BUFFER_CAPACITY;
                // A peer may cut a short DATA frame off each large message.
                let sizes_buffer =
                    bytes.len() >= LARGE_DATA_FRAME || self.last_data < LARGE_DATA_FRAME;
                if sizes_buffer && bytes.get(HEAD_LEN) == Some(&(Kind::Data as u8)) {
                    self.last_data = bytes.len();
                    self.other_frames = 0;
                } else if self.last_data != 0 {
                    self.other_frames += 1;
                    if self.other_frames == MAX_OTHER_FRAMES {
                        self.last_data = 0;
                        self.other_frames = 0;
                    }
                }
                return Poll::Ready(Ok(Some(bytes)));
            }
            let _rest = match self.decoder.state {
                ReadState::Data(total) => crate::bulk_read::expect(total, self.buf.len()),
                ReadState::Head => None,
            };
            if (LARGE_DATA_FRAME..=MAX_REUSED_FRAME).contains(&self.last_data) {
                let read = self.poll_large(cx);
                self.decoder.window = self.decoder.window.max(self.buf.capacity());
                if read.is_pending() && self.oversized && self.buf.len() < HEAD_LEN {
                    self.reclaim_idle_buffer();
                }
                if ready!(read)? == 0 {
                    return Poll::Ready(self.decoder.decode_eof(&mut self.buf));
                }
                continue;
            }
            // A 64 KiB frame can leave a short tail. Reclaim empty storage
            // before a split read, but keep using the tail if a frame is held.
            let room = self.buf.is_empty() && self.buf.try_reclaim(4 * 1024);
            let read = if room || self.buf.try_reclaim(1) {
                poll_read_buf(Pin::new(&mut self.inner), cx, &mut self.buf)
            } else {
                self.poll_exhausted(cx)
            };
            // Record the window before splitting out frames. A held payload
            // can hide the consumed prefix from try_reclaim at the next idle.
            self.decoder.window = self.decoder.window.max(self.buf.capacity());
            if read.is_pending() && self.oversized && self.buf.len() < HEAD_LEN {
                self.reclaim_idle_buffer();
            }
            if ready!(read)? == 0 {
                return Poll::Ready(self.decoder.decode_eof(&mut self.buf));
            }
        }
    }

    /// Move the unread bytes to a buffer of at least `size` bytes, preferring
    /// one whose frames have all been dropped. The old buffer becomes the last
    /// spare. Returns whether the new one was a spare.
    fn replace_buffer(&mut self, size: usize) -> bool {
        let released = self
            .spares
            .iter_mut()
            .rposition(|spare| spare.try_reclaim(size))
            .and_then(|at| self.spares.remove(at));
        let reused = released.is_some();
        let next = released.unwrap_or_else(|| BytesMut::with_capacity(size));
        let mut full = std::mem::replace(&mut self.buf, next);
        self.buf.extend_from_slice(&full);
        full.clear();
        let keep = (MAX_SPARE_BUFFERS * IDLE_READ_BUFFER_LIMIT / size).clamp(1, MAX_SPARE_BUFFERS);
        while self.spares.len() >= keep {
            self.spares.pop_front();
        }
        self.spares.push_back(full);
        self.decoder.window = self.buf.capacity();
        reused
    }

    /// No input came for a buffer that replaced one still in use. Go back, so
    /// that an idle connection does not hold both.
    fn restore_buffer(&mut self, reused: bool, window: usize) {
        if let Some(full) = self.spares.pop_back() {
            // An allocation too large to keep idle goes with its last frame.
            let full = if window > IDLE_READ_BUFFER_LIMIT {
                BytesMut::new()
            } else {
                full
            };
            let empty = std::mem::replace(&mut self.buf, full);
            if reused {
                self.spares.push_back(empty);
            }
            self.decoder.window = window.min(IDLE_READ_BUFFER_LIMIT);
        }
    }

    /// Read up to a frame boundary while a peer sends large DATA frames.
    ///
    /// Reading past the boundary leaves the start of the next frame at the
    /// end of a buffer that cannot hold it, so that start is copied. A read
    /// that fills its buffer also tells Tokio that more input may be ready,
    /// while a short read sends the connection back to the poller.
    fn poll_large(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<usize>> {
        let len = self.buf.len();
        let total = match self.decoder.state {
            ReadState::Data(total) => total,
            ReadState::Head => self.last_data,
        };
        let need = total - len;
        let window = self.decoder.window;
        // `decode` stages the growth of a frame larger than any before it.
        let replaced = (total <= self.last_data.max(INITIAL_READ_BUFFER_CAPACITY)
            && !self.buf.try_reclaim(need))
        .then(|| self.replace_buffer((total + SHORT_FRAME_ROOM).max(INITIAL_READ_BUFFER_CAPACITY)));
        let spare = self.buf.capacity() - len;
        let limit = need + spare.saturating_sub(need) / self.last_data * self.last_data;
        let mut buf = (&mut self.buf).limit(limit);
        let read = poll_read_buf(Pin::new(&mut self.inner), cx, &mut buf);
        if let Some(reused) = replaced {
            if len == 0 && !matches!(read, Poll::Ready(Ok(1..))) {
                self.restore_buffer(reused, window);
            }
        }
        read
    }

    #[cold]
    fn reclaim_idle_buffer(&mut self) {
        // A consumed prefix can hide most of the allocation. Probe one
        // byte past the limit before deciding whether to keep the buffer.
        let room = IDLE_READ_BUFFER_LIMIT - self.buf.len();
        if self.decoder.window > IDLE_READ_BUFFER_LIMIT || self.buf.try_reclaim(room + 1) {
            self.buf = BytesMut::from(&self.buf[..]);
            self.oversized = false;
            self.decoder.window = self.buf.capacity();
        } else {
            // Restore the full window at offset zero when possible. A short
            // tail can otherwise double the allocation on the next upload.
            let _ = self.buf.try_reclaim(room);
        }
    }

    // The last frame still owns the full allocation. Wait for input before
    // replacing it. If that frame drops during Pending, poll_frame reclaims
    // the original allocation on the next poll. Only a partial length
    // prefix can remain here because the decoder reserves unfinished bodies.
    #[cold]
    fn poll_exhausted(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<usize>> {
        debug_assert!(self.buf.len() < HEAD_LEN);
        if self.oversized {
            // Keep the normal rollover after a large frame. Reclaiming it on
            // the next poll could otherwise pin a multi-MiB idle buffer.
            self.buf.reserve(1);
            self.oversized = self.buf.capacity() > INITIAL_READ_BUFFER_CAPACITY;
            self.decoder.window = self.buf.capacity();
            return poll_read_buf(Pin::new(&mut self.inner), cx, &mut self.buf);
        }
        // Enough space for small control or DATA frames without allocating
        // a fresh receive buffer just to discover that input is pending.
        let mut scratch = [0; 128];
        let mut read = tokio::io::ReadBuf::new(&mut scratch[self.buf.len()..]);
        ready!(Pin::new(&mut self.inner).poll_read(cx, &mut read))?;
        let filled = read.filled();
        self.buf.extend_from_slice(filled);
        Poll::Ready(Ok(filled.len()))
    }
}

impl<T> Stream for FramedRead<T>
where
    T: AsyncRead + Unpin,
{
    type Item = Result<Frame, Error>;

    // The caller matches the frame immediately. Keeping this out of line
    // copied the frame into the poll slot and then out again.
    #[inline(always)]
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.terminated {
            return Poll::Ready(None);
        }
        loop {
            let bytes = match ready!(self.poll_frame(cx)) {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    self.terminated = true;
                    return Poll::Ready(None);
                }
                Err(e) => {
                    self.terminated = true;
                    return Poll::Ready(Some(Err(map_err(e))));
                }
            };

            let Self {
                ref mut hpack,
                max_header_list_size,
                ref mut partial,
                max_continuation_frames,
                ..
            } = *self;
            // Move a decoded frame straight into the poll result. The `?`
            // form parked it in a side slot and copied it again.
            match decode_frame(
                hpack,
                max_header_list_size,
                max_continuation_frames,
                partial,
                bytes,
            ) {
                Ok(Some(frame)) => return Poll::Ready(Some(Ok(frame))),
                Ok(None) => {}
                Err(err) => return Poll::Ready(Some(Err(err))),
            }
        }
    }
}

fn map_err(err: io::Error) -> Error {
    if let io::ErrorKind::InvalidData = err.kind() {
        if let Some(custom) = err.get_ref() {
            if custom.is::<FrameTooBig>() {
                return Error::library_go_away(Reason::FRAME_SIZE_ERROR);
            }
        }
    }
    err.into()
}

/// The first three bytes of the nine-byte HTTP/2 header give the payload length.
/// Grow only when the unfinished frame cannot fit in the current buffer.
#[derive(Debug)]
struct H2FrameDecoder {
    max_frame_len: usize,
    state: ReadState,
    // Conservative bound on the backing allocation, including consumed frames.
    window: usize,
}

#[derive(Debug)]
enum ReadState {
    Head,
    Data(usize),
}

const HEAD_LEN: usize = 3;
// Smaller frames share a buffer well enough without matching their size.
const LARGE_DATA_FRAME: usize = 16 * 1024;
// Room beside a large frame for the short one that came before it. Without
// it the large frame would miss a few bytes and move to another buffer.
const SHORT_FRAME_ROOM: usize = 4 * 1024;
const MAX_REUSED_FRAME: usize = IDLE_READ_BUFFER_LIMIT - SHORT_FRAME_ROOM;
// Enough for the frames read between two turns of the readers.
const MAX_SPARE_BUFFERS: usize = 4;
const MAX_OTHER_FRAMES: u8 = 8;

impl H2FrameDecoder {
    fn new(max_frame_len: usize) -> Self {
        Self {
            max_frame_len,
            state: ReadState::Head,
            window: INITIAL_READ_BUFFER_CAPACITY,
        }
    }
}

impl Decoder for H2FrameDecoder {
    type Item = BytesMut;
    type Error = io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> io::Result<Option<BytesMut>> {
        let total = match self.state {
            ReadState::Data(n) => n,
            ReadState::Head => match read_total(src, self.max_frame_len)? {
                Some(n) => n,
                None => return Ok(None),
            },
        };
        if src.len() < total {
            // Small frames share a buffer. For larger frames, use the space
            // already available before reserving the rest of the payload.
            if src.capacity() < total
                && (total <= INITIAL_READ_BUFFER_CAPACITY || src.len() == src.capacity())
            {
                // A preceding frame may leave only the three length bytes.
                // Restore a normal window until at least half of one has
                // arrived. A released prefix can then be reused in place.
                let target = if src.len() < INITIAL_READ_BUFFER_CAPACITY / 2 {
                    INITIAL_READ_BUFFER_CAPACITY
                } else {
                    (total + SHORT_FRAME_ROOM).max(INITIAL_READ_BUFFER_CAPACITY)
                };
                let additional = target - src.len();
                if target > self.window || !src.try_reclaim(additional) {
                    // Growth may keep the consumed prefix, exposing only
                    // the tail of the new allocation through capacity().
                    // If the owner changed this overestimates retention
                    // until the next idle check or buffer rollover.
                    let prefix = self.window.saturating_sub(src.capacity());
                    src.reserve(additional);
                    self.window = prefix.saturating_add(src.capacity());
                }
            }
            self.state = ReadState::Data(total);
            return Ok(None);
        }
        self.state = ReadState::Head;
        Ok(Some(src.split_to(total)))
    }
}

fn read_total(src: &[u8], max_frame_len: usize) -> io::Result<Option<usize>> {
    let raw = match src.get(..HEAD_LEN) {
        Some([b0, b1, b2]) => ((*b0 as usize) << 16) | ((*b1 as usize) << 8) | (*b2 as usize),
        _ => return Ok(None),
    };
    if raw > max_frame_len {
        return Err(io::Error::new(io::ErrorKind::InvalidData, FrameTooBig));
    }
    let Some(total) = raw.checked_add(frame::HEADER_LEN) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "provided length would overflow after adjustment",
        ));
    };
    Ok(Some(total))
}

#[derive(Debug)]
struct FrameTooBig;

impl fmt::Display for FrameTooBig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("frame size too big")
    }
}

impl std::error::Error for FrameTooBig {}

// ===== impl Continuable =====

impl Continuable {
    fn stream_id(&self) -> frame::StreamId {
        match *self {
            Continuable::Headers(ref h) => h.stream_id(),
            Continuable::PushPromise(ref p) => p.stream_id(),
        }
    }

    fn is_over_size(&self) -> bool {
        match *self {
            Continuable::Headers(ref h) => h.is_over_size(),
            Continuable::PushPromise(ref p) => p.is_over_size(),
        }
    }

    fn load_hpack(
        &mut self,
        src: &mut BytesMut,
        max_header_list_size: usize,
        decoder: &mut hpack::Decoder,
    ) -> Result<(), frame::Error> {
        match *self {
            Continuable::Headers(ref mut h) => h.load_hpack(src, max_header_list_size, decoder),
            Continuable::PushPromise(ref mut p) => p.load_hpack(src, max_header_list_size, decoder),
        }
    }
}

impl<T> From<Continuable> for Frame<T> {
    fn from(cont: Continuable) -> Self {
        match cont {
            Continuable::Headers(mut headers) => {
                headers.set_end_headers();
                headers.into()
            }
            Continuable::PushPromise(mut push) => {
                push.set_end_headers();
                push.into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Frame, FramedRead, H2FrameDecoder, Reason, map_err};
    use bytes::BytesMut;
    use futures_core::Stream;
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};
    use tokio_util::codec::Decoder;

    fn data_frame(size: usize) -> Vec<u8> {
        let [_, a, b, c] = ((size - 9) as u32).to_be_bytes();
        let mut frame = vec![42; size];
        frame[..9].copy_from_slice(&[a, b, c, 0, 0, 0, 0, 0, 1]);
        frame
    }

    fn settings_ack() -> [u8; 9] {
        [0, 0, 0, 4, 1, 0, 0, 0, 0]
    }

    #[test]
    fn splits_two_buffered_frames() {
        let mut dec = H2FrameDecoder::new(16_384);
        let mut buf = BytesMut::new();
        buf.extend_from_slice(&settings_ack());
        buf.extend_from_slice(&settings_ack());
        let first = dec.decode(&mut buf).unwrap().unwrap();
        let second = dec.decode(&mut buf).unwrap().unwrap();
        assert!(dec.decode(&mut buf).unwrap().is_none());
        assert_eq!(&first[..], &settings_ack());
        assert_eq!(&second[..], &settings_ack());
    }

    #[test]
    fn partial_frames_reuse_available_space_with_live_payloads() {
        for payload_len in [58_usize, 59, 60, 16_384] {
            let mut wire = vec![0x9a; 9 + payload_len];
            wire[..9].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1]);
            wire[..3].copy_from_slice(&(payload_len as u32).to_be_bytes()[1..]);
            for split in [1, 2, 3, 8, 9, 17, wire.len() - 1] {
                let mut dec = H2FrameDecoder::new(16_384);
                let mut buf = BytesMut::with_capacity(super::INITIAL_READ_BUFFER_CAPACITY);
                buf.extend_from_slice(&settings_ack());
                let held = dec.decode(&mut buf).unwrap().unwrap().freeze();
                let start = buf.as_ptr();
                buf.extend_from_slice(&wire[..split]);
                assert!(dec.decode(&mut buf).unwrap().is_none());
                buf.extend_from_slice(&wire[split..]);
                let frame = dec.decode(&mut buf).unwrap().unwrap();
                assert_eq!(frame.as_ptr(), start);
                assert_eq!(frame.as_ref(), wire);
                assert_eq!(held.as_ref(), &settings_ack());
            }
        }
    }

    #[test]
    fn a_large_length_uses_available_space_before_reserving_the_body() {
        let payload_len = 1024 * 1024;
        let wire = data_frame(payload_len + 9);
        let mut dec = H2FrameDecoder::new(payload_len);
        let mut buf = BytesMut::with_capacity(super::INITIAL_READ_BUFFER_CAPACITY);
        buf.extend_from_slice(&settings_ack());
        let held = dec.decode(&mut buf).unwrap().unwrap();
        let (start, room) = (buf.as_ptr(), buf.capacity());
        for end in [3, 9, room - 1] {
            buf.extend_from_slice(&wire[buf.len()..end]);
            assert!(dec.decode(&mut buf).unwrap().is_none());
            assert_eq!((buf.as_ptr(), buf.capacity()), (start, room));
        }
        // A later SETTINGS change applies to subsequent length prefixes.
        dec.max_frame_len = 16 * 1024;
        buf.extend_from_slice(&wire[room - 1..room]);
        assert!(dec.decode(&mut buf).unwrap().is_none());
        assert!(buf.capacity() >= wire.len());
        buf.extend_from_slice(&wire[room..]);
        assert_eq!(dec.decode(&mut buf).unwrap().unwrap().as_ref(), wire);
        assert_eq!(held.as_ref(), &settings_ack());
    }

    #[test]
    fn an_exhausted_short_tail_cannot_force_a_large_body_reservation() {
        use tokio::io::{AsyncReadExt, AsyncWrite};

        let window = super::INITIAL_READ_BUFFER_CAPACITY;
        let payload_len = 1024 * 1024;
        let wire = data_frame(payload_len + 9);
        for tail in [super::HEAD_LEN, 9, 4096, window / 2 - 1] {
            for hold in [false, true] {
                let previous = data_frame(window - tail);
                let mut input = previous.clone();
                input.extend_from_slice(&wire[..tail]);
                let (mut tx, rx) = tokio::io::duplex(wire.len());
                let mut reader = FramedRead::new(std::io::Cursor::new(input).chain(rx));
                reader.set_max_frame_size(payload_len);
                let start = reader.buf.as_ptr();
                let mut cx = Context::from_waker(Waker::noop());
                let Poll::Ready(Ok(Some(first))) = reader.poll_frame(&mut cx) else {
                    panic!("expected a complete first frame");
                };
                let held = hold.then_some(first);
                assert_eq!(reader.buf.capacity(), tail);
                assert!(reader.poll_frame(&mut cx).is_pending());
                assert_eq!(&reader.buf[..], &wire[..tail]);
                assert_eq!(reader.buf.capacity(), window);
                if !hold {
                    assert_eq!(reader.buf.as_ptr(), start, "reuse the released window");
                }

                assert!(matches!(
                    Pin::new(&mut tx).poll_write(&mut cx, &wire[tail..]),
                    Poll::Ready(Ok(n)) if n == wire.len() - tail
                ));
                let Poll::Ready(Ok(Some(second))) = reader.poll_frame(&mut cx) else {
                    panic!("expected the complete large frame");
                };
                assert_eq!(second.as_ref(), wire);
                if let Some(held) = held {
                    assert_eq!(held.as_ref(), previous);
                }
            }
        }
    }

    #[test]
    fn waits_for_the_payload() {
        let mut dec = H2FrameDecoder::new(16_384);
        let mut buf = BytesMut::from(&b"\x00\x00\x01\x00\x00\x00\x00\x00\x01"[..]);
        assert!(dec.decode(&mut buf).unwrap().is_none());
        buf.extend_from_slice(&[0xAB]);
        let frame = dec.decode(&mut buf).unwrap().unwrap();
        assert_eq!(frame.len(), 10);
        assert_eq!(frame[9], 0xAB);
    }

    #[test]
    fn rejects_an_oversized_length() {
        let mut dec = H2FrameDecoder::new(16_384);
        let mut buf = BytesMut::from(&b"\x00\x40\x01"[..]);
        let err = dec.decode(&mut buf).unwrap_err();
        assert!(matches!(
            map_err(err),
            Error::GoAway(_, Reason::FRAME_SIZE_ERROR, _)
        ));
    }

    #[test]
    fn exhausted_read_waits_for_input_before_replacing_a_shared_buffer() {
        struct Peer {
            bytes: std::io::Cursor<Vec<u8>>,
            pause_at: Option<u64>,
            reads: usize,
        }
        impl tokio::io::AsyncRead for Peer {
            fn poll_read(
                mut self: Pin<&mut Self>,
                cx: &mut Context<'_>,
                dst: &mut tokio::io::ReadBuf<'_>,
            ) -> Poll<std::io::Result<()>> {
                if self.pause_at == Some(self.bytes.position()) {
                    self.pause_at = None;
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
                self.reads += 1;
                Pin::new(&mut self.bytes).poll_read(cx, dst)
            }
        }
        let mut input = Vec::new();
        for stream in [1, 3] {
            input.extend_from_slice(&[0, 0, 59, 0, 0, 0, 0, 0, stream]);
            input.extend_from_slice(&[stream; 59]);
        }
        // The first read fills all storage and leaves zero, one or two
        // bytes of the next length prefix. Retain the first payload.
        for capacity in 68..=70 {
            for pause in [true, false] {
                let mut framed = FramedRead::new(Peer {
                    bytes: std::io::Cursor::new(input.clone()),
                    pause_at: pause.then_some(capacity as u64),
                    reads: 0,
                });
                framed.buf = BytesMut::with_capacity(capacity);
                let mut cx = Context::from_waker(Waker::noop());
                let mut next = |reader: &mut FramedRead<Peer>| Pin::new(reader).poll_next(&mut cx);
                let mut first = match next(&mut framed) {
                    Poll::Ready(Some(Ok(Frame::Data(frame)))) => Some(frame.into_payload()),
                    other => panic!("expected DATA, got {other:?}"),
                };
                let original = first.as_ref().unwrap().as_ptr();
                if pause {
                    let tail = framed.buf.as_ptr();
                    assert!(next(&mut framed).is_pending());
                    assert_eq!(framed.buf.as_ptr(), tail);
                    assert_eq!(first.take().unwrap().as_ref(), &[1; 59]);
                }
                let second = match next(&mut framed) {
                    Poll::Ready(Some(Ok(Frame::Data(frame)))) => frame.into_payload(),
                    other => panic!("expected second DATA, got {other:?}"),
                };
                assert_eq!(second.as_ref(), &[3; 59]);
                if let Some(held) = first {
                    assert_eq!(held.as_ref(), &[1; 59]);
                } else {
                    assert_eq!(second.as_ptr(), original);
                }
                assert!(matches!(next(&mut framed), Poll::Ready(None)));
            }
        }

        // After a 64 KiB payload the window has less than 4 KiB left.
        // Reclaim it if the application releases the payload during Pending.
        let packet = data_frame(64 * 1024 + 9);
        let mut framed = FramedRead::new(Peer {
            bytes: std::io::Cursor::new(packet.clone()),
            pause_at: Some(packet.len() as u64),
            reads: 0,
        });
        let mut cx = Context::from_waker(Waker::noop());
        let Poll::Ready(Ok(Some(first))) = framed.poll_frame(&mut cx) else {
            panic!("expected the first frame");
        };
        assert!(framed.poll_frame(&mut cx).is_pending());
        assert_eq!(first.as_ref(), packet);
        drop(first);
        framed.inner.bytes.get_mut().extend_from_slice(&packet);
        let Poll::Ready(Ok(Some(second))) = framed.poll_frame(&mut cx) else {
            panic!("expected the next frame");
        };
        assert_eq!(framed.inner.reads, 2);
        assert_eq!(second.as_ref(), packet);
    }

    #[test]
    fn large_frames_reuse_released_buffers_and_keep_held_ones() {
        // A tiny frame between large ones, and reads that stop anywhere,
        // must not disturb the frame bytes.
        for size in [16 * 1024 + 9, 64 * 1024 + 9, 300 * 1024 + 9] {
            for chunk in [usize::MAX, 65_483, 1000] {
                let mut input = Vec::new();
                for i in 0..24_u8 {
                    let mut frame = data_frame(size);
                    frame[9..].fill(i);
                    input.extend(frame);
                    if i % 5 == 0 {
                        input.extend_from_slice(&settings_ack());
                    }
                }
                let io = tokio_util::io::StreamReader::new(futures_util::stream::iter(
                    input
                        .chunks(chunk.min(input.len()))
                        .map(|part| Ok::<_, std::io::Error>(bytes::Bytes::copy_from_slice(part)))
                        .collect::<Vec<_>>(),
                ));
                let mut reader = FramedRead::new(io);
                reader.set_max_frame_size(1024 * 1024);
                let mut cx = Context::from_waker(Waker::noop());
                let mut held = std::collections::VecDeque::new();
                let mut buffers = std::collections::HashSet::new();
                let mut seen = 0_u8;
                while let Poll::Ready(Ok(Some(frame))) = reader.poll_frame(&mut cx) {
                    if frame.len() == 9 {
                        continue;
                    }
                    assert_eq!(frame.len(), size);
                    assert!(frame[9..].iter().all(|&byte| byte == seen));
                    buffers.insert(frame.as_ptr() as usize);
                    held.push_back((seen, frame));
                    seen += 1;
                    if held.len() > 2 {
                        let (i, frame) = held.pop_front().unwrap();
                        assert!(frame[9..].iter().all(|&byte| byte == i));
                    }
                }
                assert_eq!(seen, 24);
                if size == 64 * 1024 + 9 && chunk == usize::MAX {
                    assert!(buffers.len() <= 8, "{} buffers", buffers.len());
                }
                let reuses = size <= super::MAX_REUSED_FRAME;
                assert_eq!(reader.has_spare_buffers(), reuses);
                reader.release_spare_buffers();
                assert!(!reader.has_spare_buffers());
            }
        }
    }

    #[test]
    fn a_large_frame_stays_beside_the_short_one_before_it() {
        const LARGE: usize = 1024 * 1024 + 9;
        let mut input = Vec::new();
        for _ in 0..12 {
            input.extend(data_frame(22));
            input.extend(data_frame(LARGE));
        }
        let mut reader = FramedRead::new(std::io::Cursor::new(input));
        reader.set_max_frame_size(1024 * 1024);
        let mut cx = Context::from_waker(Waker::noop());
        let mut next = || match reader.poll_frame(&mut cx) {
            Poll::Ready(Ok(Some(bytes))) => bytes,
            other => panic!("expected a frame, got {other:?}"),
        };
        for i in 0..12 {
            let (short, large) = (next(), next());
            assert_eq!((short.len(), large.len()), (22, LARGE));
            assert!(large[9..].iter().all(|&byte| byte == 42));
            // The first large frame teaches the reader its size. Until then
            // it reads ahead, so the start of the second one moves.
            let moved = large.as_ptr() != short.as_ptr().wrapping_add(22);
            assert!(i < 2 || !moved, "frame {i} was copied");
        }
    }

    #[test]
    fn idle_reader_reclaims_a_short_tail_and_releases_larger_allocations() {
        use tokio::io::{AsyncReadExt, AsyncWrite};

        let normal = super::IDLE_READ_BUFFER_LIMIT;
        for (size, tail, hold) in [
            (normal, 9, false),
            (normal * 2, 9, false),
            (normal * 2, normal, false),
            (normal, 512 * 1024, true),
            (normal + 1, 512 * 1024, true),
        ] {
            for split in 0..super::HEAD_LEN {
                let ack = settings_ack();
                let mut input = data_frame(size);
                input.extend(data_frame(tail));
                input.extend_from_slice(&ack[..split]);
                let (mut tx, rx) = tokio::io::duplex(9);
                let mut reader = FramedRead::new(std::io::Cursor::new(input).chain(rx));
                reader.buf = BytesMut::with_capacity(size);
                let start = reader.buf.as_ptr();
                let mut cx = Context::from_waker(Waker::noop());
                let next = |r: &mut FramedRead<_>, cx: &mut Context<'_>| match r.poll_frame(cx) {
                    Poll::Ready(Ok(Some(bytes))) => bytes,
                    other => panic!("expected a frame, got {other:?}"),
                };
                assert_eq!(next(&mut reader, &mut cx).len(), size);
                let later = next(&mut reader, &mut cx);
                assert_eq!(later.len(), tail);
                assert_eq!(later.as_ptr(), start);
                let held = hold.then_some(later);
                assert!(reader.poll_frame(&mut cx).is_pending());
                assert_eq!(reader.buf.as_ref(), &ack[..split]);
                if let Some(held) = held {
                    assert_eq!(held.as_ref(), data_frame(tail));
                    // Dropping a frame cannot wake the idle reader.
                    drop(held);
                    if size == normal {
                        assert!(reader.buf.try_reclaim(normal - split));
                    }
                }
                if size == normal {
                    assert_eq!(reader.buf.as_ptr(), start);
                    assert_eq!(reader.buf.capacity(), normal);
                } else {
                    assert!(!reader.buf.try_reclaim(normal + 1 - split));
                }
                assert!(matches!(
                    Pin::new(&mut tx).poll_write(&mut cx, &ack[split..]),
                    Poll::Ready(Ok(n)) if n == ack.len() - split
                ));
                assert_eq!(next(&mut reader, &mut cx).as_ref(), ack);
            }
        }
    }

    #[test]
    fn idle_reader_accounts_for_a_prefix_hidden_during_growth() {
        use tokio::io::AsyncReadExt;

        // The second frame leaves the start of the third in a used
        // window. Growing that tail can preserve the 200 KiB offset.
        for first in [512 * 1024, 600 * 1024] {
            let last = data_frame(700 * 1024);
            let mut input = data_frame(first);
            input.extend(data_frame(200 * 1024));
            input.extend_from_slice(&last);
            let (_tx, rx) = tokio::io::duplex(9);
            let mut reader = FramedRead::new(std::io::Cursor::new(input).chain(rx));
            let mut cx = Context::from_waker(Waker::noop());
            let mut next = || match reader.poll_frame(&mut cx) {
                Poll::Ready(Ok(Some(bytes))) => bytes,
                other => panic!("expected a frame, got {other:?}"),
            };
            assert_eq!(next().len(), first);
            assert_eq!(next().len(), 200 * 1024);
            let held = next();
            assert!(reader.poll_frame(&mut cx).is_pending());
            assert_eq!(held.as_ref(), last);
            drop(held);
            assert!(!reader.buf.try_reclaim(super::IDLE_READ_BUFFER_LIMIT + 1));
            if first == 512 * 1024 {
                assert!(
                    reader.buf.try_reclaim(last.len()),
                    "retain a bounded window"
                );
            }
        }
    }

    #[test]
    fn full_sized_held_frames_do_not_become_the_idle_read_buffer() {
        for capacity in [
            super::IDLE_READ_BUFFER_LIMIT + 1,
            4 * super::IDLE_READ_BUFFER_LIMIT,
        ] {
            let bytes = data_frame(capacity);
            let mut framed = FramedRead::new(std::io::Cursor::new(bytes));
            framed.buf = BytesMut::with_capacity(capacity);
            let payload_start = framed.buf.as_ptr().wrapping_add(super::frame::HEADER_LEN);
            let mut cx = Context::from_waker(Waker::noop());
            let first = match Pin::new(&mut framed).poll_next(&mut cx) {
                Poll::Ready(Some(Ok(Frame::Data(frame)))) => frame.into_payload(),
                other => panic!("expected DATA, got {other:?}"),
            };
            assert_eq!(first.as_ptr(), payload_start);
            assert!(matches!(
                Pin::new(&mut framed).poll_next(&mut cx),
                Poll::Ready(None)
            ));
            assert!(first.iter().all(|&byte| byte == 42));
            drop(first);
            assert!(!framed.buf.try_reclaim(capacity));
        }
    }

    #[test]
    fn smaller_frames_cannot_hide_an_oversized_receive_allocation() {
        const LARGE: usize = 2 * 1024 * 1024;
        const SMALL: usize = 16 * 1024;
        let mut input = data_frame(LARGE);
        input.extend(data_frame(SMALL).repeat(LARGE / SMALL));
        let mut reader = FramedRead::new(std::io::Cursor::new(input));
        reader.buf = BytesMut::with_capacity(LARGE);
        let mut cx = Context::from_waker(Waker::noop());
        let mut next = || match reader.poll_frame(&mut cx) {
            Poll::Ready(Ok(bytes)) => bytes,
            other => panic!("expected complete input, got {other:?}"),
        };
        assert_eq!(next().unwrap().len(), LARGE);
        for _ in 1..LARGE / SMALL {
            assert_eq!(next().unwrap().len(), SMALL);
        }
        let held = next().unwrap();
        assert!(next().is_none());
        assert_eq!(held.len(), SMALL);
        drop(held);
        assert!(!reader.buf.try_reclaim(LARGE));
    }

    #[test]
    fn reads_two_settings_acks_then_eof() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&settings_ack());
        bytes.extend_from_slice(&settings_ack());
        let mut framed = FramedRead::new(std::io::Cursor::new(bytes));
        framed.set_max_frame_size(16_384);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        for _ in 0..2 {
            match Pin::new(&mut framed).poll_next(&mut cx) {
                Poll::Ready(Some(Ok(Frame::Settings(_)))) => {}
                other => panic!("expected settings, got {other:?}"),
            }
        }
        assert!(matches!(
            Pin::new(&mut framed).poll_next(&mut cx),
            Poll::Ready(None)
        ));
    }

    #[test]
    fn partial_frame_at_eof_is_an_error() {
        let mut framed = FramedRead::new(std::io::Cursor::new(vec![0, 0, 1]));
        framed.set_max_frame_size(16_384);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        match Pin::new(&mut framed).poll_next(&mut cx) {
            Poll::Ready(Some(Err(Error::Io(_, Some(message))))) => {
                assert!(message.contains("bytes remaining"));
            }
            other => panic!("expected a truncated-frame error, got {other:?}"),
        }
        assert!(matches!(
            Pin::new(&mut framed).poll_next(&mut cx),
            Poll::Ready(None)
        ));
    }
}
