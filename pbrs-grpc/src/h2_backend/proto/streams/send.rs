use super::{
    Buffer, BufferStatus, Codec, Config, Counts, Frame, Prioritize, Prioritized, RetiredData,
    Store, Stream, StreamId, StreamIdOverflow, WindowSize, store,
};
use crate::h2_backend::codec::UserError;
use crate::h2_backend::frame::{self, Reason};
use crate::h2_backend::proto::{self, Error, Initiator};
use crate::h2_backend::tracing;

use bytes::Buf;
use tokio::io::AsyncWrite;

use std::cmp::Ordering;
use std::io;
use std::task::{Context, Poll, Waker};

/// Manages state transitions related to outbound frames.
#[derive(Debug)]
pub(super) struct Send {
    /// Stream identifier to use for next initialized stream.
    next_stream_id: Result<StreamId, StreamIdOverflow>,

    /// Any streams with a higher ID are ignored.
    ///
    /// This starts as MAX, but is lowered when a GOAWAY is received.
    ///
    /// > After sending a GOAWAY frame, the sender can discard frames for
    /// > streams initiated by the receiver with identifiers higher than
    /// > the identified last stream.
    max_stream_id: StreamId,

    /// Initial window size of locally initiated streams
    init_window_sz: WindowSize,

    /// Prioritization layer
    prioritize: Prioritize,

    /// Set once any stream has parked on `poll_send_drained` on this connection.
    may_have_drain_waiters: bool,

    is_push_enabled: bool,

    /// If extended connect protocol is enabled.
    is_extended_connect_protocol_enabled: bool,
}

/// A value to detect which public API has called `poll_reset`.
#[derive(Debug)]
pub(crate) enum PollReset {
    AwaitingHeaders,
    Streaming,
}

impl Send {
    /// Create a new `Send`
    pub fn new(
        config: &Config,
        buffer_idle: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Send {
            init_window_sz: config.remote_init_window_sz,
            max_stream_id: StreamId::MAX,
            next_stream_id: Ok(config.local_next_stream_id),
            prioritize: Prioritize::new(config, buffer_idle),
            may_have_drain_waiters: false,
            is_push_enabled: true,
            is_extended_connect_protocol_enabled: false,
        }
    }

    /// Returns the initial send window size
    pub fn init_window_sz(&self) -> WindowSize {
        self.init_window_sz
    }

    pub(crate) fn max_buffer_size(&self) -> usize {
        self.prioritize.max_buffer_size()
    }

    pub fn open(&mut self) -> Result<StreamId, UserError> {
        let stream_id = self.ensure_next_stream_id()?;
        self.commit_open_id(stream_id);
        Ok(stream_id)
    }

    /// `ensure_next_stream_id` already succeeded with `stream_id`.
    pub(super) fn commit_open_id(&mut self, stream_id: StreamId) {
        self.next_stream_id = stream_id.next_id();
    }

    pub fn reserve_local(&mut self) -> Result<StreamId, UserError> {
        let stream_id = self.ensure_next_stream_id()?;
        self.next_stream_id = stream_id.next_id();
        Ok(stream_id)
    }

    pub(super) fn check_headers(fields: &http::HeaderMap) -> Result<(), UserError> {
        // RFC 9113 §8.2.2. One pass: `contains_key("keep-alive")` parses a
        // header name on every block, and gRPC blocks do not carry these names.
        // `get` returns the first value, so a repeated `te` is judged by the first.
        let mut te = None;
        for (name, value) in fields.iter() {
            if name == http::header::CONNECTION
                || name == http::header::TRANSFER_ENCODING
                || name == http::header::UPGRADE
                || name.as_str() == "keep-alive"
                || name.as_str() == "proxy-connection"
            {
                tracing::debug!("illegal connection-specific headers found");
                return Err(UserError::MalformedHeaders);
            }
            if te.is_none() && name == http::header::TE {
                te = Some(value);
            }
        }
        if let Some(te) = te {
            if te != "trailers" {
                tracing::debug!("illegal connection-specific headers found");
                return Err(UserError::MalformedHeaders);
            }
        }
        Ok(())
    }

