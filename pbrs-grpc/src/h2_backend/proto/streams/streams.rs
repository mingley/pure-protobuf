use super::recv::RecvHeaderBlockError;
use super::store::{self, Entry, Resolve, Store};
use super::{
    Buffer, BufferStatus, Config, Counts, Prioritized, Recv, RetiredData, Send, Stream, StreamId,
};
use crate::h2_backend::codec::{Codec, SendError, UserError};
use crate::h2_backend::ext::Protocol;
use crate::h2_backend::frame::{self, Frame, Reason};
use crate::h2_backend::proto::{Error, Initiator, Open, Peer, PingLoad, WindowSize, peer};
use crate::h2_backend::{client, proto, server, tracing};

use bytes::{Buf, Bytes};
use http::{HeaderMap, Request, Response};
use std::task::{Context, Poll, Waker};
use tokio::io::AsyncWrite;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::lock::{Mutex, MutexGuard};
use std::{fmt, io};

// Callbacks may synchronously poll this connection. Detach registrations
// during each transition and deliver them once both engine locks are free.
// The send-buffer guard is always acquired last and released first.
#[derive(Debug)]
struct Shared {
    uploads: crate::transport::hosted::UploadSlot,
    state: Mutex<Inner>,
}

impl Shared {
    #[inline]
    fn lock(&self) -> Result<Locked<'_>, ()> {
        self.state
            .lock()
            .map(|guard| Locked(Some(guard)))
            .map_err(|_| ())
    }
}

struct Locked<'a>(Option<MutexGuard<'a, Inner>>);

impl std::ops::Deref for Locked<'_> {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        self.0.as_deref().expect("held until drop")
    }
}

impl std::ops::DerefMut for Locked<'_> {
    fn deref_mut(&mut self) -> &mut Inner {
        self.0.as_deref_mut().expect("held until drop")
    }
}

impl Drop for Locked<'_> {
    #[inline]
    fn drop(&mut self) {
        if !self.counts.wakes.is_empty() {
            self.wake_waiters();
        }
    }
}

impl Locked<'_> {
    #[inline(never)]
    fn wake_waiters(&mut self) {
        // Take the current registrations before unlocking. A reentrant poll
        // can register another waker or even release and reuse a stream slot.
        if std::mem::take(&mut self.counts.arm_grace) {
            let driver = self.actions.task.take();
            self.counts.wakes.push(driver);
        }
        let wakes = std::mem::take(&mut self.counts.wakes);
        drop(self.0.take());
        wakes.run();
    }
}

#[derive(Debug)]
pub(crate) struct Streams<B, P>
where
    P: Peer,
{
    /// Holds most of the connection and stream related state for processing
    /// HTTP/2 frames associated with streams.
    inner: Arc<Shared>,

    /// This is the queue of frames to be written to the wire. This is split out
    /// to avoid requiring a `B` generic on all public API types even if `B` is
    /// not technically required.
    ///
    /// Currently, splitting this out requires a second `Arc` + `Mutex`.
    /// However, it should be possible to avoid this duplication with a little
    /// bit of unsafe code. This optimization has been postponed until it has
    /// been shown to be necessary.
    send_buffer: Arc<SendBuffer<B>>,

    /// Set when a remote stream was refused and the RST_STREAM is not yet
    /// buffered. `send_pending_refusal` skips the stream lock when this is clear.
    refusal_pending: Arc<AtomicBool>,

    /// Set when a locally reset stream is waiting to be reaped.
    /// `clear_expired_reset_streams` skips the stream lock when this is clear.
    reset_pending: Arc<AtomicBool>,

    /// Set while `Counts` has a send or receive stream. Lets
    /// `has_streams_or_other_references` return without the stream lock.
    streams_open: Arc<AtomicBool>,

    /// Set when `poll_complete` has observed an idle send side and stored
    /// the driver waker. Cleared before a frame or window update is queued.
    buffer_idle: Arc<AtomicBool>,

    _p: ::std::marker::PhantomData<P>,
}

// Like `Streams` but with a `peer::Dyn` field instead of a static `P: Peer` type parameter.
// Ensures that the methods only get one instantiation, instead of two (client and server)
#[derive(Debug)]
pub(crate) struct DynStreams<'a, B> {
    inner: &'a Shared,

    send_buffer: &'a SendBuffer<B>,

    peer: peer::Dyn,
}

/// Reference to the stream state
#[derive(Debug)]
pub(crate) struct StreamRef<B> {
    opaque: OpaqueStreamRef,
    send_buffer: Arc<SendBuffer<B>>,
}

/// Reference to the stream state that hides the send data chunk generic
pub(crate) struct OpaqueStreamRef {
    inner: Arc<Shared>,
    key: store::Key,
}

const MAX_PENDING_DRAIN_WAKES: usize = 17;

/// With this many open streams or fewer, write ready output at once.
///
/// A busy worker saves 1 to 3% by gathering up to eight replies. With spare
/// cores the wait costs ping-pongs as much, since it makes the streams take
/// turns in step while the client sits idle.
const GATHER_STREAMS: usize = 8;

/// Tracks retired outbound DATA frames while their backing buffers drop outside
/// engine locks, then wakes any parked `poll_send_drained` tasks once the last
/// in-flight/retiring frame for a stream has finished dropping.
struct PendingDrainWakes<'a, B> {
    inner: &'a Mutex<Inner>,
    keys: [Option<store::Key>; MAX_PENDING_DRAIN_WAKES],
    len: usize,
    _marker: ::std::marker::PhantomData<fn() -> B>,
}

impl<'a, B> PendingDrainWakes<'a, B> {
    #[inline]
    fn new(inner: &'a Mutex<Inner>) -> Self {
        Self {
            inner,
            keys: [None; MAX_PENDING_DRAIN_WAKES],
            len: 0,
            _marker: ::std::marker::PhantomData,
        }
    }

    #[inline]
    fn note_key(&mut self, store: &mut Store, key: store::Key) {
        if let Some(stream) = store.try_resolve_mut(key) {
            if stream.drain_task.is_some() {
                if let Some(slot) = self.keys.get_mut(self.len) {
                    stream.retiring_data = stream.retiring_data.saturating_add(1);
                    *slot = Some(key);
                    self.len += 1;
                }
            }
        }
    }
}

impl<B> Drop for PendingDrainWakes<'_, B> {
    fn drop(&mut self) {
        if self.len == 0 {
            return;
        }
        let mut wakers: [Option<Waker>; MAX_PENDING_DRAIN_WAKES] =
            [const { None }; MAX_PENDING_DRAIN_WAKES];
        let mut wake_len = 0usize;
        #[cfg(target_os = "linux")]
        let guard = self.inner.lock().ok();
        #[cfg(not(target_os = "linux"))]
        let guard = Some(
            self.inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if let Some(mut me) = guard {
            let me = &mut *me;
            for key in self.keys[..self.len].iter().flatten().copied() {
                if let Some(stream) = me.store.try_resolve_mut(key) {
                    stream.retiring_data = stream.retiring_data.saturating_sub(1);
                    let drained = !stream.state.is_send_streaming()
                        || (stream.buffered_send_data == 0
                            && stream.pending_send.is_empty()
                            && stream.retiring_data == 0
                            && !me.actions.send.is_in_flight(key));
                    if drained {
                        if let Some(waker) = stream.drain_task.take() {
                            if let Some(slot) = wakers.get_mut(wake_len) {
                                *slot = Some(waker);
                                wake_len += 1;
                            }
                        }
                    }
                }
            }
        }
        for waker in wakers[..wake_len].iter_mut().filter_map(Option::take) {
            waker.wake();
        }
    }
}

/// Fields needed to manage state related to managing the set of streams. This
/// is mostly split out to make ownership happy.
///
/// TODO: better name
#[derive(Debug)]
struct Inner {
    /// The TCP socket this connection owns, including the immediate peer of a tunnel.
    tcp_peer: Option<std::net::SocketAddr>,

    /// Tracks send & recv stream concurrency.
    counts: Counts,

    /// Connection level state and performs actions on streams
    actions: Actions,

    /// Stores stream state
    store: Store,

    /// The number of stream refs to this shared state.
    refs: usize,

    /// Shared with [`Streams::refusal_pending`].
    refusal_pending: Arc<AtomicBool>,

    /// Shared with [`Streams::reset_pending`].
    reset_pending: Arc<AtomicBool>,
}

#[derive(Debug)]
struct Actions {
    /// Manages state transitions initiated by receiving frames
    recv: Recv,

    /// Manages state transitions initiated by sending frames
    send: Send,

    /// Task that calls `poll_complete`.
    task: Option<Waker>,

    /// If the connection errors, a copy is kept for any StreamRefs.
    conn_error: Option<proto::Error>,
}

/// Contains the buffer of frames to be written to the wire.
#[derive(Debug)]
struct SendBuffer<B> {
    inner: Mutex<Buffer<Frame<B>>>,
    /// Large payload buffers that the connection has written.
    spares: Arc<crate::wire::spares::Spares>,
}

// ===== impl Streams =====

