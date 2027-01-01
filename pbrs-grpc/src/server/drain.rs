//! Response draining: handler race, cancel guards, and wire writers.

use super::deadline::{before_commit, reset_reason};
use crate::codec::CodecMessage;
use crate::compression::CompressionAlgorithm;
use crate::config::Wire;
use crate::limits::ByteBudgetTracker;
use crate::metadata::Metadata;
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use crate::request::{Request, Response};
use crate::status::{Code, Status};
use crate::stream::Streaming;
use crate::telemetry::{CallLabels, CancellationEvent, CancellationReason, LifecycleObserver};
use crate::transport::{SendResponse, SendStream, h2 as backend};
use crate::wire::encode::checked_budget_frame_len;
use crate::wire::{
    ImmediateSend, OutBatch, encode_msg, grpc_trailers, let_producer_catch_up,
    select_outbound_codec, select_stream_codec, send_frame, send_frame_if_ready, send_ok_headers,
};
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
#[allow(
    clippy::disallowed_types,
    reason = "short waker-registry sections; no await under lock and wakers run after unlocking"
)]
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};
use std::task::{Context, Poll, Waker};

/// Server-side cancel signal.
///
/// A watch channel notifies when its last receiver is dropped. Handlers that
/// never call [`Request::cancelled`] still paid that, so this flag only wakes
/// tasks that have started waiting.
pub(crate) struct CancelFlag {
    pub(crate) deadline: super::deadline::CallDeadline,
    /// Cancellation and waiter registration share one modification order.
    state: AtomicU8,
    #[allow(
        clippy::disallowed_types,
        reason = "short waker-registry sections; no await under lock and wakers run after unlocking"
    )]
    // Slab reuses abandoned registrations in O(1); storage follows peak live
    // waiters rather than the number of cancelled select branches over time.
    waiters: Mutex<slab::Slab<Waker>>,
}

impl CancelFlag {
    const CANCELLED: u8 = 1;
    const ARMED: u8 = 2;
    const FOLLOWS_INPUT: u8 = 4;
    const ALONE: u8 = 8;

    pub(crate) fn new() -> Arc<Self> {
        if let Some(flag) = take_spare_cancel() {
            // The slot may still be marked cancelled from the call that
            // finished. The next call has not been cancelled.
            flag.state.store(0, Ordering::Release);
            flag.deadline.reset();
            return flag;
        }
        #[allow(
            clippy::disallowed_types,
            reason = "short waker-registry sections; no await under lock and wakers run after unlocking"
        )]
        let waiters = Mutex::new(slab::Slab::new());
        Arc::new(Self {
            deadline: super::deadline::CallDeadline::new(),
            state: AtomicU8::new(0),
            waiters,
        })
    }

    /// The call mostly waits for request DATA, so it can stay on the
    /// connection task that decodes it.
    pub(super) fn set_follows_input(&self) {
        self.state.fetch_or(Self::FOLLOWS_INPUT, Ordering::Relaxed);
    }

    pub(super) fn follows_input(&self) -> bool {
        self.state.load(Ordering::Relaxed) & Self::FOLLOWS_INPUT != 0
    }

    /// The connection had no other suspended call when this one arrived.
    pub(super) fn set_alone(&self) {
        self.state.fetch_or(Self::ALONE, Ordering::Relaxed);
    }

    pub(super) fn is_alone(&self) -> bool {
        self.state.load(Ordering::Relaxed) & Self::ALONE != 0
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) & Self::CANCELLED != 0
    }

    pub(crate) fn signal(&self) {
        // Either registration observes CANCELLED, or this operation observes
        // ARMED and wakes it. Separate release/acquire flags could both miss.
        if self.state.fetch_or(Self::CANCELLED, Ordering::AcqRel) & Self::ARMED != 0 {
            self.wake_waiters();
        }
    }

    #[cold]
    #[inline(never)]
    fn wake_waiters(&self) {
        let waiters = match self.waiters.lock() {
            Ok(mut waiters) => std::mem::take(&mut *waiters),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        };
        for (_, waiter) in waiters {
            waiter.wake();
        }
    }
}

/// Resolves when `flag` is signalled. `None` never resolves.
pub(crate) fn wait_cancel(flag: Option<Arc<CancelFlag>>) -> WaitCancel {
    WaitCancel { flag, slot: None }
}

/// [`wait_cancel`]'s state.
pub(crate) struct WaitCancel {
    flag: Option<Arc<CancelFlag>>,
    slot: Option<usize>,
}