    pub fn send_push_promise<B>(
        &mut self,
        frame: frame::PushPromise,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        task: &mut Option<Waker>,
    ) -> Result<(), UserError> {
        if !self.is_push_enabled {
            return Err(UserError::PeerDisabledServerPush);
        }

        tracing::trace!(
            "send_push_promise; frame={:?}; init_window={:?}",
            frame,
            self.init_window_sz
        );

        Self::check_headers(frame.fields())?;

        // Queue the frame for sending
        let sp = stream.stream_ptr();
        self.prioritize
            .queue_frame(frame.into(), buffer, stream, sp, counts, task);

        Ok(())
    }

    pub fn send_headers<B>(
        &mut self,
        mut frame: frame::Headers,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        task: &mut Option<Waker>,
    ) -> Result<(), UserError> {
        if !frame.is_known_stock() && !frame.note_stock_fields() {
            Self::check_headers(frame.fields())?;
        }

        let end_stream = frame.is_end_stream();

        // Opening the send side and the push-promise flag share one slab
        // lookup. The queued frame uses that same slot.
        let sp = stream.stream_ptr();
        #[allow(
            unsafe_code,
            reason = "the send-open check and the queued frame share one slab slot"
        )]
        // SAFETY: sp is the live stream resolved by the caller under the stream
        // store lock; state/queue updates here neither insert nor remove slab slots.
        let pending_push = unsafe {
            (*sp).state.send_open(end_stream)?;
            (*sp).is_pending_push
        };

        let mut pending_open = false;
        if counts.peer().is_local_init(frame.stream_id()) && !pending_push {
            self.prioritize.queue_open(stream, sp, counts);
            pending_open = true;
        }

        // Queue the frame for sending
        //
        // This call expects that, since new streams are in the open queue, new
        // streams won't be pushed on pending_send.
        self.prioritize
            .queue_frame(frame.into(), buffer, stream, sp, counts, task);

        // Need to notify the connection when pushing onto pending_open since
        // queue_frame only notifies for pending_send.
        if pending_open {
            counts.wakes.push(task.take());
        }

        Ok(())
    }

    /// [`send_headers`](Self::send_headers) for a frame that is already boxed.
    ///
    /// The frame is already boxed, so this stays in the caller. Out of line,
    /// the call cost more than the copy it avoided on a unary RPC.
    #[inline(always)]
    pub fn send_headers_boxed<B>(
        &mut self,
        mut frame: Box<frame::Headers>,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        sp: *mut Stream,
        counts: &mut Counts,
        task: &mut Option<Waker>,
    ) -> Result<(), UserError> {
        if !frame.is_known_stock() && !frame.note_stock_fields() {
            Self::check_headers(frame.fields())?;
        }

        let end_stream = frame.is_end_stream();
        // Opening the send side and the push-promise flag share the slot the
        // caller already resolved. The queued frame uses that same slot.
        #[allow(
            unsafe_code,
            reason = "the send-open check and the queued frame share one slab slot"
        )]
        // SAFETY: sp is the live stream resolved by the caller under the stream
        // store lock; state/queue updates here neither insert nor remove slab slots.
        let pending_push = unsafe {
            (*sp).state.send_open(end_stream)?;
            (*sp).is_pending_push
        };

        let mut pending_open = false;
        if counts.peer().is_local_init(frame.stream_id()) && !pending_push {
            self.prioritize.queue_open(stream, sp, counts);
            pending_open = true;
        }

        self.prioritize
            .queue_frame(Frame::Headers(frame), buffer, stream, sp, counts, task);

        if pending_open {
            counts.wakes.push(task.take());
        }

        Ok(())
    }

    /// Send interim informational headers (1xx responses) without changing stream state.
    /// This allows multiple interim informational responses to be sent before the final response.
    pub fn send_interim_informational_headers<B>(
        &mut self,
        frame: frame::Headers,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        task: &mut Option<Waker>,
    ) -> Result<(), UserError> {
        tracing::trace!(
            "send_interim_informational_headers; frame={:?}; stream_id={:?}",
            frame,
            frame.stream_id()
        );

        // Validate headers
        Self::check_headers(frame.fields())?;

        debug_assert!(
            frame.is_informational(),
            "Frame must be informational (1xx status code) at this point. Validation should happen at the public API boundary."
        );
        debug_assert!(
            !frame.is_end_stream(),
            "Informational frames must not have end_stream flag set. Validation should happen at the internal send informational header streams."
        );

        // Queue the frame for sending WITHOUT changing stream state
        // This is the key difference from send_headers - we don't call stream.state.send_open()
        let sp = stream.stream_ptr();
        self.prioritize
            .queue_frame(frame.into(), buffer, stream, sp, counts, task);

        Ok(())
    }

    /// Send an explicit RST_STREAM frame
    #[allow(
        clippy::too_many_arguments,
        reason = "reset state and queue accounting stay under the engine locks; discarded owners belong to the outer caller"
    )]
    pub fn send_reset<B>(
        &mut self,
        reason: Reason,
        initiator: Initiator,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        task: &mut Option<Waker>,
        discarded: &mut Vec<Frame<B>>,
    ) {
        let is_reset = stream.state.is_reset();
        let is_closed = stream.state.is_closed();
        let is_empty = stream.pending_send.is_empty();
        let stream_id = stream.id;

        tracing::trace!(
            "send_reset(..., reason={:?}, initiator={:?}, stream={:?}, ..., \
             is_reset={:?}; is_closed={:?}; pending_send.is_empty={:?}; \
             state={:?} \
             ",
            reason,
            initiator,
            stream_id,
            is_reset,
            is_closed,
            is_empty,
            stream.state
        );

        if is_reset {
            // Don't double reset
            tracing::trace!(
                " -> not sending RST_STREAM ({:?} is already reset)",
                stream_id
            );
            return;
        }

        // Transition the state to reset no matter what.
        stream.set_reset(reason, initiator, counts);

        // If closed AND the send queue is flushed, then the stream cannot be
        // reset explicitly, either. Implicit resets can still be queued.
        if is_closed && is_empty {
            tracing::trace!(
                " -> not sending explicit RST_STREAM ({:?} was closed \
                 and send queue was flushed)",
                stream_id
            );
            return;
        }

        // HTTP/2 forbids resetting an idle stream (RFC 9113 ``5.1, 6.4).
        // Preserve only the opening HEADERS. Queued DATA must neither reach
        // the peer nor delay cancellation while waiting for flow credit.
        let opening = if stream.is_pending_open {
            stream.pending_send.pop_front(buffer)
        } else {
            None
        };
        self.prioritize.clear_queue(buffer, stream, discarded);
        if let Some(headers) = opening {
            debug_assert!(matches!(headers, Frame::Headers(_)));
            stream.pending_send.push_front(buffer, headers);
        }

        let frame = frame::Reset::new(stream.id, reason);

        tracing::trace!("send_reset -- queueing; frame={:?}", frame);
        let sp = stream.stream_ptr();
        self.prioritize
            .queue_frame(frame.into(), buffer, stream, sp, counts, task);
        self.prioritize.reclaim_all_capacity(stream, counts);
    }

    /// Return whether the connection can send this reset now.
    #[must_use]
    pub fn schedule_implicit_reset(
        &mut self,
        stream: &mut store::Ptr,
        reason: Reason,
        counts: &mut Counts,
    ) -> bool {
        if stream.state.is_closed() {
            return false;
        }
        stream.state.set_scheduled_reset(reason);
        self.prioritize.reclaim_reserved_capacity(stream, counts);
        self.prioritize.schedule_send(stream)
    }

    pub fn send_data<B>(
        &mut self,
        frame: &mut Option<frame::Data<B>>,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        sp: *mut Stream,
        counts: &mut Counts,
        task: &mut Option<Waker>,
    ) -> Result<(), UserError>
    where
        B: Buf,
    {
        self.prioritize
            .send_data(frame, buffer, stream, sp, counts, task)
    }

    pub fn send_trailers<B>(
        &mut self,
        mut frame: Box<frame::Headers>,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        sp: *mut Stream,
        counts: &mut Counts,
        task: &mut Option<Waker>,
    ) -> Result<(), UserError> {
        // Trailers are carried in a HEADERS frame and are therefore subject to the
        // same prohibition on connection-specific header fields (RFC 9113 §8.2.2)
        // as any other outbound HEADERS block. `send_headers`, `send_push_promise`
        // and `send_interim_informational_headers` all validate this, and the
        // receive path treats such a header as malformed. Validate here too so a
        // caller cannot make this crate *generate* a message §8.2.2 forbids.
        // Checked before the state transition so a rejected call leaves the stream
        // untouched and still able to send valid trailers.
        // A stock `grpc-status: 0` block is already known to be legal.
        if !frame.is_known_stock() && !frame.note_stock_fields() {
            Self::check_headers(frame.fields())?;
        }

        // TODO: Should this logic be moved into state.rs?
        // The streaming check, the close, and the queued trailer share the
        // slot the caller already resolved.
        #[allow(
            unsafe_code,
            reason = "the trailer close and the queued frame share one slab slot"
        )]
        // SAFETY: sp is the live stream resolved by the caller under the stream
        // store lock; state/queue updates here neither insert nor remove slab slots.
        unsafe {
            if !(*sp).state.is_send_streaming() {
                return Err(UserError::UnexpectedFrameType);
            }
            (*sp).state.send_close();
        }

        self.prioritize
            .queue_frame(Frame::Headers(frame), buffer, stream, sp, counts, task);

        // Release any excess capacity
        self.prioritize.reserve_capacity_at(0, stream, sp, counts);

        Ok(())
    }

    /// Discard body queues without destroying their owners under engine locks.
    pub fn discard_queued_for_terminal<B>(
        &mut self,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        preserve_headers: bool,
        discarded: &mut Vec<Frame<B>>,
    ) {
        self.prioritize
            .discard_queued(buffer, stream, preserve_headers, discarded);
        self.prioritize.reclaim_reserved_capacity(stream, counts);
    }

    pub fn take_discarded_frame<T, B>(
        &mut self,
        dst: &mut Codec<T, Prioritized<B>>,
    ) -> Option<frame::Data<Prioritized<B>>>
    where
        B: Buf,
    {
        self.prioritize.take_discarded_frame(dst)
    }

    pub(super) fn frames_queued(&self) -> u32 {
        self.prioritize.frames_queued()
    }

    pub(super) fn data_frames(&self) -> u32 {
        self.prioritize.data_frames()
    }

    pub(super) fn is_idle(&self) -> bool {
        self.prioritize.is_idle()
    }

    pub fn buffer_pending<T, B>(
        &mut self,
        buffer: &mut Buffer<Frame<B>>,
        store: &mut Store,
        counts: &mut Counts,
        dst: &mut Codec<T, Prioritized<B>>,
        retired: &mut RetiredData<B>,
        discarded: &mut Vec<Frame<B>>,
    ) -> io::Result<BufferStatus>
    where
        T: AsyncWrite + Unpin,
        B: Buf,
    {
        self.prioritize
            .buffer_pending(buffer, store, counts, dst, retired, discarded)
    }

    pub fn reclaim_written_frame<T, B>(
        &mut self,
        buffer: &mut Buffer<Frame<B>>,
        store: &mut Store,
        dst: &mut Codec<T, Prioritized<B>>,
        retired: &mut RetiredData<B>,
    ) -> bool
    where
        B: Buf,
    {
        self.prioritize
            .reclaim_written_frame(buffer, store, dst, retired)
    }

    pub(super) fn reclaim_consumed<B>(&mut self, retired: &RetiredData<B>)
    where
        B: Buf,
    {
        self.prioritize.reclaim_consumed(retired.last());
    }

    pub(super) fn reclaim_partial<B>(
        &mut self,
        buffer: &mut Buffer<Frame<B>>,
        store: &mut Store,
        retired: &mut RetiredData<B>,
    ) -> bool
    where
        B: Buf,
    {
        self.prioritize.reclaim_partial(buffer, store, retired)
    }

    /// Request capacity to send data. Returns whether the connection task
    /// needs a wake.
    #[must_use]
    pub fn reserve_capacity(
        &mut self,
        capacity: WindowSize,
        stream: &mut store::Ptr,
        counts: &mut Counts,
    ) -> bool {
        self.prioritize.reserve_capacity(capacity, stream, counts)
    }

    pub fn poll_capacity(
        &mut self,
        cx: &Context,
        stream: &mut store::Ptr,
        counts: &mut Counts,
    ) -> Poll<Option<Result<WindowSize, Error>>> {
        if !stream.state.is_send_streaming() {
            // Match synchronous sends. A clean local end has no more
            // capacity, but a blocked sender must see the peer's reset.
            return Poll::Ready(stream.state.send_error().map(Err));
        }

        if !stream.send_capacity_inc {
            stream.wait_send_capacity(cx, counts);
            return Poll::Pending;
        }

        stream.send_capacity_inc = false;

        let capacity = self.capacity(stream);

        // If capacity has been reduced to zero, for example due to a race
        // with a SETTINGS frame, return Pending instead of Ready(Ok(0)).
        if capacity == 0 {
            stream.wait_send_capacity(cx, counts);
            return Poll::Pending;
        }

        Poll::Ready(Some(Ok(capacity)))
    }

    /// Wait until the local queue can take `want` more bytes without passing
    /// `limit`, or is empty. A `want` of zero waits until no more than `limit`
    /// is left, also after the stream ended.
    pub fn poll_room(
        &mut self,
        cx: &Context,
        want: usize,
        limit: usize,
        stream: &mut store::Ptr,
        counts: &mut Counts,
    ) -> Poll<Option<Result<(), Error>>> {
        if !stream.state.is_send_streaming() {
            let error = stream.state.send_error();
            // A stream that ended cleanly can still drain its queue.
            if error.is_some() || want > 0 || stream.state.is_scheduled_reset() {
                return Poll::Ready(error.map(Err));
            }
        }
        let limit = limit.min(self.max_buffer_size());
        if stream.buffered_send_data == 0 || stream.buffered_send_data + want <= limit {
            return Poll::Ready(Some(Ok(())));
        }
        let mark = match want {
            0 => limit,
            // Refill in batches, so that a producer does not wake for each
            // frame.
            _ => (limit - want.min(limit)).min(limit / 2),
        };
        stream.wait_send_queue(mark, cx, counts);
        Poll::Pending
    }

    #[inline]
    pub(super) fn may_have_drain_waiters(&self) -> bool {
        self.may_have_drain_waiters
    }

    #[inline]
    pub(super) fn in_flight_stream(&self) -> Option<store::Key> {
        self.prioritize.in_flight_stream()
    }

    pub(super) fn poll_reset_cause(
        &self,
        cx: &Context,
        stream: &mut Stream,
        counts: &mut Counts,
    ) -> Poll<crate::h2_backend::Error> {
        match self.poll_reset(cx, stream, PollReset::Streaming, counts) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(error),
            Poll::Ready(Ok(reason)) => Poll::Ready(
                stream
                    .state
                    .send_error()
                    .unwrap_or_else(|| Error::library_reset(stream.id, reason))
                    .into(),
            ),
        }
    }

    pub(super) fn poll_send_drained(
        &mut self,
        cx: &Context,
        stream: &mut store::Ptr,
        counts: &mut Counts,
    ) -> Poll<Result<(), crate::h2_backend::Error>> {
        // Observe reset and queue state under the same connection lock.
        if let Poll::Ready(error) = self.poll_reset_cause(cx, stream, counts) {
            return Poll::Ready(Err(error));
        }
        if !stream.state.is_send_streaming()
            || (stream.buffered_send_data == 0
                && stream.pending_send.is_empty()
                && stream.retiring_data == 0
                && self.prioritize.in_flight_stream() != Some(stream.key()))
        {
            return Poll::Ready(Ok(()));
        }
        self.may_have_drain_waiters = true;
        stream.wait_drain(cx, counts);
        Poll::Pending
    }

    /// Current available stream send capacity
    pub fn capacity(&self, stream: &mut store::Ptr) -> WindowSize {
        stream.capacity(self.prioritize.max_buffer_size())
    }

    pub fn poll_reset(
        &self,
        cx: &Context,
        stream: &mut Stream,
        mode: PollReset,
        counts: &mut Counts,
    ) -> Poll<Result<Reason, crate::h2_backend::Error>> {
        match stream.state.ensure_reason(mode)? {
            Some(reason) => Poll::Ready(Ok(reason)),
            None => {
                stream.wait_send(cx, counts);
                Poll::Pending
            }
        }
    }

    pub fn recv_connection_window_update(
        &mut self,
        frame: frame::WindowUpdate,
        store: &mut Store,
        counts: &mut Counts,
    ) -> Result<(), Reason> {
        self.prioritize
            .recv_connection_window_update(frame.size_increment(), store, counts)
    }

    pub fn recv_stream_window_update<B>(
        &mut self,
        sz: WindowSize,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        task: &mut Option<Waker>,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Reason> {
        if let Err(e) = self
            .prioritize
            .recv_stream_window_update(sz, stream, counts)
        {
            tracing::debug!("recv_stream_window_update !!; err={:?}", e);

            self.send_reset(
                Reason::FLOW_CONTROL_ERROR,
                Initiator::Library,
                buffer,
                stream,
                counts,
                task,
                discarded,
            );

            return Err(e);
        }

        Ok(())
    }

    pub(super) fn recv_go_away(&mut self, last_stream_id: StreamId) -> Result<(), Error> {
        if last_stream_id > self.max_stream_id {
            // The remote endpoint sent a `GOAWAY` frame indicating a stream
            // that we never sent, or that we have already terminated on account
            // of previous `GOAWAY` frame. In either case, that is illegal.
            // (When sending multiple `GOAWAY`s, "Endpoints MUST NOT increase
            // the value they send in the last stream identifier, since the
            // peers might already have retried unprocessed requests on another
            // connection.")
            proto_err!(conn:
                "recv_go_away: last_stream_id ({:?}) > max_stream_id ({:?})",
                last_stream_id, self.max_stream_id,
            );
            return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
        }

        self.max_stream_id = last_stream_id;
        Ok(())
    }

    pub fn handle_error<B>(
        &mut self,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        discarded: &mut Vec<Frame<B>>,
    ) {
        // Clear all pending outbound frames
        self.prioritize.clear_queue(buffer, stream, discarded);
        self.prioritize.reclaim_all_capacity(stream, counts);
    }

    pub fn apply_remote_settings<B>(
        &mut self,
        settings: &frame::Settings,
        buffer: &mut Buffer<Frame<B>>,
        store: &mut Store,
        counts: &mut Counts,
        task: &mut Option<Waker>,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        if let Some(val) = settings.is_extended_connect_protocol_enabled() {
            self.is_extended_connect_protocol_enabled = val;
        }

        // Applies an update to the remote endpoint's initial window size.
        //
        // Per RFC 7540 §6.9.2:
        //
        // In addition to changing the flow-control window for streams that are
        // not yet active, a SETTINGS frame can alter the initial flow-control
        // window size for streams with active flow-control windows (that is,
        // streams in the "open" or "half-closed (remote)" state). When the
        // value of SETTINGS_INITIAL_WINDOW_SIZE changes, a receiver MUST adjust
        // the size of all stream flow-control windows that it maintains by the
        // difference between the new value and the old value.
        //
        // A change to `SETTINGS_INITIAL_WINDOW_SIZE` can cause the available
        // space in a flow-control window to become negative. A sender MUST
        // track the negative flow-control window and MUST NOT send new
        // flow-controlled frames until it receives WINDOW_UPDATE frames that
        // cause the flow-control window to become positive.
        if let Some(val) = settings.initial_window_size() {
            let old_val = self.init_window_sz;
            self.init_window_sz = val;

            match val.cmp(&old_val) {
                Ordering::Less => {
                    // We must decrease the (remote) window on every open stream.
                    let dec = old_val - val;
                    tracing::trace!("decrementing all windows; dec={}", dec);

                    let mut total_reclaimed = 0;
                    store.try_for_each(|mut stream| {
                        let stream = &mut *stream;

                        if stream.state.is_send_closed() && stream.buffered_send_data == 0 {
                            tracing::trace!(
                                "skipping send-closed stream; id={:?}; flow={:?}",
                                stream.id,
                                stream.send_flow
                            );

                            return Ok(());
                        }

                        tracing::trace!(
                            "decrementing stream window; id={:?}; decr={}; flow={:?}",
                            stream.id,
                            dec,
                            stream.send_flow
                        );

                        // TODO: this decrement can underflow based on received frames!
                        stream
                            .send_flow
                            .dec_send_window(dec)
                            .map_err(proto::Error::library_go_away)?;

                        // It's possible that decreasing the window causes
                        // `window_size` (the stream-specific window) to fall below
                        // `available` (the portion of the connection-level window
                        // that we have allocated to the stream).
                        // In this case, we should take that excess allocation away
                        // and reassign it to other streams.
                        let window_size = stream.send_flow.window_size();
                        let available = stream.send_flow.available().as_size();
                        let reclaimed = if available > window_size {
                            // Drop down to `window_size`.
                            let reclaim = available - window_size;
                            stream
                                .send_flow
                                .claim_capacity(reclaim)
                                .map_err(proto::Error::library_go_away)?;
                            total_reclaimed += reclaim;
                            reclaim
                        } else {
                            0
                        };

                        tracing::trace!(
                            "decremented stream window; id={:?}; decr={}; reclaimed={}; flow={:?}",
                            stream.id,
                            dec,
                            reclaimed,
                            stream.send_flow
                        );

                        // TODO: Should this notify the producer when the capacity
                        // of a stream is reduced? Maybe it should if the capacity
                        // is reduced to zero, allowing the producer to stop work.

                        Ok::<_, proto::Error>(())
                    })?;

                    self.prioritize
                        .assign_connection_capacity(total_reclaimed, store, counts);
                }
                Ordering::Greater => {
                    let inc = val - old_val;

                    store.try_for_each(|mut stream| {
                        self.recv_stream_window_update(
                            inc,
                            buffer,
                            &mut stream,
                            counts,
                            task,
                            discarded,
                        )
                        .map_err(Error::library_go_away)
                    })?;
                }
                Ordering::Equal => (),
            }
        }

        if let Some(val) = settings.is_push_enabled() {
            self.is_push_enabled = val
        }

        Ok(())
    }

    pub fn clear_queues(&mut self, store: &mut Store, counts: &mut Counts) {
        self.prioritize.clear_pending_capacity(store, counts);
        self.prioritize.clear_pending_send(store, counts);
        self.prioritize.clear_pending_open(store, counts);
    }

    pub fn ensure_not_idle(&self, id: StreamId) -> Result<(), Reason> {
        if let Ok(next) = self.next_stream_id {
            if id >= next {
                return Err(Reason::PROTOCOL_ERROR);
            }
        }
        // if next_stream_id is overflowed, that's ok.

        Ok(())
    }

    pub fn ensure_next_stream_id(&self) -> Result<StreamId, UserError> {
        self.next_stream_id
            .map_err(|_| UserError::OverflowedStreamId)
    }

    pub fn may_have_created_stream(&self, id: StreamId) -> bool {
        if let Ok(next_id) = self.next_stream_id {
            // Peer::is_local_init should have been called beforehand
            debug_assert_eq!(id.is_server_initiated(), next_id.is_server_initiated(),);
            id < next_id
        } else {
            true
        }
    }

    pub(super) fn maybe_reset_next_stream_id(&mut self, id: StreamId) {
        if let Ok(next_id) = self.next_stream_id {
            // Peer::is_local_init should have been called beforehand
            debug_assert_eq!(id.is_server_initiated(), next_id.is_server_initiated());
            if id >= next_id {
                self.next_stream_id = id.next_id();
            }
        }
    }

    pub(crate) fn is_extended_connect_protocol_enabled(&self) -> bool {
        self.is_extended_connect_protocol_enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&'static str, &'static str)]) -> http::HeaderMap {
        let mut fields = http::HeaderMap::new();
        for (name, value) in pairs {
            fields.append(*name, http::HeaderValue::from_static(value));
        }
        fields
    }

    #[test]
    fn outbound_header_accepts_te_trailers() {
        assert!(Send::check_headers(&map(&[("te", "trailers")])).is_ok());
        assert!(Send::check_headers(&http::HeaderMap::new()).is_ok());
    }

    #[test]
    fn outbound_header_rejects_other_te_and_judges_the_first_value() {
        assert!(matches!(
            Send::check_headers(&map(&[("te", "gzip")])),
            Err(UserError::MalformedHeaders)
        ));
        let mut fields = http::HeaderMap::new();
        fields.append("te", http::HeaderValue::from_static("trailers"));
        fields.append("te", http::HeaderValue::from_static("gzip"));
        assert!(Send::check_headers(&fields).is_ok());
    }

    #[test]
    fn outbound_header_rejects_connection_specific_names() {
        for name in [
            "connection",
            "transfer-encoding",
            "upgrade",
            "keep-alive",
            "proxy-connection",
        ] {
            assert!(
                matches!(
                    Send::check_headers(&map(&[(name, "x")])),
                    Err(UserError::MalformedHeaders)
                ),
                "{name}"
            );
        }
    }
}