impl<B, P> Streams<B, P>
where
    B: Buf,
    P: Peer,
{
    pub fn new(config: Config) -> Self {
        let peer = P::r#dyn();

        let (inner, refusal_pending, reset_pending, streams_open, buffer_idle) =
            Inner::new(peer, config);
        Streams {
            inner: Arc::new(Shared {
                uploads: Default::default(),
                state: Mutex::new(inner),
            }),
            send_buffer: Arc::new(SendBuffer::new()),
            refusal_pending,
            reset_pending,
            streams_open,
            buffer_idle,
            _p: ::std::marker::PhantomData,
        }
    }

    pub fn set_target_connection_window_size(&mut self, size: WindowSize) -> Result<(), Reason> {
        let mut me = self.inner.lock().unwrap();
        if me.actions.recv.set_target_connection_window(size)? {
            wake_driver(me);
        }
        Ok(())
    }

    pub fn next_incoming(&mut self) -> Option<(StreamRef<B>, crate::h2_backend::server::Incoming)> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;
        let (key, remote_reset) = me.actions.recv.next_incoming(&mut me.store)?;
        // TODO: ideally, OpaqueStreamRefs::new would do this, but we're holding
        // the lock, so it can't.
        me.refs += 1;
        // The stream and the decoded request leave the queue atomically.
        let mut stream = me.store.resolve(key);
        let request = me.actions.recv.take_request(&mut stream);

        // Pending-accepted remotely-reset streams are counted.
        if remote_reset {
            me.counts.dec_num_remote_reset_streams();
        }

        // The refcount was incremented through the slot `next_incoming` popped.
        Some((
            StreamRef {
                opaque: OpaqueStreamRef {
                    inner: self.inner.clone(),
                    key,
                },
                send_buffer: self.send_buffer.clone(),
            },
            request,
        ))
    }

    #[inline]
    pub fn send_pending_refusal<T>(
        &mut self,
        cx: &mut Context,
        dst: &mut Codec<T, Prioritized<B>>,
    ) -> Poll<io::Result<()>>
    where
        T: AsyncWrite + Unpin,
    {
        if !self.refusal_pending.load(Ordering::Acquire) {
            return Poll::Ready(Ok(()));
        }
        self.send_pending_refusal_cold(cx, dst)
    }

    #[cold]
    #[inline(never)]
    fn send_pending_refusal_cold<T>(
        &mut self,
        cx: &mut Context,
        dst: &mut Codec<T, Prioritized<B>>,
    ) -> Poll<io::Result<()>>
    where
        T: AsyncWrite + Unpin,
    {
        loop {
            let status = {
                let mut me = self.inner.lock().unwrap();
                let me = &mut *me;
                let status = me.actions.recv.send_pending_refusal(dst)?;
                if !me.actions.recv.has_pending_refusal() {
                    me.refusal_pending.store(false, Ordering::Release);
                }
                status
            };

            match status {
                BufferStatus::Complete | BufferStatus::Idle => return Poll::Ready(Ok(())),
                BufferStatus::CodecFull => ready!(dst.poll_ready(cx))?,
                BufferStatus::RetiredFull => unreachable!("receive-only buffering retires no DATA"),
            }
        }
    }

    #[inline]
    pub fn clear_expired_reset_streams(&mut self) {
        if self.reset_pending.load(Ordering::Acquire) {
            self.clear_expired_reset_streams_cold();
        }
    }

    #[cold]
    #[inline(never)]
    fn clear_expired_reset_streams_cold(&mut self) {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;
        me.actions
            .recv
            .clear_expired_reset_streams(&mut me.store, &mut me.counts);
        if me.actions.recv.reset_queue_is_empty() {
            self.reset_pending.store(false, Ordering::Release);
        }
    }

    /// Output is waiting on a connection whose peer has many open streams.
    /// Returns a mark for [`Self::queued_since`].
    pub(crate) fn output_to_gather(&self) -> Option<u32> {
        // A producer clears this flag before it wakes the connection.
        if self.buffer_idle.load(Ordering::Acquire) {
            return None;
        }
        let me = self.inner.lock().unwrap();
        (me.counts.num_recv_streams() > GATHER_STREAMS && !me.actions.send.is_idle())
            .then(|| me.actions.send.frames_queued())
    }

    #[cfg(test)]
    pub(crate) fn frames_queued(&self) -> u32 {
        self.inner.lock().unwrap().actions.send.frames_queued()
    }

    /// Whether more output was queued after `mark`.
    pub(crate) fn queued_since(&self, mark: u32) -> bool {
        self.inner.lock().unwrap().actions.send.frames_queued() != mark
    }

    pub fn poll_complete<T>(
        &mut self,
        cx: &mut Context,
        dst: &mut Codec<T, Prioritized<B>>,
        same_task: bool,
    ) -> Poll<io::Result<()>>
    where
        T: AsyncWrite + Unpin,
    {
        // A new task may first encounter socket backpressure below. Invalidate
        // the old observation now so a later poll cannot skip registration.
        if !same_task {
            super::clear_buffer_idle(&self.buffer_idle);
        }
        // Nothing queued since the last idle observation, and the codec is
        // not holding a write. The driver waker was stored on that observation.
        if same_task && self.buffer_idle.load(Ordering::Acquire) && !dst.has_pending_flush() {
            return Poll::Ready(Ok(()));
        }
        loop {
            // Make any required socket progress before taking stream locks.
            ready!(dst.poll_ready(cx))?;

            // Declare the owner outside the lock scope so errors or unwinding
            // also release the lock before its payload destructor runs.
            let status = loop {
                let mut pending_wakes = PendingDrainWakes::<B>::new(&self.inner.state);
                let mut discarded_queued = Vec::new();
                let mut retired = RetiredData::new();
                let discarded;
                let status = {
                    let mut me = self.inner.lock().unwrap();
                    discarded = me.actions.send.take_discarded_frame(dst);
                    let status = me.buffer_pending(
                        &self.send_buffer,
                        dst,
                        &mut retired,
                        &mut discarded_queued,
                    )?;
                    if me.actions.send.may_have_drain_waiters() {
                        if let Some(ref frame) = discarded {
                            pending_wakes.note_key(&mut me.store, frame.payload().stream);
                        }
                        for key in retired.stream_keys() {
                            pending_wakes.note_key(&mut me.store, key);
                        }
                    }

                    // Register the task while holding the same lock used to
                    // observe that all pending frames have been buffered. A
                    // producer that queues another frame while the codec is being
                    // flushed will then take and wake this task. Replace a
                    // handshake task's waker when the driver takes over, even
                    // before the peer's initial SETTINGS have arrived.
                    if matches!(status, BufferStatus::Complete | BufferStatus::Idle) {
                        let me = &mut *me;
                        me.counts.wakes.register(&mut me.actions.task, cx);
                    }
                    // Set while the lock is still held. A producer clears the
                    // flag before it wakes, so it cannot sneak in between the
                    // idle observation and this store. `has_pending_flush` keeps
                    // the next poll from skipping a write that is still buffered.
                    if matches!(status, BufferStatus::Idle) {
                        self.buffer_idle.store(true, Ordering::Release);
                    }

                    status
                };
                if let Some(sender) = retired.sender.take() {
                    sender.wake();
                }
                drop(discarded_queued);
                drop(discarded);
                drop(retired);
                drop(pending_wakes);
                if status == BufferStatus::RetiredFull {
                    // Preserve the existing codec batch: owners need an unlock,
                    // not a socket flush or another poll_ready call.
                    continue;
                }
                break status;
            };

            match status {
                // Nothing was staged and no data frame is in flight, so the
                // reclaim lock cannot observe one. Flush still runs: a previous
                // write may be waiting on the socket.
                BufferStatus::Idle => {
                    ready!(dst.flush(cx))?;
                    return Poll::Ready(Ok(()));
                }
                BufferStatus::Complete => {}
                BufferStatus::CodecFull => continue,
                BufferStatus::RetiredFull => unreachable!("retirement batches drained before IO"),
            }

            // Flush any frames staged by `buffer_pending` without holding the
            // stream-state or send-buffer mutexes.
            ready!(dst.flush(cx))?;

            // Header and trailer flushes leave no data frame. Reclaim would
            // only take the stream lock to observe that.
            if !dst.has_last_data_frame() {
                return Poll::Ready(Ok(()));
            }

            let mut pending_wakes = PendingDrainWakes::<B>::new(&self.inner.state);
            let mut retired = RetiredData::new();
            let discarded;
            let reclaimed = {
                let mut me = self.inner.lock().unwrap();
                discarded = me.actions.send.take_discarded_frame(dst);
                let res = me.reclaim_written_frames(&self.send_buffer, dst, &mut retired);
                if me.actions.send.may_have_drain_waiters() {
                    if let Some(ref frame) = discarded {
                        pending_wakes.note_key(&mut me.store, frame.payload().stream);
                    }
                    for key in retired.stream_keys() {
                        pending_wakes.note_key(&mut me.store, key);
                    }
                }
                res
            };
            drop(discarded);
            drop(retired);
            drop(pending_wakes);

            if !reclaimed {
                return Poll::Ready(Ok(()));
            }
        }
    }

    pub fn apply_remote_settings(
        &mut self,
        frame: &frame::Settings,
        is_initial: bool,
    ) -> Result<(), Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        me.counts.apply_remote_settings(frame, is_initial);

        me.actions.send.apply_remote_settings(
            frame,
            send_buffer,
            &mut me.store,
            &mut me.counts,
            &mut me.actions.task,
            &mut discarded,
        )
    }

    pub fn apply_local_settings(&mut self, frame: &frame::Settings) -> Result<(), Error> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        me.actions.recv.apply_local_settings(frame, &mut me.store)
    }

    pub fn send_request(
        &mut self,
        mut request: Request<()>,
        end_of_stream: bool,
        pending: Option<&OpaqueStreamRef>,
    ) -> Result<(StreamRef<B>, bool), SendError> {
        use super::stream::ContentLength;
        use http::Method;

        let protocol = request.extensions_mut().remove::<Protocol>();

        // Clear before taking lock, incase extensions contain a StreamRef.
        request.extensions_mut().clear();

        // TODO: There is a hazard with assigning a stream ID before the
        // prioritize layer. If prioritization reorders new streams, this
        // implicitly closes the earlier stream IDs.
        //
        // See: hyperium/h2#11
        let mut inner = self.inner.lock().unwrap();
        let me = &mut *inner;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();

        me.actions.ensure_no_conn_error()?;
        me.actions.send.ensure_next_stream_id()?;

        // The `pending` argument is provided by the `Client`, and holds
        // a store `Key` of a `Stream` that may have been not been opened
        // yet.
        //
        // If that stream is still pending, the Client isn't allowed to
        // queue up another pending stream. They should use `poll_ready`.
        if let Some(stream) = pending {
            if me.store.resolve(stream.key).is_pending_open {
                return Err(UserError::Rejected.into());
            }
        }

        if me.counts.peer().is_server() {
            // Servers cannot open streams. PushPromise must first be reserved.
            return Err(UserError::UnexpectedFrameType.into());
        }

        let stream_id = me.actions.send.open()?;
        if stream_id == StreamId::MAX {
            // This API consumes the ID even if header conversion fails.
            // Blocked requests can now report overflow without waiting for capacity.
            me.counts.mark_send_capacity_change();
        }
        let head = *request.method() == Method::HEAD;
        let send_window = me.actions.send.init_window_sz();
        let recv_window = me.actions.recv.init_window_sz();

        // Convert the message
        let headers =
            client::Peer::convert_send_message(stream_id, request, protocol, end_of_stream)?;

        let mut stream = me.store.insert_new(stream_id, send_window, recv_window);
        if head {
            stream.content_length = ContentLength::Head;
        }
        // Headers and the single handle share the slot the insert just wrote.
        let slot = stream.stream_ptr();

        // A local request always enters pending_open on success. Keep the
        // driver's waker registered until admission has committed.
        let sent = me.actions.send.send_headers_boxed(
            headers,
            &mut send_buffer,
            &mut stream,
            slot,
            &mut me.counts,
            &mut None,
        );

        // send_headers can return a UserError, if it does,
        // we should forget about this stream.
        if let Err(err) = sent {
            stream.unlink();
            stream.remove();
            return Err(err.into());
        }

        // Given that the stream has been initialized, it should not be in the
        // closed state.
        debug_assert!(!stream.state.is_closed());

        // TODO: ideally, OpaqueStreamRefs::new would do this, but we're holding
        // the lock, so it can't.
        me.refs += 1;
        #[allow(
            unsafe_code,
            reason = "the new handle's refcount uses the slot the insert just wrote"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        unsafe {
            (*slot).ref_inc();
        }

        let is_full = me.counts.next_send_stream_will_reach_capacity();
        let send = StreamRef {
            opaque: OpaqueStreamRef {
                inner: self.inner.clone(),
                key: stream.key(),
            },
            send_buffer: self.send_buffer.clone(),
        };
        let driver = me.actions.task.take();
        drop(send_buffer);
        drop(inner);
        if let Some(task) = driver {
            task.wake();
        }
        Ok((send, is_full))
    }

    #[cfg(test)]
    pub fn poll_send_request(
        &mut self,
        request: &mut client::PendingRequest<'_>,
        end_of_stream: bool,
        cx: &Context<'_>,
        waiter: &mut Option<proto::Admission>,
    ) -> Poll<Result<(StreamRef<B>, OpaqueStreamRef, bool), crate::h2_backend::Error>> {
        self.poll_open_request(request, end_of_stream, cx, waiter, false)
    }

    /// Check peer capacity and enqueue the original request under one lock.
    /// With `ahead`, it may also queue shortly before a slot frees.
    #[inline(always)]
    pub fn poll_open_request(
        &mut self,
        request: &mut client::PendingRequest<'_>,
        end_of_stream: bool,
        cx: &Context<'_>,
        waiter: &mut Option<proto::Admission>,
        ahead: bool,
    ) -> Poll<Result<(StreamRef<B>, OpaqueStreamRef, bool), crate::h2_backend::Error>> {
        use super::stream::ContentLength;
        use http::Method;

        // Declare before the lock so any extension-owned StreamRef is dropped
        // after the lock, including on early error returns.
        let mut deferred_extensions = http::Extensions::new();

        // TODO: There is a hazard with assigning a stream ID before the
        // prioritize layer. If prioritization reorders new streams, this
        // implicitly closes the earlier stream IDs.
        //
        // See: hyperium/h2#11
        // Cloning a waker can synchronously cancel another request or
        // change capacity. Clone outside both locks, then check again.
        let mut replacement = None;
        let (mut inner, stream_id) = loop {
            let mut inner = self.inner.lock().unwrap();
            inner.actions.ensure_no_conn_error()?;
            let id = inner.actions.send.ensure_next_stream_id()?;
            if inner.counts.try_admit(waiter, ahead) {
                break (inner, id);
            }
            if let Some(task) = replacement.take() {
                let old = inner.counts.wait_send_capacity(task, waiter, ahead);
                drop(inner);
                drop(old);
                return Poll::Pending;
            }
            if waiter
                .as_ref()
                .is_some_and(|slot| slot.will_wake(cx.waker()))
            {
                return Poll::Pending;
            }
            drop(inner);
            replacement = Some(cx.waker().clone());
        };
        let me = &mut *inner;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        if P::r#dyn().is_server() {
            return Poll::Ready(Err(UserError::UnexpectedFrameType.into()));
        }
        let (headers, head) = match request {
            client::PendingRequest::Standard(post) => {
                debug_assert!(!end_of_stream);
                (frame::Headers::standard_post(stream_id, *post), false)
            }
            client::PendingRequest::Explicit(request) => {
                let mut request = request
                    .take()
                    .expect("request future polled after completion");
                std::mem::swap(request.extensions_mut(), &mut deferred_extensions);
                let protocol = deferred_extensions.remove::<Protocol>();
                let head = *request.method() == Method::HEAD;
                let headers = match client::Peer::convert_send_message(
                    stream_id,
                    request,
                    protocol,
                    end_of_stream,
                ) {
                    Ok(headers) => headers,
                    Err(err) => {
                        // This request leaves its slot to the next waiter.
                        me.counts.offer_send_capacity();
                        return Poll::Ready(Err(err.into()));
                    }
                };
                (headers, head)
            }
        };
        me.actions.send.commit_open_id(stream_id);
        if stream_id == StreamId::MAX {
            // Later requests can only fail. Do not hold them for a slot.
            me.counts.mark_send_capacity_change();
        }
        let send_window = me.actions.send.init_window_sz();
        let recv_window = me.actions.recv.init_window_sz();

        let mut stream = me.store.insert_new(stream_id, send_window, recv_window);
        if head {
            stream.content_length = ContentLength::Head;
        }
        // Headers and both handles share the slot the insert just wrote.
        let slot = stream.stream_ptr();

        // A local request always enters pending_open on success. Keep the
        // driver's waker registered until admission has committed.
        let sent = me.actions.send.send_headers_boxed(
            headers,
            &mut send_buffer,
            &mut stream,
            slot,
            &mut me.counts,
            &mut None,
        );

        // send_headers can return a UserError, if it does,
        // we should forget about this stream.
        if let Err(err) = sent {
            stream.unlink();
            stream.remove();
            me.counts.offer_send_capacity();
            return Poll::Ready(Err(err.into()));
        }

        // The reservation remains authoritative while this mutex is held.
        // The driver may transfer it to the active count immediately after
        // unlocking, so callers must not assert this transient state later.
        debug_assert!(stream.is_pending_open);

        // Given that the stream has been initialized, it should not be in the
        // closed state.
        debug_assert!(!stream.state.is_closed());

        // The response future and the send stream each own a handle. Building
        // both here avoids a second lock and slab lookup in `clone_to_opaque`.
        me.refs += 2;
        #[allow(
            unsafe_code,
            reason = "both new handles share the slot the insert just wrote"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        unsafe {
            (*slot).ref_inc();
            (*slot).ref_inc();
        }
        let key = stream.key();

        let is_full = me.counts.next_send_stream_will_reach_capacity();
        let response = OpaqueStreamRef {
            inner: self.inner.clone(),
            key,
        };
        let send = StreamRef {
            opaque: OpaqueStreamRef {
                inner: self.inner.clone(),
                key,
            },
            send_buffer: self.send_buffer.clone(),
        };
        let driver = me.actions.task.take();
        drop(send_buffer);
        drop(inner);
        if let Some(task) = driver {
            task.wake();
        }
        Poll::Ready(Ok((send, response, is_full)))
    }

    pub(crate) fn is_extended_connect_protocol_enabled(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .actions
            .send
            .is_extended_connect_protocol_enabled()
    }

    /// Set while a freed stream slot is held for a woken request.
    pub(crate) fn send_grants_live(&self) -> Arc<AtomicBool> {
        self.inner.lock().unwrap().counts.grants_live_flag()
    }

    /// End one grace period. Returns true while any slot is still held.
    pub(crate) fn expire_send_grants(&self) -> bool {
        self.inner.lock().unwrap().counts.expire_grants()
    }

    pub(crate) fn upload_slot(&self) -> &crate::transport::hosted::UploadSlot {
        &self.inner.uploads
    }

    pub(crate) fn num_send_streams(&self) -> usize {
        self.inner.lock().unwrap().counts.num_send_streams()
    }

    pub(crate) fn set_tcp_peer(&self, peer: std::net::SocketAddr) {
        self.inner.lock().unwrap().tcp_peer = Some(peer);
    }

    pub fn current_max_send_streams(&self) -> usize {
        let me = self.inner.lock().unwrap();
        me.counts.max_send_streams()
    }

    pub fn current_max_recv_streams(&self) -> usize {
        let me = self.inner.lock().unwrap();
        me.counts.max_recv_streams()
    }
}