impl Future for WaitCancel {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let Some(flag) = this.flag.as_ref() else {
            return Poll::Pending;
        };
        if flag.is_cancelled() {
            return Poll::Ready(());
        }
        let needs_update = this.slot.is_none_or(|index| {
            let waiters = match flag.waiters.lock() {
                Ok(waiters) => waiters,
                Err(poisoned) => poisoned.into_inner(),
            };
            waiters
                .get(index)
                .is_none_or(|waiter| !waiter.will_wake(cx.waker()))
        });
        if needs_update {
            // RawWaker clone/drop callbacks may reenter signal. Neither runs
            // under the registry lock; an unchanged waker needs no clone.
            let replacement = cx.waker().clone();
            let previous = {
                let mut waiters = match flag.waiters.lock() {
                    Ok(waiters) => waiters,
                    Err(poisoned) => poisoned.into_inner(),
                };
                // No registration can appear after cancellation drains the
                // slab: stale slot handles must never alias a later waiter.
                // The shared RMW also closes the first-registration wake race.
                if flag.state.fetch_or(CancelFlag::ARMED, Ordering::AcqRel) & CancelFlag::CANCELLED
                    != 0
                {
                    Some(replacement)
                } else if let Some(waiter) = this.slot.and_then(|index| waiters.get_mut(index)) {
                    Some(std::mem::replace(waiter, replacement))
                } else {
                    this.slot = Some(waiters.insert(replacement));
                    None
                }
            };
            drop(previous);
        }
        if flag.is_cancelled() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

impl Drop for WaitCancel {
    fn drop(&mut self) {
        let (Some(flag), Some(index)) = (&self.flag, self.slot.take()) else {
            return;
        };
        let removed = {
            let mut waiters = match flag.waiters.lock() {
                Ok(waiters) => waiters,
                Err(poisoned) => poisoned.into_inner(),
            };
            waiters.try_remove(index)
        };
        // A waker destructor may signal this same flag.
        drop(removed);
    }
}

/// Wake spawned work as soon as the server deadline wins, not after trailers.
pub(crate) fn notify_deadline<T>(outcome: &Result<T, Status>, cancel: &CancelFlag) {
    if matches!(outcome, Err(s) if s.code() == Code::DeadlineExceeded) {
        cancel.signal();
    }
}

/// Resolve when the client `RST_STREAM`s this RPC.
///
/// Unary handlers that have already read the request (and streaming handlers
/// that are not currently reading) would otherwise run to completion after
/// the caller has gone. `SendResponse::poll_reset` sees the reset without
/// needing the request body.
pub(crate) async fn wait_client_reset(respond: &mut backend::SendResponse) -> Status {
    drop(std::future::poll_fn(|cx| respond.poll_reset(cx)).await);
    Status::cancelled()
}

/// Race the handler against a client reset, signalling spawned work on RST.
///
/// After signalling, poll the handler once so a body awaiting
/// [`Request::cancelled`] can finish. A handler that ignores cancel stays
/// `Pending` and is dropped, the same as before.
pub(crate) async fn run_handler<T>(
    respond: &mut backend::SendResponse,
    on_reset: Arc<CancelFlag>,
    handler: impl Future<Output = Result<T, Status>>,
    tap: Option<&crate::binlog::CallLogger>,
) -> Result<T, Status> {
    tokio::pin!(handler);
    tokio::select! {
        biased;
        result = &mut handler => result,
        gone = wait_client_reset(respond) => {
            on_reset.signal();
            if let Some(tap) = tap {
                tap.log_cancel();
            }
            match poll_fn(|cx| Poll::Ready(handler.as_mut().poll(cx))).await {
                Poll::Ready(result) => result,
                Poll::Pending => Err(gone),
            }
        }
    }
}

/// Owns [`Request::cancelled`] from request setup through the response write.
///
/// Dropping a live handler's owner also signals cancellation. Moving this guard
/// into the response keeps spawned producers alive after the handler returns,
/// until the stream drains, the client resets, or the deadline fires.
pub(crate) struct CancelOnDrop(Option<Arc<CancelFlag>>);

impl CancelOnDrop {
    pub(crate) fn new(flag: Arc<CancelFlag>) -> Self {
        Self(Some(flag))
    }

    #[expect(
        clippy::expect_used,
        reason = "the private guard is constructed live; its flag is only taken inside Drop after its final use"
    )]
    pub(crate) fn flag(&self) -> &Arc<CancelFlag> {
        self.0.as_ref().expect("live cancellation guard")
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        let Some(flag) = self.0.take() else {
            return;
        };
        // Other clones (the handler request, an in-flight reset waiter) still
        // need the signal. The last owner is the usual end of a call that
        // nobody waited on: keep the allocation for the next call.
        if Arc::strong_count(&flag) == 1 {
            if flag.state.load(Ordering::Acquire) & CancelFlag::ARMED != 0 {
                flag.wake_waiters();
            }
            flag.state.store(0, Ordering::Release);
            stash_spare_cancel(flag);
            return;
        }
        flag.signal();
    }
}

const MAX_SPARE_CANCEL: usize = 64;

thread_local! {
    static SPARE_CANCEL: std::cell::RefCell<Vec<Arc<CancelFlag>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn take_spare_cancel() -> Option<Arc<CancelFlag>> {
    SPARE_CANCEL
        .try_with(|pool| pool.borrow_mut().pop())
        .ok()
        .flatten()
}

fn stash_spare_cancel(flag: Arc<CancelFlag>) {
    // Thread shutdown drops the pool; any remaining flags are freed with the closure.
    let _thread_shutdown = SPARE_CANCEL.try_with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < MAX_SPARE_CANCEL {
            pool.push(flag);
        }
    });
}

/// Keep [`CancelOnDrop`] alive across `write`.
///
/// Locals not named in the write future can be dropped at `.await` (NLL).
/// A manual future holds the guard as a field so it cannot drop until `write`
/// completes — `write.await; drop(cancel)` is not enough.
pub(crate) fn hold_cancel<F: Future<Output = ()>>(cancel: CancelOnDrop, write: F) -> HoldCancel<F> {
    HoldCancel {
        write,
        cancel: Some(cancel),
    }
}

pin_project_lite::pin_project! {
    /// [`hold_cancel`]'s state: poll `write`, drop the guard only when it finishes.
    pub(crate) struct HoldCancel<F> {
        cancel: Option<CancelOnDrop>,
        #[pin]
        write: F,
    }
}

