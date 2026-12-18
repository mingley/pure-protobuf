use crate::h2_backend::frame::{self, Frame, Kind, Reason};
use crate::h2_backend::frame::{
    DEFAULT_MAX_FRAME_SIZE, DEFAULT_SETTINGS_HEADER_TABLE_SIZE, MAX_MAX_FRAME_SIZE,
};
use crate::h2_backend::proto::Error;

use crate::h2_backend::hpack;
use crate::h2_backend::tracing;

use futures_core::Stream;

use bytes::{Buf, BytesMut};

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
            hpack: hpack::Decoder::new(DEFAULT_SETTINGS_HEADER_TABLE_SIZE),
            max_header_list_size,
            max_continuation_frames,
            partial: None,
        }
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
        Kind::Settings => {
            let res = frame::Settings::load(head, &bytes[frame::HEADER_LEN..]);
            res.map_err(|e| {
                proto_err!(conn: "failed to load SETTINGS frame; err={:?}", e);
                Error::library_go_away(Reason::PROTOCOL_ERROR)
            })?
            .into()
        }
        Kind::Ping => {
            let res = frame::Ping::load(head, &bytes[frame::HEADER_LEN..]);
            res.map_err(|e| {
                proto_err!(conn: "failed to load PING frame; err={:?}", e);
                Error::library_go_away(Reason::PROTOCOL_ERROR)
            })?
            .into()
        }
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
                return Poll::Ready(Ok(Some(bytes)));
            }
            let n = if self.buf.try_reclaim(1) {
                ready!(poll_read_buf(Pin::new(&mut self.inner), cx, &mut self.buf))?
            } else {
                ready!(self.poll_exhausted(cx))?
            };
            if n == 0 {
                return Poll::Ready(self.decoder.decode_eof(&mut self.buf));
            }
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
}

#[derive(Debug)]
enum ReadState {
    Head,
    Data(usize),
}

const HEAD_LEN: usize = 3;

impl H2FrameDecoder {
    fn new(max_frame_len: usize) -> Self {
        Self {
            max_frame_len,
            state: ReadState::Head,
        }
    }
}

impl Decoder for H2FrameDecoder {
    type Item = BytesMut;
    type Error = io::Error;

    fn decode(&mut self, src: &mut BytesMut) -> io::Result<Option<BytesMut>> {
        let total = match self.state {
            ReadState::Data(n) => {
                if src.len() < n {
                    return Ok(None);
                }
                n
            }
            ReadState::Head => match read_total(src, self.max_frame_len)? {
                Some((n, false)) => {
                    self.state = ReadState::Data(n);
                    return Ok(None);
                }
                Some((n, true)) => n,
                None => return Ok(None),
            },
        };
        self.state = ReadState::Head;
        Ok(Some(src.split_to(total)))
    }
}

fn read_total(src: &mut BytesMut, max_frame_len: usize) -> io::Result<Option<(usize, bool)>> {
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
    let ready = src.len() >= total;
    // A partial frame may already have room for its tail. Asking for a
    // fresh read buffer here would detach shared storage on every split.
    if !ready && src.capacity() < total {
        src.reserve(total.max(INITIAL_READ_BUFFER_CAPACITY) - src.len());
    }
    Ok(Some((total, ready)))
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
    }

    #[test]
    fn full_sized_held_frames_do_not_become_the_idle_read_buffer() {
        for capacity in [super::INITIAL_READ_BUFFER_CAPACITY, 256 * 1024 + 9] {
            let mut bytes = vec![42; capacity];
            let [_, a, b, c] = ((capacity - 9) as u32).to_be_bytes();
            bytes[..9].copy_from_slice(&[a, b, c, 0, 0, 0, 0, 0, 1]);
            let mut framed = FramedRead::new(std::io::Cursor::new(bytes));
            framed.buf = BytesMut::with_capacity(capacity);
            let mut cx = Context::from_waker(Waker::noop());
            let first = match Pin::new(&mut framed).poll_next(&mut cx) {
                Poll::Ready(Some(Ok(Frame::Data(frame)))) => frame.into_payload(),
                other => panic!("expected DATA, got {other:?}"),
            };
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
        fn data(len: usize) -> Vec<u8> {
            let [_, a, b, c] = ((len - 9) as u32).to_be_bytes();
            let mut bytes = vec![42; len];
            bytes[..9].copy_from_slice(&[a, b, c, 0, 0, 0, 0, 0, 1]);
            bytes
        }
        const LARGE: usize = 256 * 1024;
        const SMALL: usize = 16 * 1024;
        let mut input = data(LARGE);
        input.extend(data(SMALL).repeat(LARGE / SMALL));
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