#[cold]
fn too_many_data_frames() -> Error {
    tracing::debug!("too many small DATA frames");
    Error::library_go_away_data(Reason::ENHANCE_YOUR_CALM, "too_many_data_frames")
}

fn receive_headers<B>(
    inner: &Shared,
    peer: peer::Dyn,
    buffer: &SendBuffer<B>,
    frame: Box<frame::Headers>,
) -> Result<(), Error> {
    let mut discarded = Vec::new();
    let mut guard = inner.lock().unwrap();
    guard.recv_headers(peer, buffer, frame, &mut discarded)
}

impl<B> DynStreams<'_, B> {
    pub fn ping_load(&self) -> PingLoad {
        let me = self.inner.lock().unwrap();
        PingLoad {
            streams: me.counts.num_recv_streams(),
            output: me.actions.send.frames_queued(),
            data_frames: me.actions.send.data_frames(),
        }
    }

    // Keep detached-frame owners before the mutex guard in every resetting
    // entry point. A peer error may clear another stream's outbound queue;
    // those buffers must also be destroyed after the callee's send guard.
    pub fn is_buffer_empty(&self) -> bool {
        self.send_buffer.is_empty()
    }

    pub fn is_server(&self) -> bool {
        self.peer.is_server()
    }

    pub fn recv_headers(&mut self, frame: Box<frame::Headers>) -> Result<(), Error> {
        receive_headers(self.inner, self.peer, self.send_buffer, frame)
    }

    pub fn recv_data(&mut self, frame: frame::Data) -> Result<(), Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        me.recv_data(self.peer, self.send_buffer, frame, &mut discarded)
            .map(|_| ())
    }

    pub fn recv_reset(&mut self, frame: frame::Reset) -> Result<(), Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();

        me.recv_reset(self.send_buffer, frame, &mut discarded)
    }

    /// Notify all streams that a connection-level error happened.
    pub fn handle_error(&mut self, err: proto::Error) -> StreamId {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        let result = me.handle_error(self.send_buffer, err, &mut discarded);
        me.counts.mark_send_capacity_change();
        result
    }

    pub fn recv_go_away(&mut self, frame: &frame::GoAway) -> Result<(), Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        let result = me.recv_go_away(self.send_buffer, frame, &mut discarded);
        me.counts.mark_send_capacity_change();
        result
    }

    pub fn last_processed_id(&self) -> StreamId {
        self.inner.lock().unwrap().actions.recv.last_processed_id()
    }

    pub fn recv_window_update(&mut self, frame: frame::WindowUpdate) -> Result<(), Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        me.recv_window_update(self.send_buffer, frame, &mut discarded)
    }

    pub fn recv_push_promise(&mut self, frame: frame::PushPromise) -> Result<(), Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        me.recv_push_promise(self.send_buffer, frame, &mut discarded)
    }

    pub fn recv_eof(&mut self, clear_pending_accept: bool) -> Result<(), ()> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock()?;
        let result = me.recv_eof(self.send_buffer, clear_pending_accept, &mut discarded);
        me.counts.mark_send_capacity_change();
        result
    }

    pub fn send_reset(
        &mut self,
        id: StreamId,
        reason: Reason,
    ) -> Result<(), crate::h2_backend::proto::error::GoAway> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        me.send_reset(self.send_buffer, id, reason, &mut discarded)
    }

    pub fn send_go_away(&mut self, last_processed_id: StreamId) {
        let mut me = self.inner.lock().unwrap();
        me.actions.recv.go_away(last_processed_id);
        me.counts.mark_send_capacity_change();
    }
}

impl Inner {
    fn new(
        peer: peer::Dyn,
        config: Config,
    ) -> (
        Self,
        Arc<AtomicBool>,
        Arc<AtomicBool>,
        Arc<AtomicBool>,
        Arc<AtomicBool>,
    ) {
        let refusal_pending = Arc::new(AtomicBool::new(false));
        let reset_pending = Arc::new(AtomicBool::new(false));
        // False until a poll has stored the current driver's waker.
        let buffer_idle = Arc::new(AtomicBool::new(false));
        let counts = Counts::new(peer, &config, buffer_idle.clone());
        let streams_open = counts.streams_open_flag();
        let inner = Inner {
            tcp_peer: None,
            counts,
            actions: Actions {
                recv: Recv::new(peer, &config, buffer_idle.clone()),
                send: Send::new(&config, buffer_idle.clone()),
                task: None,
                conn_error: None,
            },
            store: Store::new(),
            refs: 1,
            refusal_pending: refusal_pending.clone(),
            reset_pending: reset_pending.clone(),
        };
        (
            inner,
            refusal_pending,
            reset_pending,
            streams_open,
            buffer_idle,
        )
    }