impl<F: Future<Output = ()>> Future for HoldCancel<F> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.project();
        match this.write.poll(cx) {
            Poll::Ready(()) => {
                this.cancel.take();
                Poll::Ready(())
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

#[cfg(feature = "grpc-web")]
struct WebWriter<'a> {
    text: crate::web::TextEncoder,
    call: &'a CancelFlag,
}
#[cfg(feature = "grpc-web")]
impl<'a> WebWriter<'a> {
    fn new(call: &'a CancelFlag) -> Self {
        Self {
            text: crate::web::TextEncoder::new(),
            call,
        }
    }
}
#[cfg(feature = "grpc-web")]
impl std::ops::Deref for WebWriter<'_> {
    type Target = crate::web::TextEncoder;
    fn deref(&self) -> &Self::Target {
        &self.text
    }
}
#[cfg(feature = "grpc-web")]
impl std::ops::DerefMut for WebWriter<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.text
    }
}
#[cfg(feature = "grpc-web")]
impl Drop for WebWriter<'_> {
    fn drop(&mut self) {
        self.call.deadline.save_web_carry(self.text.carry());
    }
}

/// Per-call settings shared by headers, body frames and trailers. Negotiate
/// compression once so the header and each compressed frame use the same codec.
pub(super) struct ResponseWriter {
    pub(super) wire: Wire,
    pub(super) deadline: Option<tokio::time::Instant>,
    pub(super) prefer_gzip: bool,
    pub(super) negotiated: Option<CompressionAlgorithm>,
    pub(super) budget: ByteBudgetTracker,
    pub(super) observer: Option<Arc<dyn LifecycleObserver>>,
    pub(super) binlog: Option<crate::binlog::CallLogger>,
    pub(super) channelz_socket: Option<crate::channelz::SocketId>,
    pub(super) call: Arc<CancelFlag>,
    #[cfg(feature = "grpc-web")]
    pub(super) web: Option<crate::web::WebContext>,
}

/// Report the status we could encode, even when the caller supplied more
/// metadata than the response can hold.
pub(super) fn send_rejection(
    respond: &mut backend::SendResponse,
    status: Status,
    #[cfg(feature = "grpc-web")] web: Option<crate::web::WebContext>,
) -> Status {
    #[cfg(feature = "grpc-web")]
    if let Some(web) = web {
        return crate::web::send_trailers_only(respond, web, status, &Metadata::new());
    }
    crate::wire::send_trailers_only(respond, status, &Metadata::new())
}

impl ResponseWriter {
    // A writer can observe the reset before the deadline owner gets a turn.
    // Keep its provenance separate from the status of the failed operation.
    fn report_reset(&self, labels: &CallLabels<'_>, reason: Option<CancellationReason>) {
        let Some(reason) = reason else { return };
        self.call.signal();
        if self.call.deadline.record_cancellation() {
            if let Some(observer) = &self.observer {
                observer.on_cancellation(&CancellationEvent {
                    call: *labels,
                    reason,
                });
            }
            if let Some(tap) = &self.binlog {
                tap.log_cancel();
            }
        }
    }

    /// Rejected by the handler or interceptor before response headers.
    pub(super) fn reject(&self, respond: &mut backend::SendResponse, status: Status) -> Status {
        let status = send_rejection(
            respond,
            status,
            #[cfg(feature = "grpc-web")]
            self.web,
        );
        if let Some(tap) = &self.binlog {
            tap.log_trailer(&Metadata::new(), &status);
        }
        status
    }

    fn headers(
        &self,
        respond: &mut backend::SendResponse,
        headers: &Metadata,
        codec: Option<CompressionAlgorithm>,
    ) -> Result<backend::SendStream, Status> {
        #[cfg(feature = "grpc-web")]
        if let Some(web) = self.web {
            return crate::web::send_ok_headers(
                respond,
                web,
                headers,
                codec,
                self.wire.accept_gzip,
            );
        }
        send_ok_headers(respond, headers, codec, self.wire.accept_gzip)
    }