    fn recv_headers<B>(
        &mut self,
        peer: peer::Dyn,
        send_buffer: &SendBuffer<B>,
        frame: Box<frame::Headers>,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        let id = frame.stream_id();

        // The GOAWAY process has begun. All streams with a greater ID than
        // specified as part of GOAWAY should be ignored.
        if id > self.actions.recv.max_stream_id() {
            tracing::trace!(
                "id ({:?}) > max_stream_id ({:?}), ignoring HEADERS",
                id,
                self.actions.recv.max_stream_id()
            );
            return Ok(());
        }

        // A response or trailer on the only stream is already in `sole`.
        // The first header on an empty connection opens a stream without
        // building the id-map entry. `find_entry` stays for every other miss.
        let key = if let Some(stream) = self.store.sole_hit(id) {
            stream.key()
        } else if peer.is_server() && self.store.has_no_ids() {
            match self
                .actions
                .recv
                .open(id, Open::Headers, &mut self.counts)?
            {
                Some(stream_id) => {
                    let send_window = self.actions.send.init_window_sz();
                    let recv_window = self.actions.recv.init_window_sz();
                    self.store
                        .insert_new(stream_id, send_window, recv_window)
                        .key()
                }
                None => {
                    self.refusal_pending.store(true, Ordering::Release);
                    return Ok(());
                }
            }
        } else {
            match self.store.find_entry(id) {
                Entry::Occupied(e) => e.key(),
                Entry::Vacant(e) => {
                    // Client: it's possible to send a request, and then send
                    // a RST_STREAM while the response HEADERS were in transit.
                    //
                    // Server: we can't reset a stream before having received
                    // the request headers, so don't allow.
                    if !peer.is_server() {
                        // This may be response headers for a stream we've already
                        // forgotten about...
                        if self.actions.may_have_forgotten_stream(peer, id) {
                            if self.actions.recv.may_have_forgotten_reset(id) {
                                return Ok(());
                            }
                            tracing::debug!(
                                "recv_headers for old stream={:?}, sending STREAM_CLOSED",
                                id,
                            );
                            return Err(Error::library_reset(id, Reason::STREAM_CLOSED));
                        }
                    }

                    match self
                        .actions
                        .recv
                        .open(id, Open::Headers, &mut self.counts)?
                    {
                        Some(stream_id) => {
                            let send_window = self.actions.send.init_window_sz();
                            let recv_window = self.actions.recv.init_window_sz();
                            e.insert_new(stream_id, send_window, recv_window)
                        }
                        None => {
                            self.refusal_pending.store(true, Ordering::Release);
                            return Ok(());
                        }
                    }
                }
            }
        };

        let mut stream = self.store.resolve(key);

        if stream.is_pending_open {
            proto_err!(conn: "recv_headers: received frame on idle stream {:?}", id);
            return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
        }

        if stream.state.is_local_error() {
            // Locally reset streams must ignore frames "for some time".
            // This is because the remote may have sent trailers before
            // receiving the RST_STREAM frame.
            tracing::trace!("recv_headers; ignoring trailers on {:?}", stream.id);
            return Ok(());
        }

        // Inlined `Counts::transition`. A closure would store the header
        // block by value and copy it again on the way into `recv_headers`.
        // Applying the header can reborrow this slot. Snapshot the flag now;
        // the close transition resolves its own later borrow.
        let is_pending_reset = stream.is_pending_reset_expiration();
        let reset_pending = &self.reset_pending;
        let actions = &mut self.actions;
        let counts = &mut self.counts;
        tracing::trace!(
            "recv_headers; stream={:?}; state={:?}",
            stream.id,
            stream.state
        );

        let res = if stream.state.is_recv_headers() {
            match actions.recv.recv_headers(frame, &mut stream, counts) {
                Ok(()) => Ok(()),
                Err(RecvHeaderBlockError::Oversize(resp)) => {
                    if let Some(resp) = resp {
                        let mut send_buffer = send_buffer.inner.lock().unwrap();
                        let sent = actions.send.send_headers(
                            resp,
                            &mut *send_buffer,
                            &mut stream,
                            counts,
                            &mut actions.task,
                        );
                        debug_assert!(sent.is_ok(), "oversize response should not fail");

                        let _ = actions.send.schedule_implicit_reset(
                            &mut stream,
                            Reason::PROTOCOL_ERROR,
                            counts,
                        );

                        actions
                            .recv
                            .enqueue_reset_expiration(&mut stream, counts, reset_pending);

                        Ok(())
                    } else {
                        Err(Error::library_reset(stream.id, Reason::PROTOCOL_ERROR))
                    }
                }
                Err(RecvHeaderBlockError::State(err)) => Err(err),
            }
        } else if !frame.is_end_stream() {
            // Receiving trailers that don't set EOS is a "malformed"
            // message. Malformed messages are a stream error.
            proto_err!(stream: "recv_headers: trailers frame was not EOS; stream={:?}", stream.id);
            Err(Error::library_reset(stream.id, Reason::PROTOCOL_ERROR))
        } else {
            actions.recv.recv_trailers(frame, &mut stream, counts)
        };

        // The send buffer is only used to emit RST_STREAM. A delivered
        // header block does not touch it.
        let res = if !matches!(res, Err(Error::Reset(..))) {
            res
        } else {
            let mut locked = send_buffer.inner.lock().unwrap();
            actions.reset_on_recv_stream_err(
                &mut *locked,
                &mut stream,
                counts,
                res,
                reset_pending,
                discarded,
            )
        };
        counts.transition_after(stream, is_pending_reset);
        res
    }

    fn recv_data<B>(
        &mut self,
        peer: peer::Dyn,
        send_buffer: &SendBuffer<B>,
        frame: frame::Data,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<bool, Error> {
        let id = frame.stream_id();

        let mut stream = if let Some(stream) = self.store.sole_hit(id) {
            stream
        } else {
            match self.store.find_mut(&id) {
                Some(stream) => stream,
                None => {
                    // The GOAWAY process has begun. All streams with a greater ID
                    // than specified as part of GOAWAY should be ignored.
                    if id > self.actions.recv.max_stream_id() {
                        tracing::trace!(
                            "id ({:?}) > max_stream_id ({:?}), ignoring DATA",
                            id,
                            self.actions.recv.max_stream_id()
                        );

                        // We still need to account for connection-level flow control.
                        let sz = frame.flow_controlled_len();
                        assert!(sz <= super::MAX_WINDOW_SIZE as usize);
                        let sz = sz as WindowSize;
                        self.actions.recv.ignore_data(sz)?;

                        return Ok(false);
                    }

                    if self.actions.may_have_forgotten_stream(peer, id) {
                        tracing::debug!("recv_data for old stream={:?}, sending STREAM_CLOSED", id,);

                        let sz = frame.flow_controlled_len();
                        // This should have been enforced at the codec::FramedRead layer, so
                        // this is just a sanity check.
                        assert!(sz <= super::MAX_WINDOW_SIZE as usize);
                        let sz = sz as WindowSize;
                        self.actions.recv.ignore_data(sz)?;

                        // Our RST_STREAM is on its way or has arrived. Another
                        // for each frame would soon reach the limit on resets.
                        if self.actions.recv.may_have_forgotten_reset(id) {
                            if !frame.is_end_stream() {
                                self.counts
                                    .record_discarded_data_frame(frame.payload().len())
                                    .map_err(|_| too_many_data_frames())?;
                            }
                            return Ok(false);
                        }

                        return Err(Error::library_reset(id, Reason::STREAM_CLOSED));
                    }

                    proto_err!(conn: "recv_data: stream not found; id={:?}", id);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }
            }
        };

        let reset_pending = &self.reset_pending;
        let actions = &mut self.actions;
        // The reset flag and the closed check are the same slot. `transition`
        // looks it up twice around this body.
        let slot = stream.stream_ptr();

        self.counts.transition_at(stream, slot, |counts, stream| {
            let sz = frame.flow_controlled_len();
            let is_end_stream = frame.is_end_stream();
            let payload_len = frame.payload().len();
            // A reserve slot represents one queued small response on this
            // stream. Under the connection lock, a live receiver and
            // non-reset stream either queues this nonempty frame or errors.
            let consider_reserve = !is_end_stream
                && payload_len > 0
                && payload_len < proto::DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD
                && counts.has_small_response_reserve();
            let (reserved, slot) = if consider_reserve {
                let reserved = counts.reserve_small_response(stream);
                // Eligibility reborrows the stream through Ptr. A stable slab
                // address does not preserve the old raw pointer's provenance.
                (reserved, stream.stream_ptr())
            } else {
                (false, slot)
            };
            let received = actions
                .recv
                .recv_data(frame, stream, slot, reserved, counts);
            let reserved_queued = reserved && matches!(&received, Ok(true));
            if reserved && !reserved_queued {
                counts.release_small_response(stream);
            }
            // Non-final, nonempty small DATA shares the configured budget
            // whether queued or discarded, except for reserved queued frames.
            // Final DATA bypasses this accounting, including ignored frames
            // on locally reset streams.
            let res = match received {
                Ok(queued) if !is_end_stream && !reserved_queued => {
                    let recorded = if queued {
                        counts.record_queued_data_frame(payload_len)
                    } else {
                        counts
                            .record_discarded_data_frame(payload_len)
                            .map(|()| false)
                    };
                    recorded.map_err(|_| too_many_data_frames())
                }
                Ok(_) => Ok(false),
                Err(err) => Err(err),
            };

            // Any stream error after receiving a DATA frame means
            // we won't give the data to the user, and so they can't
            // release the capacity. We do it automatically.
            if let Err(err @ Error::Reset(..)) = res {
                let _ = actions.recv.release_connection_capacity(sz as WindowSize);
                let mut send_buffer = send_buffer.inner.lock().unwrap();
                actions
                    .reset_on_recv_stream_err(
                        &mut *send_buffer,
                        stream,
                        counts,
                        Err(err),
                        reset_pending,
                        discarded,
                    )
                    .map(|()| false)
            } else {
                res
            }
        })
    }

    fn recv_reset<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        frame: frame::Reset,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        let id = frame.stream_id();

        if id.is_zero() {
            proto_err!(conn: "recv_reset: invalid stream ID 0");
            return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
        }

        // The GOAWAY process has begun. All streams with a greater ID than
        // specified as part of GOAWAY should be ignored.
        if id > self.actions.recv.max_stream_id() {
            tracing::trace!(
                "id ({:?}) > max_stream_id ({:?}), ignoring RST_STREAM",
                id,
                self.actions.recv.max_stream_id()
            );
            return Ok(());
        }

        let stream = match self.store.find_mut(&id) {
            Some(stream) => stream,
            None => {
                // TODO: Are there other error cases?
                self.actions
                    .ensure_not_idle(self.counts.peer(), id)
                    .map_err(Error::library_go_away)?;

                return Ok(());
            }
        };

        if stream.is_pending_open {
            proto_err!(conn: "recv_reset: received frame on idle stream {:?}", id);
            return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
        }

        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        let actions = &mut self.actions;

        self.counts.transition(stream, |counts, stream| {
            actions.recv.recv_reset(frame, stream, counts)?;
            actions
                .send
                .handle_error(send_buffer, stream, counts, discarded);
            assert!(stream.state.is_closed());
            Ok(())
        })
    }

    fn recv_window_update<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        frame: frame::WindowUpdate,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        let id = frame.stream_id();

        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        if id.is_zero() {
            self.actions
                .send
                .recv_connection_window_update(frame, &mut self.store, &mut self.counts)
                .map_err(Error::library_go_away)?;
        } else {
            // The remote may send window updates for streams that the local now
            // considers closed. It's ok...
            if let Some(mut stream) = self.store.find_mut(&id) {
                if stream.is_pending_open {
                    proto_err!(conn: "recv_window_update: received frame on idle stream {:?}", id);
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }

                let res = self
                    .actions
                    .send
                    .recv_stream_window_update(
                        frame.size_increment(),
                        send_buffer,
                        &mut stream,
                        &mut self.counts,
                        &mut self.actions.task,
                        discarded,
                    )
                    .map_err(|reason| Error::library_reset(id, reason));

                return self.actions.reset_on_recv_stream_err(
                    send_buffer,
                    &mut stream,
                    &mut self.counts,
                    res,
                    &self.reset_pending,
                    discarded,
                );
            } else if id > self.actions.recv.max_stream_id() && !self.counts.peer().is_local_init(id) {
                // Like HEADERS and DATA above. gRPC C core sends this frame
                // right after the HEADERS that GOAWAY told us to ignore.
                tracing::trace!("id ({:?}) > max_stream_id, ignoring WINDOW_UPDATE", id);
            } else {
                self.actions
                    .ensure_not_idle(self.counts.peer(), id)
                    .map_err(Error::library_go_away)?;
            }
        }

        Ok(())
    }

    fn handle_error<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        err: proto::Error,
        discarded: &mut Vec<Frame<B>>,
    ) -> StreamId {
        let actions = &mut self.actions;
        let counts = &mut self.counts;
        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        let last_processed_id = actions.recv.last_processed_id();

        self.store.for_each(|stream| {
            counts.transition(stream, |counts, stream| {
                actions.recv.handle_error(&err, &mut *stream, counts);
                actions
                    .send
                    .handle_error(send_buffer, stream, counts, discarded);
            })
        });

        actions.conn_error = Some(err);

        last_processed_id
    }

    fn recv_go_away<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        frame: &frame::GoAway,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        let actions = &mut self.actions;
        let counts = &mut self.counts;
        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        let last_stream_id = frame.last_stream_id();

        actions.send.recv_go_away(last_stream_id)?;

        let err = Error::remote_go_away(frame.debug_data().clone(), frame.reason());

        let peer = counts.peer();
        self.store.for_each(|stream| {
            if stream.id > last_stream_id && peer.is_local_init(stream.id) {
                counts.transition(stream, |counts, stream| {
                    actions.recv.handle_error(&err, &mut *stream, counts);
                    actions
                        .send
                        .handle_error(send_buffer, stream, counts, discarded);
                })
            }
        });

        actions.conn_error = Some(err);

        Ok(())
    }

    fn recv_push_promise<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        frame: frame::PushPromise,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        let id = frame.stream_id();
        let promised_id = frame.promised_id();

        // First, ensure that the initiating stream is still in a valid state.
        let parent_key = match self.store.find_mut(&id) {
            Some(stream) => {
                // The GOAWAY process has begun. All streams with a greater ID
                // than specified as part of GOAWAY should be ignored.
                if id > self.actions.recv.max_stream_id() {
                    tracing::trace!(
                        "id ({:?}) > max_stream_id ({:?}), ignoring PUSH_PROMISE",
                        id,
                        self.actions.recv.max_stream_id()
                    );
                    return Ok(());
                }

                // The stream must be receive open
                if !stream.state.ensure_recv_open()? {
                    proto_err!(conn: "recv_push_promise: initiating stream is not opened");
                    return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
                }

                stream.key()
            }
            None => {
                proto_err!(conn: "recv_push_promise: initiating stream is in an invalid state");
                return Err(Error::library_go_away(Reason::PROTOCOL_ERROR));
            }
        };

        // TODO: Streams in the reserved states do not count towards the concurrency
        // limit. However, it seems like there should be a cap otherwise this
        // could grow in memory indefinitely.

        // Ensure that we can reserve streams
        self.actions.recv.ensure_can_reserve()?;

        // Next, open the stream.
        //
        // If `None` is returned, then the stream is being refused. There is no
        // further work to be done.
        if self
            .actions
            .recv
            .open(promised_id, Open::PushPromise, &mut self.counts)?
            .is_none()
        {
            self.refusal_pending.store(true, Ordering::Release);
            return Ok(());
        }

        // Try to handle the frame and create a corresponding key for the pushed stream
        // this requires a bit of indirection to make the borrow checker happy.
        let child_key: Option<store::Key> = {
            // Create state for the stream
            let stream = self.store.insert(promised_id, {
                Stream::new(
                    promised_id,
                    self.actions.send.init_window_sz(),
                    self.actions.recv.init_window_sz(),
                )
            });

            let reset_pending = &self.reset_pending;
            let actions = &mut self.actions;

            self.counts.transition(stream, |counts, stream| {
                let stream_valid = actions.recv.recv_push_promise(frame, stream, counts);

                match stream_valid {
                    Ok(()) => Ok(Some(stream.key())),
                    _ => {
                        let mut send_buffer = send_buffer.inner.lock().unwrap();
                        actions
                            .reset_on_recv_stream_err(
                                &mut *send_buffer,
                                stream,
                                counts,
                                stream_valid,
                                reset_pending,
                                discarded,
                            )
                            .map(|()| None)
                    }
                }
            })?
        };
        // If we're successful, push the headers and stream...
        if let Some(child) = child_key {
            let mut ppp = self.store[parent_key].pending_push_promises.take();
            ppp.push(&mut self.store.resolve(child));

            let parent = &mut self.store.resolve(parent_key);
            parent.pending_push_promises = ppp;
            parent.notify_push(&mut self.counts);
        };

        Ok(())
    }

    fn recv_eof<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        clear_pending_accept: bool,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), ()> {
        let actions = &mut self.actions;
        let counts = &mut self.counts;
        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        if actions.conn_error.is_none() {
            actions.conn_error = Some(
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "connection closed because of a broken pipe",
                )
                .into(),
            );
        }

        tracing::trace!("Streams::recv_eof");

        self.store.for_each(|stream| {
            counts.transition(stream, |counts, stream| {
                actions.recv.recv_eof(stream, counts);

                // This handles resetting send state associated with the
                // stream
                actions
                    .send
                    .handle_error(send_buffer, stream, counts, discarded);
            })
        });

        actions.clear_queues(clear_pending_accept, &mut self.store, counts);
        Ok(())
    }

    fn buffer_pending<T, B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        dst: &mut Codec<T, Prioritized<B>>,
        retired: &mut RetiredData<B>,
        discarded: &mut Vec<Frame<B>>,
    ) -> io::Result<BufferStatus>
    where
        T: AsyncWrite + Unpin,
        B: Buf,
    {
        // WINDOW_UPDATE never needs the frame slab lock.
        let updates = self
            .actions
            .recv
            .buffer_pending(&mut self.store, &mut self.counts, dst);
        if updates == BufferStatus::CodecFull || self.actions.send.is_idle() {
            return Ok(updates);
        }

        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let sent = self.actions.send.buffer_pending(
            &mut send_buffer,
            &mut self.store,
            &mut self.counts,
            dst,
            retired,
            discarded,
        )?;
        Ok(if sent == BufferStatus::Idle {
            updates
        } else {
            sent
        })
    }

    /// Take back every frame the codec has written. Returns whether one of
    /// them had a tail, which is queued again.
    fn reclaim_written_frames<T, B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        dst: &mut Codec<T, Prioritized<B>>,
        retired: &mut RetiredData<B>,
    ) -> bool
    where
        B: Buf,
    {
        let mut requeued = false;
        while let Some(frame) = dst.take_last_data_frame() {
            retired.push(frame);
            // The slab lock is for a remainder that has to be queued again.
            if retired.has_tail() {
                let mut send_buffer = send_buffer.inner.lock().unwrap();
                requeued |= self.actions.send.reclaim_partial(
                    &mut send_buffer,
                    &mut self.store,
                    retired,
                );
            } else {
                self.actions.send.reclaim_consumed(retired);
            }
        }
        requeued
    }

    fn send_reset<B>(
        &mut self,
        send_buffer: &SendBuffer<B>,
        id: StreamId,
        reason: Reason,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), crate::h2_backend::proto::error::GoAway> {
        let key = match self.store.find_entry(id) {
            Entry::Occupied(e) => e.key(),
            Entry::Vacant(e) => {
                // Resetting a stream we don't know about? That could be OK...
                //
                // 1. As a server, we just received a request, but that request
                //    was bad, so we're resetting before even accepting it.
                //    This is totally fine.
                //
                // 2. The remote may have sent us a frame on new stream that
                //    it's *not* supposed to have done, and thus, we don't know
                //    the stream. In that case, sending a reset will "open" the
                //    stream in our store. Maybe that should be a connection
                //    error instead? At least for now, we need to update what
                //    our vision of the next stream is.
                if self.counts.peer().is_local_init(id) {
                    // We normally would open this stream, so update our
                    // next-send-id record.
                    self.actions.send.maybe_reset_next_stream_id(id);
                } else {
                    // We normally would recv this stream, so update our
                    // next-recv-id record.
                    self.actions.recv.maybe_reset_next_stream_id(id);
                }

                let stream = Stream::new(id, 0, 0);

                e.insert(stream)
            }
        };

        let stream = self.store.resolve(key);
        let mut send_buffer = send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;
        self.actions.send_reset(
            stream,
            reason,
            Initiator::Library,
            &mut self.counts,
            send_buffer,
            &self.reset_pending,
            discarded,
        )
    }
}