    // Split the handler's envelope before building the future. Extensions and
    // other local response state need no space in a suspended write.
    pub(super) fn unary<Resp: CodecMessage>(
        &self,
        response: Response<Resp>,
        mut respond: backend::SendResponse,
        labels: &CallLabels<'_>,
    ) -> impl Future<Output = Status> {
        let (msg, headers, trailers, compress) = response.split();
        let codec = select_outbound_codec(compress, self.prefer_gzip, self.negotiated);
        async move {
            // Keep the reply alive through the terminal write. A user-defined
            // destructor may consume the remaining deadline.
            let encoded = encode_msg(&msg, codec, self.wire.limits, self.wire.gzip_level);
            before_commit(&self.call).await;
            let (frame, permit) = match encoded.and_then(|frame| {
                let permit = self.budget.acquire(frame.total_len())?;
                Ok((frame, permit))
            }) {
                Ok(pair) => pair,
                Err(status) => {
                    if let Some(tap) = &self.binlog {
                        tap.log_trailer(&Metadata::new(), &status);
                    }
                    before_commit(&self.call).await;
                    #[cfg(feature = "grpc-web")]
                    if let Some(web) = self.web {
                        return crate::web::try_send_trailers_only(
                            &mut respond,
                            web,
                            &status,
                            &Metadata::new(),
                        )
                        .map_or_else(|error| error, |()| status);
                    }
                    return crate::wire::send::try_send_trailers_only(
                        &mut respond,
                        &status,
                        &Metadata::new(),
                    )
                    .map_or_else(|error| error, |()| status);
                }
            };
            before_commit(&self.call).await;
            let mut send = match self.headers(&mut respond, &headers, codec) {
                Ok(send) => send,
                Err(status) => return status,
            };
            if let Some(tap) = &self.binlog {
                tap.log_server_header(&headers);
                tap.log_written_frame(&frame);
            }
            if let Some(observer) = &self.observer {
                observer.on_bytes_sent(labels, frame.total_len());
                self.call.deadline.note_sent_frame(frame.total_len());
            }
            if let Some(socket) = self.channelz_socket {
                crate::channelz::Registry::global().note_messages(socket, true, 1);
            }
            before_commit(&self.call).await;
            #[cfg(feature = "grpc-web")]
            if let Some(web) = self.web {
                let mut text = WebWriter::new(&self.call);
                self.call.deadline.web_frame_started();
                if let Err(status) = crate::web::send_frame(
                    &mut send,
                    web.mode,
                    &mut text,
                    frame,
                    self.wire.send_buffer,
                )
                .await
                {
                    drop(permit);
                    self.report_reset(labels, data_reset(&status));
                    return status;
                }
                self.call.deadline.web_frame_finished();
                drop(permit);
                before_commit(&self.call).await;
                return self
                    .web_trailers(&mut send, web.mode, &mut text, Status::ok(), trailers)
                    .await;
            }
            let written = match send_frame_if_ready(&mut send, frame, false, self.wire.send_buffer)
            {
                ImmediateSend::Done(result) => result,
                ImmediateSend::Blocked(frame) => {
                    send_frame(&mut send, frame, false, self.wire.send_buffer).await
                }
            };
            if let Err(status) = written {
                drop(permit);
                self.report_reset(labels, data_reset(&status));
                return status;
            }
            drop(permit);
            self.trailers(&mut send, Status::ok(), trailers).await
        }
    }

    pub(super) fn stream<Resp: CodecMessage + Send>(
        &self,
        response: Response<Streaming<Resp>>,
        mut respond: backend::SendResponse,
        labels: &CallLabels<'_>,
    ) -> impl Future<Output = Status> {
        let (mut stream, headers, trailers, compress) = response.split();
        async move {
            // Send headers before waiting for the first message. A client can
            // request initial metadata while the producer is still working.
            let codec = select_outbound_codec(compress, self.prefer_gzip, self.negotiated);
            before_commit(&self.call).await;
            let Ok(mut send) = self.headers(&mut respond, &headers, codec) else {
                return Status::unavailable("failed to send response headers");
            };
            if let Some(tap) = &self.binlog {
                tap.log_server_header(&headers);
            }
            before_commit(&self.call).await;
            #[cfg(feature = "grpc-web")]
            let mut web = self.web.map(|web| (web.mode, WebWriter::new(&self.call)));
            #[cfg(feature = "grpc-web")]
            let drained = match &mut web {
                Some((mode, text)) if mode.is_text() => {
                    self.drain_to_web_text(&mut stream, &mut send, *mode, text, codec, labels)
                        .await
                }
                _ => {
                    self.drain_to_wire(&mut stream, &mut send, codec, labels, web.is_some())
                        .await
                }
            };
            #[cfg(not(feature = "grpc-web"))]
            let drained = self
                .drain_to_wire(&mut stream, &mut send, codec, labels, false)
                .await;
            let mut status = match drained {
                Ok(()) => Status::ok(),
                Err(DrainError::Reset(error)) => {
                    self.report_reset(labels, Some(reset_reason(&error)));
                    return Status::from_h2_send(error);
                }
                Err(DrainError::Transport(reason)) => {
                    self.report_reset(labels, reason);
                    return Status::unavailable("transport closed during stream");
                }
                Err(DrainError::Producer(status)) => status,
            };
            // A producer that stopped because its own deadline expired must
            // not appear to the client as a clean end of stream.
            if status.is_ok()
                && self
                    .deadline
                    .is_some_and(|at| tokio::time::Instant::now() >= at)
            {
                status = Status::deadline_exceeded();
            }
            #[cfg(feature = "grpc-web")]
            if let Some((mode, mut text)) = web {
                return self
                    .web_trailers(&mut send, mode, &mut text, status, trailers)
                    .await;
            }
            self.trailers(&mut send, status, trailers).await
        }
    }

    async fn encode_trailers<T>(
        &self,
        status: &mut Status,
        mut trailers: Metadata,
        encode: impl Fn(&Status) -> Result<T, Status>,
    ) -> Result<T, Status> {
        // Successful streams can carry trailers from both the response and
        // the producer. Keep their values in that order, including repeats.
        if status.is_ok() && trailers.has_trailer_data() {
            match trailers.try_merge(status.metadata()) {
                Ok(()) => *status.metadata_mut() = trailers,
                Err(error) => *status = error,
            }
        }
        // Even if the metadata fits, adding the protocol fields can exceed
        // HeaderMap's capacity. Report the error on the wire and in the log.
        let encoded = encode(status).or_else(|error| {
            *status = error;
            encode(status)
        });
        // Encoding and a log sink can each consume the remaining deadline.
        before_commit(&self.call).await;
        let encoded = encoded?;
        if let Some(tap) = &self.binlog {
            tap.log_trailer(status.metadata(), status);
            before_commit(&self.call).await;
        }
        Ok(encoded)
    }

    async fn trailers(
        &self,
        send: &mut backend::SendStream,
        mut status: Status,
        trailers: Metadata,
    ) -> Status {
        before_commit(&self.call).await;
        let map = match self
            .encode_trailers(&mut status, trailers, grpc_trailers)
            .await
        {
            Ok(map) => map,
            Err(error) => return error,
        };
        match send.send_trailers(map) {
            Ok(()) => status,
            Err(error) => Status::from_h2_send(error),
        }
    }

    #[cfg(feature = "grpc-web")]
    async fn web_trailers(
        &self,
        send: &mut backend::SendStream,
        mode: crate::web::Mode,
        text: &mut crate::web::TextEncoder,
        mut status: Status,
        trailers: Metadata,
    ) -> Status {
        let frame = match self
            .encode_trailers(&mut status, trailers, crate::web::trailer_frame)
            .await
        {
            Ok(frame) => frame,
            Err(error) => return error,
        };
        self.call.deadline.web_frame_started();
        match crate::web::send_trailers(send, mode, text, frame, self.wire.send_buffer).await {
            Ok(()) => {
                self.call.deadline.web_frame_finished();
                status
            }
            Err(error) => error,
        }
    }

    #[cfg(feature = "grpc-web")]
    async fn drain_to_web_text<Resp: CodecMessage + Send>(
        &self,
        stream: &mut Streaming<Resp>,
        send: &mut backend::SendStream,
        web: crate::web::Mode,
        text: &mut crate::web::TextEncoder,
        advertised: Option<CompressionAlgorithm>,
        call_labels: &CallLabels<'_>,
    ) -> Result<(), DrainError> {
        let call = &self.call;
        let wire = self.wire;
        let channelz_entry = self.channelz_socket.and_then(crate::channelz::socket_entry);
        loop {
            before_commit(call).await;
            let item = tokio::select! {
                biased;
                error = poll_fn(|cx| send.poll_reset_cause(cx)) => {
                    return Err(DrainError::Reset(error));
                }
                item = stream.next_framed() => item,
            };
            let item = match item {
                Ok(Some(item)) => item,
                Ok(None) => break,
                Err(status) => return Err(DrainError::Producer(status)),
            };
            let codec = select_stream_codec(item.compressed, self.prefer_gzip, advertised);
            let frame = encode_msg(&item.message, codec, wire.limits, wire.gzip_level)
                .map_err(DrainError::Producer)?;
            let permit = self
                .budget
                .acquire(frame.total_len())
                .map_err(DrainError::Producer)?;
            if let Some(tap) = &self.binlog {
                tap.log_written_frame(&frame);
            }
            if let Some(obs) = &self.observer {
                obs.on_bytes_sent(call_labels, frame.total_len());
                call.deadline.note_sent_frame(frame.total_len());
            }
            if let Some(entry) = &channelz_entry {
                entry.add_messages(true, 1);
            }
            before_commit(call).await;
            call.deadline.web_frame_started();
            crate::web::send_frame(send, web, text, frame, wire.send_buffer)
                .await
                .map_err(|status| DrainError::Transport(data_reset(&status)))?;
            call.deadline.web_frame_finished();
            drop(permit);
        }
        Ok(())
    }