impl<B> Streams<B, client::Peer>
where
    B: Buf,
{
    pub fn poll_pending_open(
        &mut self,
        cx: &Context,
        pending: Option<&OpaqueStreamRef>,
    ) -> Poll<Result<(), crate::h2_backend::Error>> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        me.actions.ensure_no_conn_error()?;
        me.actions.send.ensure_next_stream_id()?;

        if let Some(pending) = pending {
            let mut stream = me.store.resolve(pending.key);
            tracing::trace!("poll_pending_open; stream = {:?}", stream.is_pending_open);
            if stream.is_pending_open {
                stream.wait_send(cx, &mut me.counts);
                return Poll::Pending;
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl<B, P> Streams<B, P>
where
    P: Peer,
{
    /// DATA on the steady path. Skips building a [`DynStreams`] just to pass
    /// the peer and the send buffer into the lock.
    /// Returns true when the connection should yield to response readers.
    pub(crate) fn recv_data(&mut self, frame: frame::Data) -> Result<bool, Error> {
        let mut discarded = Vec::new();
        let mut me = self.inner.lock().unwrap();
        me.recv_data(P::r#dyn(), &self.send_buffer, frame, &mut discarded)
    }

    /// HEADERS on the steady path. Same as [`Self::recv_data`].
    pub(crate) fn recv_headers(&mut self, frame: Box<frame::Headers>) -> Result<(), Error> {
        receive_headers(&self.inner, P::r#dyn(), &self.send_buffer, frame)
    }

    pub fn as_dyn(&self) -> DynStreams<'_, B> {
        let Self {
            inner,
            send_buffer,
            refusal_pending: _,
            reset_pending: _,
            streams_open: _,
            buffer_idle: _,
            _p,
        } = self;
        DynStreams {
            inner,
            send_buffer,
            peer: P::r#dyn(),
        }
    }

    /// This function is safe to call multiple times.
    ///
    /// A `Result` is returned to avoid panicking if the mutex is poisoned.
    pub fn recv_eof(&mut self, clear_pending_accept: bool) -> Result<(), ()> {
        self.as_dyn().recv_eof(clear_pending_accept)
    }

    pub(crate) fn max_send_streams(&self) -> usize {
        self.inner.lock().unwrap().counts.max_send_streams()
    }

    pub(crate) fn max_recv_streams(&self) -> usize {
        self.inner.lock().unwrap().counts.max_recv_streams()
    }

    #[cfg(any())]
    pub fn num_active_streams(&self) -> usize {
        let me = self.inner.lock().unwrap();
        me.store.num_active_streams()
    }

    pub fn has_streams(&self) -> bool {
        let me = self.inner.lock().unwrap();
        me.counts.has_streams()
    }

    #[inline]
    pub fn has_streams_or_other_references(&self) -> bool {
        // While a stream is counted this is true regardless of `refs`.
        // The flag is updated under the stream lock and loaded with Acquire,
        // so a same-task close is visible to the check after `poll`.
        // The lock stays out of line: a live connection takes this branch.
        if self.streams_open.load(Ordering::Acquire) {
            return true;
        }
        self.locked_has_streams_or_refs()
    }

    /// Idle connection: no stream flag is set, so confirm under the lock.
    #[cold]
    #[inline(never)]
    fn locked_has_streams_or_refs(&self) -> bool {
        let me = self.inner.lock().unwrap();
        me.counts.has_streams() || me.refs > 1
    }

    #[cfg(any())]
    pub fn num_wired_streams(&self) -> usize {
        let me = self.inner.lock().unwrap();
        me.store.num_wired_streams()
    }
}

impl<B, P: Peer> Streams<B, P> {
    #[inline]
    pub(crate) fn spares(&self) -> &crate::wire::spares::Spares {
        &self.send_buffer.spares
    }
}

// no derive because we don't need B and P to be Clone.
impl<B, P> Clone for Streams<B, P>
where
    P: Peer,
{
    fn clone(&self) -> Self {
        let mut inner = self.inner.lock().unwrap();
        inner.refs += 1;
        inner.counts.owners += 1;
        drop(inner);
        Streams {
            inner: self.inner.clone(),
            send_buffer: self.send_buffer.clone(),
            refusal_pending: self.refusal_pending.clone(),
            reset_pending: self.reset_pending.clone(),
            streams_open: self.streams_open.clone(),
            buffer_idle: self.buffer_idle.clone(),
            _p: ::std::marker::PhantomData,
        }
    }
}

impl<B, P> Drop for Streams<B, P>
where
    P: Peer,
{
    fn drop(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.refs -= 1;
            inner.counts.owners -= 1;
            if inner.counts.owners <= 1 {
                inner.counts.clear_open_if_idle();
            }
            if inner.refs == 1 {
                inner.counts.mark_connection_work_pending();
                wake_driver(inner);
            }
        }
    }
}

// ===== impl StreamRef =====

impl<B> StreamRef<B> {
    /// Queue DATA only if the configured stream buffer can hold it. Returning
    /// the original buffer lets the caller wait without copying or cloning it.
    pub(crate) fn try_send_data(
        &mut self,
        data: B,
        end_stream: bool,
    ) -> Result<Result<(), crate::h2_backend::Error>, B>
    where
        B: Buf,
    {
        // Filled after the stream ID is known; its declaration determines
        // drop order even if validation or a payload callback unwinds.
        let mut pending_frame;
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;
        let mut stream = me.store.resolve(self.opaque.key);
        let actions = &mut me.actions;
        let len = data.remaining();
        // The buffer check, the stream id, and an end-of-stream close share
        // one slot. The close used to look the stream up again.
        let slot = stream.stream_ptr();
        #[allow(
            unsafe_code,
            reason = "the buffer check and the end-of-stream close share this slot"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        let stream_id = unsafe {
            if len
                > actions
                    .send
                    .max_buffer_size()
                    .saturating_sub((*slot).buffered_send_data)
            {
                return Err(data);
            }
            (*slot).id
        };
        let mut frame = frame::Data::new(stream_id, data);
        frame.set_end_stream(end_stream);
        pending_frame = Some(frame);
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        // A non-empty frame that does not end the stream adds buffered
        // bytes, so the stream cannot be closed. The close check would
        // look the stream up again and then do nothing.
        if !end_stream && len > 0 {
            let result = {
                actions.send.send_data(
                    &mut pending_frame,
                    &mut send_buffer,
                    &mut stream,
                    slot,
                    &mut me.counts,
                    &mut actions.task,
                )
            };
            if result.is_ok() {
                return Ok(Ok(()));
            }
            let result = result.map_err(|error| {
                stream
                    .state
                    .send_error()
                    .map_or_else(|| error.into(), Into::into)
            });
            #[allow(
                unsafe_code,
                reason = "the reset flag is read from the slot the buffer check already resolved"
            )]
            // SAFETY: slot was resolved from this live stream while its store mutex
            // is held. No slab insertion or stream removal precedes this access.
            let pending = unsafe { (*slot).is_pending_reset_expiration() };
            me.counts.transition_after(stream, pending);
            return Ok(result);
        }
        Ok(me.counts.transition_at(stream, slot, |counts, stream| {
            actions
                .send
                .send_data(
                    &mut pending_frame,
                    &mut send_buffer,
                    stream,
                    slot,
                    counts,
                    &mut actions.task,
                )
                .map_err(|error| {
                    stream
                        .state
                        .send_error()
                        .map_or_else(|| error.into(), Into::into)
                })
        }))
    }

    pub fn send_data(&mut self, data: B, end_stream: bool) -> Result<(), crate::h2_backend::Error>
    where
        B: Buf,
    {
        let mut pending_frame;
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);
        let actions = &mut me.actions;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;
        // The id and the close check share the slot `transition` would look up twice.
        let slot = stream.stream_ptr();
        #[allow(
            unsafe_code,
            reason = "the frame id is read from the slot the close check reuses"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        let stream_id = unsafe { (*slot).id };

        let mut frame = frame::Data::new(stream_id, data);
        frame.set_end_stream(end_stream);
        pending_frame = Some(frame);
        me.counts.transition_at(stream, slot, |counts, stream| {
            // Send the data frame
            actions
                .send
                .send_data(
                    &mut pending_frame,
                    send_buffer,
                    stream,
                    slot,
                    counts,
                    &mut actions.task,
                )
                .map_err(|error| {
                    stream
                        .state
                        .send_error()
                        .map_or_else(|| error.into(), Into::into)
                })
        })
    }

    pub fn send_trailers(&mut self, trailers: HeaderMap) -> Result<(), crate::h2_backend::Error> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);
        let actions = &mut me.actions;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;
        // The id and the close share the slot `transition` would look up again.
        let slot = stream.stream_ptr();
        #[allow(
            unsafe_code,
            reason = "the trailer id is read from the slot the close reuses"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        let frame = frame::Headers::trailers_boxed(unsafe { (*slot).id }, trailers);

        me.counts.transition_at(stream, slot, |counts, stream| {
            actions
                .send
                .send_trailers(frame, send_buffer, stream, slot, counts, &mut actions.task)
                .map_err(|error| {
                    stream
                        .state
                        .send_error()
                        .map_or_else(|| error.into(), Into::into)
                })
        })
    }

    pub fn send_reset(&mut self, reason: Reason) {
        let mut discarded = Vec::new();
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let stream = me.store.resolve(self.opaque.key);
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        match me.actions.send_reset(
            stream,
            reason,
            Initiator::User,
            &mut me.counts,
            send_buffer,
            &me.reset_pending,
            &mut discarded,
        ) {
            Ok(()) => (),
            Err(crate::h2_backend::proto::error::GoAway { .. }) => {
                // this should never happen, because Initiator::User resets do
                // not count toward the local limit.
                // we could perhaps make this state impossible, if we made the
                // initiator argument a generic, and so this could return
                // Infallible instead of an impossible GoAway, but oh well.
                unreachable!("Initiator::User should not error sending reset");
            }
        }
    }

    pub fn send_informational_headers(&mut self, frame: frame::Headers) -> Result<(), UserError> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let stream = me.store.resolve(self.opaque.key);
        let actions = &mut me.actions;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        me.counts.transition(stream, |counts, stream| {
            // For informational responses (1xx), we need to send headers without
            // changing the stream state. This allows multiple informational responses
            // to be sent before the final response.

            // Validate that this is actually an informational response
            debug_assert!(
                frame.is_informational(),
                "Frame must be informational after conversion from informational response"
            );

            // Ensure the frame is not marked as end_stream for informational responses
            if frame.is_end_stream() {
                return Err(UserError::UnexpectedFrameType);
            }

            // Send the interim informational headers directly to the buffer without state changes
            // This bypasses the normal send_headers flow that would transition the stream state
            actions.send.send_interim_informational_headers(
                frame,
                send_buffer,
                stream,
                counts,
                &mut actions.task,
            )
        })
    }

    pub fn send_response(
        &mut self,
        mut response: Response<()>,
        end_of_stream: bool,
    ) -> Result<(), UserError> {
        // Clear before taking lock, incase extensions contain a StreamRef.
        response.extensions_mut().clear();
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);
        let actions = &mut me.actions;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;
        // The id, the close, and the queued response share one slot.
        let slot = stream.stream_ptr();
        #[allow(
            unsafe_code,
            reason = "the response id is read from the slot the close and the frame share"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        let stream_id = unsafe { (*slot).id };

        me.counts.transition_at(stream, slot, |counts, stream| {
            let frame = server::Peer::convert_send_message(stream_id, response, end_of_stream);

            actions.send.send_headers_boxed(
                frame,
                send_buffer,
                stream,
                slot,
                counts,
                &mut actions.task,
            )
        })
    }

    /// Complete an unfinished response through a surviving terminal owner.
    ///
    /// Logical END_STREAM is the commit boundary: queued successful trailers
    /// are never replaced because a timer is observed later. Unsent DATA is
    /// detached before native trailers so flow control cannot hide that ending.
    /// The owner decides whether its protocol can append ending DATA or needs a
    /// reset after headers. Payload owners are dropped outside the engine and
    /// send-buffer locks.
    pub(crate) fn finish_response(
        &mut self,
        mut response: Response<()>,
        trailers: HeaderMap,
        ending_data: Option<B>,
        post_header: server::DeadlineEnding,
    ) -> Result<bool, crate::h2_backend::Error>
    where
        B: Buf,
    {
        response.extensions_mut().clear();
        let validation =
            Send::check_headers(response.headers()).and_then(|()| Send::check_headers(&trailers));
        // Unused branch inputs also outlive the locks. A body owner or an
        // extension may have a destructor that reenters this connection.
        let mut response = Some(response);
        let mut trailers = Some(trailers);
        let mut ending_data = ending_data;
        let mut ending_frame = None;
        let mut discarded = Vec::new();
        let result = {
            let mut locked = self.opaque.inner.lock().unwrap();
            let me = &mut *locked;
            let mut stream = me.store.resolve(self.opaque.key);
            if stream.state.is_send_closed() {
                return Ok(false);
            }
            validation.map_err(crate::h2_backend::Error::from)?;
            let mut buffer = self.send_buffer.inner.lock().unwrap();
            let buffer = &mut *buffer;
            let actions = &mut me.actions;
            me.counts.wakes.push(actions.task.take());
            stream.notify_all(&mut me.counts);
            if stream.state.is_send_streaming()
                && matches!(post_header, server::DeadlineEnding::Reset)
            {
                actions.send.discard_queued_for_terminal(
                    buffer,
                    &mut stream,
                    &mut me.counts,
                    false,
                    &mut discarded,
                );
                actions
                    .send_reset(
                        stream,
                        Reason::CANCEL,
                        Initiator::User,
                        &mut me.counts,
                        buffer,
                        &me.reset_pending,
                        &mut discarded,
                    )
                    .map(|()| true)
                    .map_err(|error| crate::h2_backend::Error::from(error.reason))
            } else {
                me.counts
                    .transition(stream, |counts, stream| -> Result<bool, UserError> {
                        if stream.state.is_send_streaming() {
                            match post_header {
                                server::DeadlineEnding::Trailers => {
                                    actions.send.discard_queued_for_terminal(
                                        buffer,
                                        stream,
                                        counts,
                                        true,
                                        &mut discarded,
                                    );
                                    let trailers =
                                        trailers.take().ok_or(UserError::UnexpectedFrameType)?;
                                    let frame = frame::Headers::trailers_boxed(stream.id, trailers);
                                    let slot = stream.stream_ptr();
                                    actions.send.send_trailers(
                                        frame,
                                        buffer,
                                        stream,
                                        slot,
                                        counts,
                                        &mut actions.task,
                                    )?;
                                }
                                server::DeadlineEnding::Data => {
                                    let data =
                                        ending_data.take().ok_or(UserError::UnexpectedFrameType)?;
                                    let mut frame = frame::Data::new(stream.id, data);
                                    frame.set_end_stream(true);
                                    ending_frame = Some(frame);
                                    let slot = stream.stream_ptr();
                                    actions.send.send_data(
                                        &mut ending_frame,
                                        buffer,
                                        stream,
                                        slot,
                                        counts,
                                        &mut actions.task,
                                    )?;
                                }
                                server::DeadlineEnding::Reset => {
                                    return Err(UserError::UnexpectedFrameType);
                                }
                            }
                        } else {
                            let response = response
                                .take()
                                .ok_or(UserError::PollResetAfterSendResponse)?;
                            let initial = server::Peer::convert_send_message(
                                stream.id,
                                response,
                                ending_data.is_none(),
                            );
                            let slot = stream.stream_ptr();
                            actions.send.send_headers_boxed(
                                initial,
                                buffer,
                                stream,
                                slot,
                                counts,
                                &mut actions.task,
                            )?;
                            if let Some(data) = ending_data.take() {
                                let mut frame = frame::Data::new(stream.id, data);
                                frame.set_end_stream(true);
                                ending_frame = Some(frame);
                                let slot = stream.stream_ptr();
                                actions.send.send_data(
                                    &mut ending_frame,
                                    buffer,
                                    stream,
                                    slot,
                                    counts,
                                    &mut actions.task,
                                )?;
                            }
                        }
                        Ok(true)
                    })
                    .map_err(crate::h2_backend::Error::from)
            }
        };
        drop(discarded);
        result
    }

    /// Send the stock HTTP 200 without copying an `http::Response`.
    ///
    /// The encoder can reconstruct the fields from the frame marker alone.
    pub fn send_stock_response(&mut self, end_of_stream: bool) -> Result<(), UserError> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);
        let actions = &mut me.actions;
        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;
        let slot = stream.stream_ptr();
        #[allow(
            unsafe_code,
            reason = "the response id is read from the slot the close and the frame share"
        )]
        // SAFETY: slot was resolved from this live stream while its store mutex
        // is held. No slab insertion or stream removal precedes this access.
        let stream_id = unsafe { (*slot).id };
        let mut frame =
            frame::Headers::response_boxed(stream_id, http::StatusCode::OK, HeaderMap::new());
        frame.preset_stock_response();
        if end_of_stream {
            frame.set_end_stream();
        }

        me.counts.transition_at(stream, slot, |counts, stream| {
            actions.send.send_headers_boxed(
                frame,
                send_buffer,
                stream,
                slot,
                counts,
                &mut actions.task,
            )
        })
    }

    pub fn send_push_promise(
        &mut self,
        mut request: Request<()>,
    ) -> Result<StreamRef<B>, UserError> {
        // Clear before taking lock, incase extensions contain a StreamRef.
        request.extensions_mut().clear();
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut send_buffer = self.send_buffer.inner.lock().unwrap();
        let send_buffer = &mut *send_buffer;

        let actions = &mut me.actions;
        let promised_id = actions.send.reserve_local()?;

        let child_key = {
            let mut child_stream = me.store.insert(
                promised_id,
                Stream::new(
                    promised_id,
                    actions.send.init_window_sz(),
                    actions.recv.init_window_sz(),
                ),
            );
            child_stream.state.reserve_local()?;
            child_stream.is_pending_push = true;
            child_stream.key()
        };

        let pushed = {
            let mut stream = me.store.resolve(self.opaque.key);

            let frame = crate::h2_backend::server::Peer::convert_push_message(
                stream.id,
                promised_id,
                request,
            )?;

            actions.send.send_push_promise(
                frame,
                send_buffer,
                &mut stream,
                &mut me.counts,
                &mut actions.task,
            )
        };

        if let Err(err) = pushed {
            let mut child_stream = me.store.resolve(child_key);
            child_stream.unlink();
            child_stream.remove();
            return Err(err);
        }

        me.refs += 1;
        let opaque =
            OpaqueStreamRef::new(self.opaque.inner.clone(), &mut me.store.resolve(child_key));

        Ok(StreamRef {
            opaque,
            send_buffer: self.send_buffer.clone(),
        })
    }

    /// Called by a client to see if the current stream is pending open
    pub fn is_pending_open(&self) -> bool {
        let mut me = self.opaque.inner.lock().unwrap();
        me.store.resolve(self.opaque.key).is_pending_open
    }

    /// Request capacity to send data
    pub fn reserve_capacity(&mut self, capacity: usize) {
        let capacity = capacity.min(proto::MAX_WINDOW_SIZE as usize) as WindowSize;
        let mut guard = self.opaque.inner.lock().unwrap();
        let me = &mut *guard;

        let mut stream = me.store.resolve(self.opaque.key);

        if me
            .actions
            .send
            .reserve_capacity(capacity, &mut stream, &mut me.counts)
        {
            wake_driver(guard);
        }
    }

    /// Returns the stream's current send capacity.
    pub fn capacity(&self) -> WindowSize {
        self.capacity_and_limit().0
    }

    pub(crate) fn spares(&self) -> Arc<crate::wire::spares::Spares> {
        Arc::clone(&self.send_buffer.spares)
    }

    /// Read available credit and the fixed queue bound under one lock.
    pub(crate) fn capacity_and_limit(&self) -> (WindowSize, usize) {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;
        let mut stream = me.store.resolve(self.opaque.key);
        let send = &me.actions.send;
        (send.capacity(&mut stream), send.max_buffer_size())
    }

    /// Request to be notified when the stream's capacity increases
    pub fn poll_capacity(&mut self, cx: &Context) -> Poll<Option<Result<WindowSize, Error>>> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);

        me.actions
            .send
            .poll_capacity(cx, &mut stream, &mut me.counts)
    }

    /// Wait until the local queue can take `want` more bytes without passing
    /// `limit`, or is empty.
    pub(crate) fn poll_room(
        &mut self,
        cx: &Context,
        want: usize,
        limit: usize,
    ) -> Poll<Option<Result<(), Error>>> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;
        let mut stream = me.store.resolve(self.opaque.key);
        me.actions
            .send
            .poll_room(cx, want, limit, &mut stream, &mut me.counts)
    }

    /// Wait for outbound DATA to drain, failing on reset or disconnect.
    pub(crate) fn poll_send_drained(
        &mut self,
        cx: &Context,
    ) -> Poll<Result<(), crate::h2_backend::Error>> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);

        me.actions
            .send
            .poll_send_drained(cx, &mut stream, &mut me.counts)
    }

    /// Request to be notified for if a `RST_STREAM` is received for this stream.
    pub(crate) fn poll_reset(
        &mut self,
        cx: &Context,
        mode: proto::PollReset,
    ) -> Poll<Result<Reason, crate::h2_backend::Error>> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.opaque.key);

        me.actions
            .send
            .poll_reset(cx, &mut stream, mode, &mut me.counts)
    }

    /// Observe cancellation without collapsing remote RST, GOAWAY and local
    /// stream failures into a bare HTTP/2 reason.
    pub(crate) fn poll_reset_cause(&mut self, cx: &Context) -> Poll<crate::h2_backend::Error> {
        let mut me = self.opaque.inner.lock().unwrap();
        let me = &mut *me;
        let mut stream = me.store.resolve(self.opaque.key);
        me.actions
            .send
            .poll_reset_cause(cx, &mut stream, &mut me.counts)
    }

    pub(crate) fn tcp_peer(&self) -> Option<std::net::SocketAddr> {
        self.opaque.tcp_peer()
    }

    pub fn clone_to_opaque(&self) -> OpaqueStreamRef {
        self.opaque.clone()
    }

    pub fn stream_id(&self) -> StreamId {
        self.opaque.stream_id()
    }
}

impl<B> Clone for StreamRef<B> {
    fn clone(&self) -> Self {
        StreamRef {
            opaque: self.opaque.clone(),
            send_buffer: self.send_buffer.clone(),
        }
    }
}

// ===== impl OpaqueStreamRef =====

impl OpaqueStreamRef {
    pub(crate) fn tcp_peer(&self) -> Option<std::net::SocketAddr> {
        self.inner.lock().unwrap().tcp_peer
    }

    /// The connection's upload slot while no other request stream is open.
    pub(crate) fn lone_upload_slot(&self) -> Option<&crate::transport::hosted::UploadSlot> {
        let shared = &self.inner;
        let lone = shared.lock().unwrap().counts.num_send_streams() <= 1;
        lone.then_some(&shared.uploads)
    }

    fn new(inner: Arc<Shared>, stream: &mut store::Ptr) -> OpaqueStreamRef {
        stream.ref_inc();
        OpaqueStreamRef {
            inner,
            key: stream.key(),
        }
    }
    /// Called by a client to check for a received response.
    pub fn poll_response(&mut self, cx: &Context) -> Poll<Result<Response<()>, proto::Error>> {
        // Clone and drop can both reenter the engine. An unused replacement
        // must outlive the guard if a response or reset wins the race.
        let mut replacement = None;
        loop {
            let mut guard = self.inner.lock().unwrap();
            let me = &mut *guard;
            let mut stream = me.store.resolve(self.key);
            if let Poll::Ready(result) = me.actions.recv.poll_response(&mut stream) {
                return Poll::Ready(result);
            }
            let task = &mut stream.recv_task;
            if task.as_ref().is_some_and(|old| old.will_wake(cx.waker())) {
                return Poll::Pending;
            }
            // Detach the previous reader on the first pass. Its drop or the
            // new clone can deliver HEADERS or a reset. Resolve the stream and
            // recheck before installing the replacement on the second pass.
            let installed = replacement.is_some();
            let previous = std::mem::replace(task, replacement);
            drop(guard);
            drop(previous);
            if installed {
                return Poll::Pending;
            }
            replacement = Some(cx.waker().clone());
        }
    }

    /// Called by a client to check for informational responses (1xx status codes)
    pub fn poll_informational(
        &mut self,
        cx: &Context,
    ) -> Poll<Option<Result<Response<()>, proto::Error>>> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.key);

        me.actions
            .recv
            .poll_informational(cx, &mut stream, &mut me.counts)
    }
    /// Called by a client to check for a pushed request.
    pub fn poll_pushed(
        &mut self,
        cx: &Context,
    ) -> Poll<Option<Result<(Request<()>, OpaqueStreamRef), proto::Error>>> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.key);
        me.actions
            .recv
            .poll_pushed(cx, &mut stream, &mut me.counts)
            .map_ok(|(h, key)| {
                me.refs += 1;
                let opaque_ref =
                    OpaqueStreamRef::new(self.inner.clone(), &mut me.store.resolve(key));
                (h, opaque_ref)
            })
    }

    pub fn is_end_stream(&self) -> bool {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        let stream = me.store.resolve(self.key);

        me.actions.recv.is_end_stream(&stream)
    }

    pub fn poll_data(&mut self, cx: &Context) -> Poll<Option<Result<Bytes, proto::Error>>> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.key);

        me.actions
            .recv
            .poll_data(cx, &mut stream, &mut me.counts)
            .map_ok(|data| {
                let payload = data.into_payload(&mut me.counts, &mut stream);
                me.counts.credit_discarded_for_consumed_data(payload.len());
                payload
            })
    }

    /// Take the next chunk and return its window under one stream lock.
    pub fn poll_data_released(
        &mut self,
        cx: &Context,
    ) -> Poll<Option<Result<Bytes, proto::Error>>> {
        self.poll_data_batch_released(cx, None)
            .map_ok(|(first, _)| first)
    }

    /// Take one payload and optionally prefetch queued chunks under the same
    /// lock. Always admit the first frame, even if it exceeds the batch limit.
    /// Return the total consumed bytes for the receive-window estimator.
    pub fn poll_data_batch_released(
        &mut self,
        cx: &Context,
        rest: Option<&mut std::collections::VecDeque<Bytes>>,
    ) -> Poll<Option<Result<(Bytes, usize), proto::Error>>> {
        const BATCH_WINDOW_MIN: WindowSize = 256 * 1024;
        const BATCH_MAX_BYTES: usize = 64 * 1024;
        const BATCH_MAX_CHUNKS: usize = 64;

        let mut guard = self.inner.lock().unwrap();
        let me = &mut *guard;
        let mut stream = me.store.resolve(self.key);
        let Some(first) = ready!(me.actions.recv.poll_data(cx, &mut stream, &mut me.counts)) else {
            return Poll::Ready(None);
        };
        let first = first?.into_payload(&mut me.counts, &mut stream);
        let mut total = first.len();
        // Keep small-window backpressure and leave an oversized follow-on
        // queued, with its window and framing budget still charged.
        if let Some(rest) = rest.filter(|_| me.actions.recv.init_window_sz() >= BATCH_WINDOW_MIN) {
            for _ in 0..BATCH_MAX_CHUNKS {
                if total >= BATCH_MAX_BYTES {
                    break;
                }
                let Some(next) = me
                    .actions
                    .recv
                    .try_pop_data(&mut stream, BATCH_MAX_BYTES - total)
                else {
                    break;
                };
                let payload = next.into_payload(&mut me.counts, &mut stream);
                total += payload.len();
                rest.push_back(payload);
            }
        }
        // HTTP/2 limits each DATA frame to 24 bits, and the batch limit is smaller.
        let update = total != 0
            && me
                .actions
                .recv
                .release_capacity(total as WindowSize, &mut stream)
                .map_err(|_| proto::Error::library_go_away(Reason::INTERNAL_ERROR))?;
        me.counts.credit_discarded_for_consumed_data(total);
        if update {
            wake_driver(guard);
        }
        Poll::Ready(Some(Ok((first, total))))
    }

    pub fn poll_trailers(&mut self, cx: &Context) -> Poll<Option<Result<HeaderMap, proto::Error>>> {
        let mut me = self.inner.lock().unwrap();
        let me = &mut *me;

        let mut stream = me.store.resolve(self.key);

        me.actions
            .recv
            .poll_trailers(cx, &mut stream, &mut me.counts)
    }

    pub(crate) fn available_recv_capacity(&self) -> isize {
        let me = self.inner.lock().unwrap();
        let me = &*me;

        let stream = &me.store[self.key];
        stream.recv_flow.available().into()
    }

    pub(crate) fn used_recv_capacity(&self) -> WindowSize {
        let me = self.inner.lock().unwrap();
        let me = &*me;

        let stream = &me.store[self.key];
        stream.in_flight_recv_data
    }

    /// Releases recv capacity back to the peer. This may result in sending
    /// WINDOW_UPDATE frames on both the stream and connection.
    pub fn release_capacity(&mut self, capacity: WindowSize) -> Result<(), UserError> {
        let mut guard = self.inner.lock().unwrap();
        let me = &mut *guard;
        let mut stream = me.store.resolve(self.key);
        if me.actions.recv.release_capacity(capacity, &mut stream)? {
            wake_driver(guard);
        }
        Ok(())
    }

    /// Clear the receive queue and set the status to no longer receive data frames.
    pub(crate) fn clear_recv_buffer(&mut self) {
        let mut guard = self.inner.lock().unwrap();
        let me = &mut *guard;
        let mut stream = me.store.resolve(self.key);
        stream.is_recv = false;
        if me
            .actions
            .recv
            .clear_recv_buffer(&mut stream, &mut me.counts)
        {
            wake_driver(guard);
        }
    }

    pub fn stream_id(&self) -> StreamId {
        self.inner.lock().unwrap().store[self.key].id
    }
}