    /// Copy every message from `stream` onto `send`, batching each burst.
    async fn drain_to_wire<Resp: CodecMessage + Send>(
        &self,
        stream: &mut Streaming<Resp>,
        send: &mut backend::SendStream,
        advertised: Option<CompressionAlgorithm>,
        call_labels: &CallLabels<'_>,
        web: bool,
    ) -> Result<(), DrainError> {
        let call = &self.call;
        let mut wire = self.wire;
        wire.send_codec = advertised.unwrap_or_default();
        let mut output = ResponseBatch {
            permit: crate::limits::BytePermit::empty(),
            frames: OutBatch::new(wire),
            call,
            web,
        };
        if let Some(tap) = &self.binlog {
            output.frames.set_tap(tap.clone());
        }
        // One map lookup for the whole response. Each encoded message then
        // touches the entry's atomics.
        let channelz_entry = self.channelz_socket.and_then(crate::channelz::socket_entry);
        // Drop each direct response before polling the next one. This keeps
        // one message live even for large replies. Explicit byte budgets
        // keep the original pull boundaries for releasing permits.
        let direct = if self.budget.limit().is_none() {
            stream.direct_response_limit()
        } else {
            0
        };
        let limit = if direct == 0 { OutBatch::BURST } else { 1 };
        let mut items = Vec::with_capacity(stream.initial_batch_capacity(limit));
        // A lone ping-pong call replies once per request. Waiting for more
        // replies would wake a second runtime thread for nothing.
        let mut interactive = call.follows_input();
        let mut first_full = true;
        let mut wait_for_first = false;
        loop {
            before_commit(call).await;
            // Every burst begins with a cooperative receive. The nonblocking
            // channel fallback can make progress even after Tokio asks us to yield.
            if receive_batch(send, stream, &mut items, limit, true).await? == 0 {
                return Ok(());
            }
            if items.len() > 1 {
                interactive = false;
            }
            let mut remaining = OutBatch::BURST;
            let mut yielded = false;
            loop {
                let taken = items.len();
                remaining -= taken;
                let mut further = direct.saturating_sub(taken).min(remaining);
                let mut stalled = false;
                let mut ready = items.drain(..);
                let mut next = ready.next();
                while let Some(item) = next {
                    let ready_messages = if direct > 0 && output.frames.is_empty() {
                        1 + stream.direct_response_hint(remaining)
                    } else {
                        1 + ready.len()
                    };
                    let mut item = match item {
                        Ok(item) => item,
                        Err(status) => {
                            let status = consume_item_error(status);
                            return output.fail(send, status).await;
                        }
                    };
                    item.compressed =
                        select_stream_codec(item.compressed, self.prefer_gzip, advertised)
                            .is_some();
                    let encoded_len = item.message.encoded_len();
                    let frame_len = match checked_budget_frame_len(encoded_len, wire.limits) {
                        Ok(len) => len,
                        Err(status) => {
                            return output.fail(send, status).await;
                        }
                    };
                    // Give the connection a chance to send the first full
                    // batch before producing more. An exact final batch
                    // can commit its trailers immediately.
                    if wait_for_first || output.frames.needs_reclaim_flush() {
                        wait_for_output(send, call).await?;
                        wait_for_first = false;
                    }
                    if let Err(status) = self.budget.acquire_into(&mut output.permit, frame_len) {
                        return output.fail(send, status).await;
                    }
                    output.frames.prepare(encoded_len, send);
                    if let Err(status) =
                        output
                            .frames
                            .encode_ready_with_len(item, encoded_len, ready_messages)
                    {
                        return output.fail(send, status).await;
                    }
                    if let Some(obs) = &self.observer {
                        obs.on_bytes_sent(call_labels, frame_len);
                        call.deadline.note_sent_frame(frame_len);
                    }
                    if let Some(entry) = &channelz_entry {
                        entry.add_messages(true, 1);
                    }
                    if output.frames.is_full() {
                        output.flush(send).await?;
                        wait_for_first = std::mem::take(&mut first_full);
                    }
                    next = ready.next();
                    if next.is_none() && further > 0 && !output.frames.is_empty() {
                        next = stream.try_direct_response().await;
                        if next.is_some() {
                            further -= 1;
                            remaining -= 1;
                        } else {
                            stalled = true;
                        }
                    }
                }
                drop(ready);
                // A producer yield can only fill a partial write. After a
                // full write, begin the next burst with a cooperative receive.
                if remaining == 0 || output.frames.is_empty() || stalled {
                    break;
                }
                if stream.producer_finished() {
                    if direct == 0 {
                        break;
                    }
                    before_commit(call).await;
                    if receive_batch(send, stream, &mut items, 1, false).await? == 0 {
                        break;
                    }
                    continue;
                }
                if stream.try_recv_many(&mut items, remaining) > 0 {
                    interactive = false;
                    continue;
                }
                let single = remaining == OutBatch::BURST - 1;
                if !yielded && (!single || !interactive) {
                    yielded = true;
                    let_producer_catch_up().await;
                    if stream.try_recv_many(&mut items, remaining) > 0 {
                        interactive = false;
                        continue;
                    }
                    interactive = single;
                }
                break;
            }
            if !output.frames.is_empty() {
                output.flush(send).await?;
            }
        }
    }
}

/// A reset also ends streams waiting indefinitely for the next reply.
/// After the first pull, flush the partial batch as soon as the source stalls.
async fn receive_batch<T>(
    send: &mut backend::SendStream,
    stream: &mut Streaming<T>,
    items: &mut Vec<crate::stream::Item<T>>,
    limit: usize,
    wait: bool,
) -> Result<usize, DrainError> {
    tokio::select! {
        biased;
        error = poll_fn(|cx| send.poll_reset_cause(cx)) => Err(DrainError::Reset(error)),
        n = stream.recv_many(items, limit) => Ok(n),
        () = std::future::ready(()), if !wait => Ok(0),
    }
}

/// Why a stream stopped before its clean end.
enum DrainError {
    /// The producer was interrupted by a stream or connection reset.
    Reset(backend::Error),
    /// A DATA write failed. Local buffer errors have no cancellation cause.
    Transport(Option<CancellationReason>),
    /// The handler ended the stream with a status.
    Producer(Status),
}

// Only the typed cause of a wire write proves cancellation. A local buffer
// rejection or producer status can have the same code as a peer reset.
fn data_reset(status: &Status) -> Option<CancellationReason> {
    let error = std::error::Error::source(status)?.downcast_ref::<backend::Error>()?;
    (error.is_reset() || error.is_io() || error.is_go_away()).then(|| reset_reason(error))
}

/// A burst owns its budget until all queued messages have reached HTTP/2.
/// A producer error must flush the successful prefix before its trailers.
struct ResponseBatch<'a> {
    permit: crate::limits::BytePermit,
    frames: OutBatch,
    call: &'a CancelFlag,
    web: bool,
}

impl ResponseBatch<'_> {
    async fn flush(&mut self, send: &mut backend::SendStream) -> Result<(), DrainError> {
        before_commit(self.call).await;
        if self.web {
            self.call.deadline.web_frame_started();
        }
        self.frames
            .flush(send, false)
            .await
            .map_err(|status| DrainError::Transport(data_reset(&status)))?;
        if self.web {
            self.call.deadline.web_frame_finished();
        }
        self.permit = crate::limits::BytePermit::empty();
        Ok(())
    }

    async fn fail(
        &mut self,
        send: &mut backend::SendStream,
        status: Status,
    ) -> Result<(), DrainError> {
        self.flush(send).await?;
        Err(DrainError::Producer(status))
    }
}