impl fmt::Debug for OpaqueStreamRef {
    fn fmt(&self, fmt: &mut fmt::Formatter) -> fmt::Result {
        match self.inner.state.try_lock() {
            Ok(me) => {
                let stream = &me.store[self.key];
                fmt.debug_struct("OpaqueStreamRef")
                    .field("stream_id", &stream.id)
                    .field("ref_count", &stream.ref_count)
                    .finish()
            }
            Err(_) => fmt
                .debug_struct("OpaqueStreamRef")
                .field("inner", &"<Locked>")
                .finish(),
        }
    }
}

impl Clone for OpaqueStreamRef {
    fn clone(&self) -> Self {
        // Increment the ref count
        let mut inner = self.inner.lock().unwrap();
        inner.store.resolve(self.key).ref_inc();
        inner.refs += 1;

        OpaqueStreamRef {
            inner: self.inner.clone(),
            key: self.key,
        }
    }
}

impl Drop for OpaqueStreamRef {
    fn drop(&mut self) {
        drop_stream_ref(&self.inner, self.key);
    }
}

/// Consume the registration atomically with the update. The executor may
/// immediately reenter the stream engine when notified.
fn wake_driver(mut guard: Locked<'_>) {
    let driver = guard.actions.task.take();
    drop(guard);
    if let Some(task) = driver {
        task.wake();
    }
}

fn drop_stream_ref(inner: &Shared, key: store::Key) {
    let mut guard = match inner.lock() {
        Ok(inner) => inner,
        Err(_) => {
            if ::std::thread::panicking() {
                tracing::trace!("StreamRef::drop; mutex poisoned");
                return;
            } else {
                panic!("StreamRef::drop; mutex poisoned");
            }
        }
    };

    let me = &mut *guard;
    me.refs -= 1;
    let mut stream = me.store.resolve(key);
    // The refcount, the early return, and the close check share this slot.
    let slot = stream.stream_ptr();

    // One slab lookup for the refcount and the early return. Each field
    // access otherwise re-checks the key.
    // The closed-and-unreferenced case wakes the connection. Read it with
    // the refcount so that path does not look the stream up again.
    #[allow(
        unsafe_code,
        reason = "the refcount and the close check share the slot just resolved"
    )]
    let mut wake_conn = {
        // SAFETY: `slot` is this stream. Updating the refcount does not remove it.
        let stream = unsafe { &mut *slot };
        stream.ref_dec();

        // Another handle still owns an open stream, or close cleanup already
        // unlinked it. Cancel, wake, and final release only run for the last
        // reference of a stream that is already closed.
        if stream.ref_count > 0 && (stream.protocol_unlinked || !stream.is_closed()) {
            return;
        }
        stream.ref_count == 0 && stream.is_closed()
    };

    tracing::trace!("drop_stream_ref; stream={:?}", stream);

    // Close, reset and window updates share one driver. Finish the
    // transition before a reentrant executor can poll the connection.
    let actions = &mut me.actions;
    let reset_pending = &me.reset_pending;
    me.counts.transition_at(stream, slot, |counts, stream| {
        wake_conn |= maybe_cancel(stream, actions, counts, reset_pending);

        if stream.ref_count == 0 {
            // Release any recv window back to connection, no one can access
            // it anymore.
            wake_conn |= actions.recv.release_closed_capacity(stream, counts);

            // We won't be able to reach our push promises anymore
            let mut ppp = stream.pending_push_promises.take();
            while let Some(promise) = ppp.pop(stream.store_mut()) {
                counts.transition(promise, |counts, stream| {
                    wake_conn |= maybe_cancel(stream, actions, counts, reset_pending);
                });
            }
        }
    });
    if wake_conn {
        me.counts.mark_connection_work_pending();
        wake_driver(guard);
    }
}

fn maybe_cancel(
    stream: &mut store::Ptr,
    actions: &mut Actions,
    counts: &mut Counts,
    pending: &AtomicBool,
) -> bool {
    if stream.is_canceled_interest() {
        // Server is allowed to early respond without fully consuming the client input stream
        // But per the RFC, must send a RST_STREAM(NO_ERROR) in such cases. https://www.rfc-editor.org/rfc/rfc7540#section-8.1
        // Some other http2 implementation may interpret other error code as fatal if not respected (i.e: nginx https://trac.nginx.org/nginx/ticket/2376)
        let reason = if counts.peer().is_server()
            && stream.state.is_send_closed()
            && stream.state.is_recv_streaming()
        {
            Reason::NO_ERROR
        } else {
            Reason::CANCEL
        };

        let wake_conn = actions.send.schedule_implicit_reset(stream, reason, counts);
        actions
            .recv
            .enqueue_reset_expiration(stream, counts, pending);
        wake_conn
    } else {
        false
    }
}

// ===== impl SendBuffer =====

impl<B> SendBuffer<B> {
    fn new() -> Self {
        let inner = Mutex::new(Buffer::new());
        SendBuffer {
            inner,
            spares: Arc::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        let buf = self.inner.lock().unwrap();
        buf.is_empty()
    }
}

// ===== impl Actions =====

impl Actions {
    #[allow(
        clippy::too_many_arguments,
        reason = "reset state and queue accounting stay under the engine locks; discarded owners belong to the outer caller"
    )]
    fn send_reset<B>(
        &mut self,
        stream: store::Ptr,
        reason: Reason,
        initiator: Initiator,
        counts: &mut Counts,
        send_buffer: &mut Buffer<Frame<B>>,
        pending: &AtomicBool,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), crate::h2_backend::proto::error::GoAway> {
        counts.transition(stream, |counts, stream| {
            if initiator.is_library() {
                if counts.can_inc_num_local_error_resets() {
                    counts.inc_num_local_error_resets();
                } else {
                    tracing::warn!(
                        "locally-reset streams reached limit ({:?})",
                        counts.max_local_error_resets().unwrap(),
                    );
                    return Err(crate::h2_backend::proto::error::GoAway {
                        reason: Reason::ENHANCE_YOUR_CALM,
                        debug_data: "too_many_internal_resets".into(),
                    });
                }
            }

            self.send.send_reset(
                reason,
                initiator,
                send_buffer,
                stream,
                counts,
                &mut self.task,
                discarded,
            );
            self.recv.enqueue_reset_expiration(stream, counts, pending);
            // if a RecvStream is parked, ensure it's notified
            stream.notify_recv(counts);

            Ok(())
        })
    }

    fn reset_on_recv_stream_err<B>(
        &mut self,
        buffer: &mut Buffer<Frame<B>>,
        stream: &mut store::Ptr,
        counts: &mut Counts,
        res: Result<(), Error>,
        pending: &AtomicBool,
        discarded: &mut Vec<Frame<B>>,
    ) -> Result<(), Error> {
        if let Err(Error::Reset(stream_id, reason, initiator)) = res {
            debug_assert_eq!(stream_id, stream.id);

            if counts.can_inc_num_local_error_resets() {
                counts.inc_num_local_error_resets();

                // Reset the stream.
                self.send.send_reset(
                    reason,
                    initiator,
                    buffer,
                    stream,
                    counts,
                    &mut self.task,
                    discarded,
                );
                self.recv.enqueue_reset_expiration(stream, counts, pending);
                // if a RecvStream is parked, ensure it's notified
                stream.notify_recv(counts);
                Ok(())
            } else {
                tracing::warn!(
                    "reset_on_recv_stream_err; locally-reset streams reached limit ({:?})",
                    counts.max_local_error_resets().unwrap(),
                );
                Err(Error::library_go_away_data(
                    Reason::ENHANCE_YOUR_CALM,
                    "too_many_internal_resets",
                ))
            }
        } else {
            res
        }
    }

    fn ensure_not_idle(&mut self, peer: peer::Dyn, id: StreamId) -> Result<(), Reason> {
        if peer.is_local_init(id) {
            self.send.ensure_not_idle(id)
        } else {
            self.recv.ensure_not_idle(id)
        }
    }

    fn ensure_no_conn_error(&self) -> Result<(), proto::Error> {
        if let Some(ref err) = self.conn_error {
            Err(err.clone())
        } else {
            Ok(())
        }
    }

    /// Check if we possibly could have processed and since forgotten this stream.
    ///
    /// If we send a RST_STREAM for a stream, we will eventually "forget" about
    /// the stream to free up memory. It's possible that the remote peer had
    /// frames in-flight, and by the time we receive them, our own state is
    /// gone. We *could* tear everything down by sending a GOAWAY, but it
    /// is more likely to be latency/memory constraints that caused this,
    /// and not a bad actor. So be less catastrophic, the spec allows
    /// us to send another RST_STREAM of STREAM_CLOSED.
    fn may_have_forgotten_stream(&self, peer: peer::Dyn, id: StreamId) -> bool {
        if id.is_zero() {
            return false;
        }
        if peer.is_local_init(id) {
            self.send.may_have_created_stream(id)
        } else {
            self.recv.may_have_created_stream(id)
        }
    }

    fn clear_queues(&mut self, clear_pending_accept: bool, store: &mut Store, counts: &mut Counts) {
        self.recv.clear_queues(clear_pending_accept, store, counts);
        self.send.clear_queues(store, counts);
    }
}

#[cfg(test)]
#[path = "retirement_tests.rs"]
mod retirement_tests;