async fn wait_for_output(
    send: &mut backend::SendStream,
    call: &CancelFlag,
) -> Result<(), DrainError> {
    before_commit(call).await;
    poll_fn(|cx| send.poll_send_drained(cx))
        .await
        .map_err(|error| DrainError::Transport(Some(reset_reason(&error))))?;
    before_commit(call).await;
    Ok(())
}

// Release the error box before awaiting the queued-message flush.
#[allow(
    clippy::boxed_local,
    reason = "the box must be consumed before the asynchronous flush"
)]
#[inline]
fn consume_item_error(error: Box<crate::stream::ItemError>) -> Status {
    (*error).into_status()
}

#[cfg(test)]
mod cancel_flag_wait_tests {
    use super::{CancelFlag, CancelOnDrop, wait_cancel};
    use std::future::poll_fn;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};
    use std::task::{Context, Poll, Wake, Waker};

    #[derive(Default)]
    struct WakeCount(AtomicUsize);

    impl Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[tokio::test]
    async fn signal_wakes_a_task_that_is_already_waiting() {
        let flag = CancelFlag::new();
        let waiting = wait_cancel(Some(Arc::clone(&flag)));
        let gate = Arc::clone(&flag);
        tokio::spawn(async move {
            tokio::task::yield_now().await;
            gate.signal();
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), waiting)
            .await
            .expect("waiter woke");
    }

    #[tokio::test]
    async fn signal_before_wait_is_ready_without_parking() {
        let flag = CancelFlag::new();
        flag.signal();
        let mut waiting = wait_cancel(Some(flag));
        poll_fn(|cx| {
            assert!(Pin::new(&mut waiting).poll(cx).is_ready());
            Poll::Ready(())
        })
        .await;
    }

    #[test]
    fn inbound_owner_abandoned_waiter_churn_releases_wakers_and_slots() {
        let flag = CancelFlag::new();
        let count = Arc::new(WakeCount::default());
        let waker = Waker::from(Arc::clone(&count));
        for _ in 0..10_000 {
            let mut waiting = wait_cancel(Some(Arc::clone(&flag)));
            assert!(
                Pin::new(&mut waiting)
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            drop(waiting);
        }
        assert_eq!(flag.waiters.lock().expect("waiters").len(), 0);
        assert_eq!(Arc::strong_count(&count), 2);
        assert!(flag.waiters.lock().expect("waiters").capacity() <= 4);
    }

    #[test]
    fn inbound_owner_reused_slots_preserve_two_active_waiters() {
        let flag = CancelFlag::new();
        let first_count = Arc::new(WakeCount::default());
        let first_waker = Waker::from(Arc::clone(&first_count));
        let mut first = wait_cancel(Some(Arc::clone(&flag)));
        assert!(
            Pin::new(&mut first)
                .poll(&mut Context::from_waker(&first_waker))
                .is_pending()
        );
        let second_count = Arc::new(WakeCount::default());
        let second_waker = Waker::from(Arc::clone(&second_count));
        let mut second = wait_cancel(Some(Arc::clone(&flag)));
        assert!(
            Pin::new(&mut second)
                .poll(&mut Context::from_waker(&second_waker))
                .is_pending()
        );
        for _ in 0..10_000 {
            let mut abandoned = wait_cancel(Some(Arc::clone(&flag)));
            assert!(
                Pin::new(&mut abandoned)
                    .poll(&mut Context::from_waker(&first_waker))
                    .is_pending()
            );
            drop(abandoned);
        }
        assert_eq!(flag.waiters.lock().expect("waiters").len(), 2);
        assert!(flag.waiters.lock().expect("waiters").capacity() <= 4);
        flag.signal();
        assert_eq!(first_count.0.load(Ordering::Relaxed), 1);
        assert_eq!(second_count.0.load(Ordering::Relaxed), 1);
        assert!(
            Pin::new(&mut first)
                .poll(&mut Context::from_waker(&first_waker))
                .is_ready()
        );
        assert!(
            Pin::new(&mut second)
                .poll(&mut Context::from_waker(&second_waker))
                .is_ready()
        );
    }

    #[test]
    fn inbound_owner_waiter_drop_allows_waker_drop_to_signal() {
        struct SignalOnDrop(Arc<CancelFlag>);
        #[expect(
            clippy::manual_noop_waker,
            reason = "the custom destructor reenters cancellation; Waker::noop would remove the tested callback"
        )]
        impl Wake for SignalOnDrop {
            fn wake(self: Arc<Self>) {}
        }
        impl Drop for SignalOnDrop {
            fn drop(&mut self) {
                self.0.signal();
            }
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let flag = CancelFlag::new();
            let reentrant = Waker::from(Arc::new(SignalOnDrop(Arc::clone(&flag))));
            let mut abandoned = wait_cancel(Some(Arc::clone(&flag)));
            assert!(
                Pin::new(&mut abandoned)
                    .poll(&mut Context::from_waker(&reentrant))
                    .is_pending()
            );
            drop(reentrant);
            let count = Arc::new(WakeCount::default());
            let waker = Waker::from(Arc::clone(&count));
            let mut active = wait_cancel(Some(Arc::clone(&flag)));
            assert!(
                Pin::new(&mut active)
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            drop(abandoned);
            assert!(flag.is_cancelled());
            assert_eq!(count.0.load(Ordering::Relaxed), 1);
            assert!(
                Pin::new(&mut active)
                    .poll(&mut Context::from_waker(&waker))
                    .is_ready()
            );
            done_tx.send(()).expect("observer alive");
        });
        done_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("dropping a waiter failed to release its reentrant waker");
        worker.join().expect("waiter drop worker panicked");
    }

    #[test]
    fn signal_wakes_every_registered_waiter() {
        let flag = CancelFlag::new();
        let mut waiters = Vec::new();
        for _ in 0..8 {
            let count = Arc::new(WakeCount::default());
            let waker = Waker::from(Arc::clone(&count));
            let mut waiting = wait_cancel(Some(Arc::clone(&flag)));
            assert!(
                Pin::new(&mut waiting)
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            waiters.push((waiting, count, waker));
        }
        std::thread::scope(|scope| {
            scope.spawn(|| flag.signal());
        });
        for (mut waiting, count, waker) in waiters {
            assert_eq!(count.0.load(Ordering::Relaxed), 1);
            assert!(
                Pin::new(&mut waiting)
                    .poll(&mut Context::from_waker(&waker))
                    .is_ready()
            );
        }
    }

    #[test]
    fn replacing_a_waker_allows_its_drop_to_signal_cancellation() {
        struct SignalOnDrop {
            flag: Arc<CancelFlag>,
            dropped: Arc<AtomicUsize>,
        }

        #[allow(
            clippy::manual_noop_waker,
            reason = "the regression exercises cancellation from the waker owner's destructor"
        )]
        impl Wake for SignalOnDrop {
            fn wake(self: Arc<Self>) {}
        }

        impl Drop for SignalOnDrop {
            fn drop(&mut self) {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.flag.signal();
            }
        }

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let flag = CancelFlag::new();
            let dropped = Arc::new(AtomicUsize::new(0));
            let previous = Waker::from(Arc::new(SignalOnDrop {
                flag: Arc::clone(&flag),
                dropped: Arc::clone(&dropped),
            }));
            let mut waiting = wait_cancel(Some(Arc::clone(&flag)));
            assert!(
                Pin::new(&mut waiting)
                    .poll(&mut Context::from_waker(&previous))
                    .is_pending()
            );
            // Leave the registry as the last owner, so replacement runs Drop.
            drop(previous);
            let count = Arc::new(WakeCount::default());
            let replacement = Waker::from(Arc::clone(&count));
            assert!(
                Pin::new(&mut waiting)
                    .poll(&mut Context::from_waker(&replacement))
                    .is_ready()
            );
            assert_eq!(dropped.load(Ordering::Relaxed), 1);
            assert_eq!(count.0.load(Ordering::Relaxed), 1);
            assert!(flag.is_cancelled());
            done_tx.send(()).expect("test observer remains alive");
        });
        // A reentrant lock deadlock fails this test without hanging libtest.
        done_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("waker replacement deadlocked while signaling cancellation");
        worker.join().expect("waker replacement worker panicked");
    }

    #[test]
    fn registration_racing_signal_is_ready_or_woken_for_every_waiter() {
        for round in 0..512 {
            let flag = CancelFlag::new();
            let gate = Arc::new(Barrier::new(2));
            let waiters = std::thread::scope(|scope| {
                let gate_ref = &gate;
                let flag_ref = &flag;
                scope.spawn(move || {
                    gate_ref.wait();
                    if round % 2 == 0 {
                        std::thread::yield_now();
                    }
                    flag_ref.signal();
                });
                let mut waiters = Vec::new();
                gate.wait();
                for _ in 0..8 {
                    let count = Arc::new(WakeCount::default());
                    let waker = Waker::from(Arc::clone(&count));
                    let mut waiting = wait_cancel(Some(Arc::clone(&flag)));
                    let pending = Pin::new(&mut waiting)
                        .poll(&mut Context::from_waker(&waker))
                        .is_pending();
                    waiters.push((waiting, count, waker, pending));
                }
                waiters
            });
            for (mut waiting, count, waker, pending) in waiters {
                if pending {
                    assert!(
                        count.0.load(Ordering::Relaxed) >= 1,
                        "registered waiter was not woken in round {round}"
                    );
                }
                assert!(
                    Pin::new(&mut waiting)
                        .poll(&mut Context::from_waker(&waker))
                        .is_ready()
                );
            }
        }
    }

    #[test]
    fn last_owner_is_reused_and_not_cancelled() {
        let first = CancelFlag::new();
        let ptr = Arc::as_ptr(&first);
        drop(CancelOnDrop::new(first));
        let second = CancelFlag::new();
        assert!(!second.is_cancelled());
        assert_eq!(second.state.load(std::sync::atomic::Ordering::Acquire), 0);
        assert!(std::ptr::eq(Arc::as_ptr(&second), ptr));
    }

    #[test]
    fn drop_still_signals_when_another_clone_is_alive() {
        let flag = CancelFlag::new();
        let watch = Arc::clone(&flag);
        drop(CancelOnDrop::new(flag));
        assert!(watch.is_cancelled());
    }
}

#[cfg(test)]
#[path = "sv09_cancel_tests.rs"]
mod sv09_cancel_tests;

#[cfg(test)]
#[path = "sv09_timeout_tests.rs"]
mod sv09_timeout_tests;

#[cfg(test)]
#[path = "terminal_send_tests.rs"]
mod terminal_send_tests;
