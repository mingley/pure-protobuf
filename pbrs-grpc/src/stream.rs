//! Message streams: [`Streaming`] to read, [`StreamSender`] to write.
//!
//! Both halves are used on both sides of an RPC. A client-streaming call
//! hands you a [`StreamSender`] for requests; a server-streaming handler
//! returns a [`Streaming`] of responses. The pair is created with
//! [`Streaming::channel`]. An existing producer can use [`Streaming::from_stream`].

use crate::codec::CodecMessage;
use crate::limits::MessageLimits;
use crate::metadata::Metadata;
use crate::status::Status;
use crate::telemetry::CancellationReason;
use futures_core::Stream;
use futures_core::stream::FusedStream;
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::sync::{mpsc, watch};

/// A message and its per-message compression flag.
///
/// On receive, this records the flag that arrived on the wire. On send,
/// [`StreamSender::send_framed`] requests compression within the stream's
/// advertised encoding.
#[derive(Clone, Debug)]
pub struct Framed<T> {
    /// The protobuf message.
    pub message: T,
    /// Whether this message used compression or requests it on send.
    pub compressed: bool,
}

impl<T> Framed<T> {
    /// A frame with the Compressed-Flag clear.
    ///
    #[must_use]
    pub fn new(message: T) -> Self {
        Self {
            message,
            compressed: false,
        }
    }

    /// A frame with the Compressed-Flag set.
    ///
    #[must_use]
    pub fn compressed(message: T) -> Self {
        Self {
            message,
            compressed: true,
        }
    }

    /// Discard the flag.
    ///
    #[must_use]
    pub fn into_inner(self) -> T {
        self.message
    }
}

/// An outbound stream failure with its origin preserved until the upload loop
/// handles it. Only a direct call to the sender's fail API is attributed;
/// errors yielded by external streams or by the wire have no such attribution.
#[derive(Debug)]
pub(crate) enum ItemError {
    SenderFailure(Status),
    Other(Status),
}

impl ItemError {
    pub(crate) fn into_status(self) -> Status {
        match self {
            Self::SenderFailure(status) | Self::Other(status) => status,
        }
    }
}

// Keep provenance in the cold error allocation rather than adding a field to
// every successful item; enum layout remains compiler and type dependent.
pub(crate) type Item<T> = Result<Framed<T>, Box<ItemError>>;

/// Where a [`Streaming`] gets its messages.
enum Source<T> {
    /// Written by application code through a [`StreamSender`].
    Channel(mpsc::Receiver<Item<T>>),
    /// Decoded straight off an HTTP/2 stream, with no pump task in between.
    Wire(Box<WireInput<T>>),
    /// A stream polled in place. Keep its state out of the channel and wire variants.
    External(Box<External<T>>),
}

// The existing boxed reader also owns the connection and RPC. Application
// channels and external producers never need this state.
struct WireInput<T> {
    reader: crate::wire::WireStream<T>,
    load: crate::client::pool::AttemptLoad,
    lease: Option<crate::keepalive::Lease>,
    driver: Option<watch::Sender<bool>>,
    reset: Option<crate::rpc_cancel::RpcCancel>,
    cancel_log: Option<crate::rpc_cancel::UnaryCancelLog>,
    /// Ends a bidi request pump without marking clean EOF as cancellation.
    outbound_completion: Option<tokio::sync::oneshot::Sender<()>>,
    /// Remains occupied until drop even after the response ends.
    rpc_slot: Option<crate::client::call::RpcPermit>,
    channelz: Option<ChannelzStream>,
    /// Client calls and attempts end with their response stream.
    call: Option<crate::telemetry::CallGuard>,
    attempt: Option<Box<crate::telemetry::AttemptGuard>>,
}

struct External<T> {
    // A Send input need not be Sync, while Streaming has always been Sync
    // when T permits it. Exclusive polls use get_mut, so this preserves that
    // auto-trait without acquiring a lock on the outbound message path.
    #[allow(
        clippy::disallowed_types,
        reason = "Sync wrapper accessed only with get_mut; no lock or guard is created"
    )]
    stream: std::sync::Mutex<Pin<Box<dyn Stream<Item = Item<T>> + Send>>>,
    done: bool,
    max_batch: usize,
}

impl<T> External<T> {
    fn stream_mut(&mut self) -> Pin<&mut (dyn Stream<Item = Item<T>> + Send + 'static)> {
        self.stream
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
    }

    fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<Item<T>>> {
        if self.done {
            return Poll::Ready(None);
        }
        let result = self.stream_mut().poll_next(cx);
        if matches!(&result, Poll::Ready(None | Some(Err(_)))) {
            self.done = true;
        }
        result
    }

    fn poll_many(
        &mut self,
        cx: &mut Context<'_>,
        out: &mut Vec<Item<T>>,
        limit: usize,
    ) -> Poll<usize> {
        let before = out.len();
        let limit = limit.min(self.max_batch);
        if limit == 0 {
            return Poll::Ready(0);
        }
        // Replacing a receiver must retain its cooperative scheduling point:
        // an always-ready application stream may otherwise monopolize the
        // upload pump while a peer concurrently drains its send buffer.
        let budget = std::task::ready!(tokio::task::coop::poll_proceed(cx));
        while out.len() - before < limit {
            match self.poll_next(cx) {
                Poll::Ready(Some(item)) => {
                    let failed = item.is_err();
                    out.push(item);
                    if failed {
                        break;
                    }
                }
                Poll::Ready(None) => break,
                Poll::Pending if out.len() == before => return Poll::Pending,
                Poll::Pending => break,
            }
        }
        if out.len() != before {
            budget.made_progress();
        }
        Poll::Ready(out.len() - before)
    }
}

/// A sequence of decoded gRPC messages.
///
/// Reading is the only way to advance the stream. For a received stream that is
/// literal: the bytes are decoded on the reading task, so a handler that stops
/// reading stops releasing HTTP/2 capacity and the peer stalls at the window.
/// There is no pump task and no queue in between.
///
/// Pull with [`Self::message`], or as a `futures_core::Stream`
/// (`Item = Result<T, Status>`). Both paths are the same poll: there is no
/// extra buffer and no extra task.
///
/// After [`Self::message`] yields `Ok(None)` or `Err`, or
/// [`Stream::poll_next`] yields `None` or `Some(Err)`, the stream is terminated
/// (`futures_core::stream::FusedStream`): combinators that skip terminated
/// streams will not poll it again. A subsequent [`Self::message`] is `Ok(None)`
/// and a subsequent [`Stream::poll_next`] is `None`. Distinct from a
/// [`crate::Call`]: that future fuses after it resolves; this stream fuses
/// after end-of-stream or error.
///
/// A stream received from a [`crate::Channel`] holds the HTTP/2 driver, so
/// dropping the client after headers still lets you read to the end,
/// including over TLS, mTLS, Unix, and [`crate::Channel::from_io`].
/// If the deadline expires before the client accepts the final status,
/// [`Self::message`] returns [`crate::Code::DeadlineExceeded`]. A trailers-only
/// OK ends the response in the initial headers. Once accepted, the first
/// read still returns `Ok(None)` if the deadline has since passed. Read
/// custom metadata on [`crate::Response::metadata`] before taking the stream.
///
/// With [`crate::Channel::max_concurrent_rpcs`], the response stream holds a
/// slot until you drop it, even after `Ok(None)` or an error. Read any trailers
/// you need, then drop the stream before starting another RPC at the limit.
///
/// Dropping this `Streaming` before the end resets the HTTP/2 stream, even
/// if a bidi [`StreamSender`] is still held: that is how a client cancels a
/// streaming RPC after it already has headers. A server-side producer waiting
/// on [`crate::Request::cancelled`] or [`StreamSender::closed`] then wakes.
///
/// ```no_run
/// # use pbrs_grpc::{HelloReply, Status, Streaming};
/// # async fn demo(mut stream: Streaming<HelloReply>) -> Result<(), Status> {
/// while let Some(reply) = stream.message().await? {
///     println!("{}", reply.message());
/// }
/// let trailers = stream.trailers().await?;
/// drop(stream); // Release the channel's RPC slot.
/// # let _ = trailers;
/// # Ok(())
/// # }
/// ```
pub struct Streaming<T> {
    source: Source<T>,
    /// Set when [`Self::poll_framed`] yields end-of-stream or `Err`, so
    /// combinators that honour [`FusedStream`] skip further polls.
    terminated: bool,
}

/// Channelz socket-stream state for a received stream: which socket
/// to count messages on, and whether the stream end was recorded.
///
/// The entry is resolved at bind time. Each received message then
/// updates atomics directly instead of locking the registry map.
#[derive(Debug)]
struct ChannelzStream {
    entry: std::sync::Arc<crate::channelz::SocketEntry>,
    /// An explicit end (trailers or wire error) was recorded.
    ended: bool,
    /// A clean end-of-messages was observed through the polls.
    clean_end: bool,
    /// Count messages only; the owner records the stream end itself.
    /// Server inbound streams use this: the RPC terminal arms own the
    /// end, so the polls must not record it.
    count_only: bool,
}

impl<T> WireInput<T> {
    /// Polling for trailers discards unread messages without counting them.
    fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Result<Option<Framed<T>>, Status>> {
        // Reset runs on a background task. Check cancellation around the
        // decoder as well, including when it ran user code on buffered data.
        let cancelled = || {
            self.reset
                .as_ref()
                .is_some_and(crate::rpc_cancel::RpcCancel::is_cancelled)
        };
        let poll = if cancelled() {
            Poll::Ready(Err(self.reader.cancel_read()))
        } else {
            let poll = self.reader.poll_next(cx);
            if cancelled() {
                Poll::Ready(Err(self.reader.cancel_read()))
            } else {
                poll
            }
        };
        if let Poll::Ready(result @ (Ok(None) | Err(_))) = &poll {
            self.reader.account_terminal(result);
            self.load
                .finish(result.as_ref().map(|_| self.reader.trailers()));
            self.finish_telemetry(result.as_ref().err());
            self.cancel_log.take();
            self.outbound_completion.take();
            if result.is_ok() {
                // An observed clean end stays final after CallHandle cancellation.
                self.reset.take();
            }
        }
        poll
    }

    fn poll_message(&mut self, cx: &mut Context<'_>) -> Poll<Result<Option<Framed<T>>, Status>> {
        let poll = self.poll_next(cx);
        if let Some(state) = self.channelz.as_mut() {
            match &poll {
                Poll::Ready(Ok(Some(_))) => state.entry.add_messages(false, 1),
                Poll::Ready(Ok(None)) => state.clean_end = true,
                Poll::Ready(Err(_)) => self.channelz_end(false),
                Poll::Pending => {}
            }
        }
        poll
    }

    /// Report the attempt, then the call. The first outcome wins, and a
    /// stream dropped before its end reports a cancellation instead.
    fn finish_telemetry(&mut self, error: Option<&Status>) {
        let mut attempt = self.attempt.take();
        let mut call = self.call.take();
        if attempt.is_none() && call.is_none() {
            return;
        }
        if let Some(status) = error {
            let cancelled = self
                .reset
                .as_ref()
                .is_some_and(crate::rpc_cancel::RpcCancel::is_cancelled);
            let reason =
                if status.code() == crate::Code::DeadlineExceeded && !status.is_peer_error() {
                    Some(CancellationReason::DeadlineExceeded)
                } else {
                    cancelled.then_some(CancellationReason::CallerCancelled)
                };
            if let Some(reason) = reason {
                if let Some(attempt) = &mut attempt {
                    attempt.cancel(reason);
                }
                if let Some(call) = &mut call {
                    call.cancel(reason);
                }
            }
        }
        let ok = Status::ok();
        let status = error.unwrap_or(&ok);
        if let Some(mut attempt) = attempt {
            attempt.finish(status);
        }
        if let Some(mut call) = call {
            call.finish(status);
        }
    }

    fn channelz_end(&mut self, ok: bool) {
        if let Some(state) = self
            .channelz
            .as_mut()
            .filter(|state| !state.ended && !state.count_only)
        {
            state.ended = true;
            state.entry.add_stream_end(ok);
        }
    }
}

impl<T> Drop for WireInput<T> {
    fn drop(&mut self) {
        if let Some(reset) = self.reset.take() {
            if !self.reader.finished() {
                reset.signal();
            }
        }
        self.cancel_log.take();
        // Attempts end before the call that owns them.
        drop(self.attempt.take());
        drop(self.call.take());
        let clean = self.channelz.as_ref().is_some_and(|state| state.clean_end);
        self.channelz_end(clean);
    }
}

impl<T> Streaming<T> {
    fn new(source: Source<T>) -> Self {
        Self {
            source,
            terminated: false,
        }
    }

    /// Produce responses directly from an asynchronous [`Stream`].
    ///
    /// The RPC polls the source in bounded batches without a forwarding task
    /// or a channel. Returning `Pending` flushes ready replies. The first
    /// error ends the stream after earlier replies. Cancellation drops the
    /// source, so keep its polls short and avoid blocking in them.
    ///
    /// The server applies the same size limits and compression settings as
    /// for [`Self::channel`]. Use a channel for independent producers.
    ///
    /// ```
    /// use pbrs_grpc::{HelloReply, Streaming};
    ///
    /// let replies = (0..100).map(|i| {
    ///     let mut reply = HelloReply::new();
    ///     reply.set_message(format!("tick {i}"));
    ///     Ok(reply)
    /// });
    /// let stream = Streaming::from_stream(futures_util::stream::iter(replies));
    /// # drop(stream);
    /// ```
    #[must_use]
    pub fn from_stream<S>(stream: S) -> Self
    where
        S: Stream<Item = Result<T, Status>> + Send + 'static,
    {
        use futures_util::StreamExt;
        Self::from_items(
            stream.map(|item| {
                item.map(Framed::new)
                    .map_err(|s| Box::new(ItemError::Other(s)))
            }),
            crate::DEFAULT_STREAM_BUFFER,
        )
    }

    /// A stream of messages that are already in memory or cheap to compute.
    ///
    /// The iterator is polled as the client reads. Do not block in it.
    ///
    /// ```
    /// use pbrs_grpc::{HelloReply, Response, Streaming};
    ///
    /// let replies = ["one", "two"].map(|text| {
    ///     let mut reply = HelloReply::new();
    ///     reply.set_message(text);
    ///     reply
    /// });
    /// let response = Response::new(Streaming::from_messages(replies));
    /// ```
    #[must_use]
    pub fn from_messages<I>(messages: I) -> Self
    where
        T: 'static,
        I: IntoIterator<Item = T>,
        I::IntoIter: Send + 'static,
    {
        Self::from_stream(futures_util::stream::iter(messages.into_iter().map(Ok)))
    }

    pub(crate) fn from_input<S>(
        stream: S,
        limits: MessageLimits,
        compress: bool,
        buffer: usize,
    ) -> Self
    where
        T: CodecMessage,
        S: Stream<Item = Result<T, Status>> + Send + 'static,
    {
        use futures_util::StreamExt;
        let stream = stream.map(move |item| {
            item.and_then(|message| {
                if limits.max_encoding().is_some() {
                    limits.check_encode(message.encoded_len())?;
                }
                Ok(Framed {
                    message,
                    compressed: compress,
                })
            })
            .map_err(|s| Box::new(ItemError::Other(s)))
        });
        Self::from_items(stream, buffer)
    }

    fn from_items(stream: impl Stream<Item = Item<T>> + Send + 'static, buffer: usize) -> Self {
        #[allow(
            clippy::disallowed_types,
            reason = "Sync wrapper accessed only with get_mut; no lock or guard is created"
        )]
        let stream =
            std::sync::Mutex::new(Box::pin(stream) as Pin<Box<dyn Stream<Item = Item<T>> + Send>>);
        Self::new(Source::External(Box::new(External {
            stream,
            done: false,
            max_batch: buffer.max(1),
        })))
    }

    /// A connected [`StreamSender`] / [`Streaming`] pair holding `buffer`
    /// messages in flight. Capacity is clamped to 1 through
    /// [`tokio::sync::Semaphore::MAX_PERMITS`]. The queue grows on demand.
    ///
    /// For a small, ready batch, a server handler can queue every reply before
    /// returning the stream. **The whole batch must fit.** A send to a full
    /// channel waits for a reader, and the server starts reading only after the
    /// handler returns. Capacity counts messages, so limit their sizes too.
    ///
    /// ```
    /// use pbrs_grpc::{HelloReply, Response, Status, Streaming};
    ///
    /// # async fn handler() -> Result<Response<Streaming<HelloReply>>, Status> {
    /// const REPLIES: usize = 3;
    /// let (tx, stream) = Streaming::channel(REPLIES);
    /// for i in 1..=REPLIES {
    ///     let mut reply = HelloReply::new();
    ///     reply.set_message(format!("tick {i}"));
    ///     tx.send(reply).await?;
    /// }
    /// tx.close();
    /// Ok(Response::new(stream))
    /// # }
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Status> {
    /// #     let mut stream = handler().await?.into_inner();
    /// #     for i in 1..=3 {
    /// #         let reply = stream.message().await?.unwrap();
    /// #         assert_eq!(reply.message().to_str().unwrap(), format!("tick {i}"));
    /// #     }
    /// #     assert!(stream.message().await?.is_none());
    /// #     Ok(())
    /// # }
    /// ```
    ///
    /// For a larger batch, an unknown count, or replies that arrive over time,
    /// move the sender into a task and return the receiver immediately. Stop on
    /// [`StreamSender::send`] failure. While waiting on a timer or another source,
    /// select on [`StreamSender::closed`] or [`crate::Request::cancelled`] so a
    /// client reset can stop the producer before its next send.
    ///
    /// The server enforces [its encoding limit](crate::Server::max_encoding_message_size)
    /// when draining the queue. An oversized message ends the stream with
    /// [`ResourceExhausted`](crate::Code::ResourceExhausted) trailers.
    #[must_use]
    pub fn channel(buffer: usize) -> (StreamSender<T>, Self) {
        let (tx, rx) = mpsc::channel(crate::config::semaphore_limit(buffer.max(1)));
        (
            StreamSender {
                tx,
                limits: MessageLimits::unlimited(),
                compress: false,
                allow_compression: true,
            },
            Self::new(Source::Channel(rx)),
        )
    }

    /// An already-finished stream. Reading it yields `Ok(None)` at once.
    ///
    #[must_use]
    pub fn empty() -> Self {
        let (_, stream) = Self::channel(1);
        stream
    }

    pub(crate) fn from_wire(inner: crate::wire::WireStream<T>) -> Self {
        Self::new(Source::Wire(Box::new(WireInput {
            reader: inner,
            load: Default::default(),
            lease: None,
            driver: None,
            reset: None,
            cancel_log: None,
            outbound_completion: None,
            rpc_slot: None,
            channelz: None,
            call: None,
            attempt: None,
        })))
    }

    pub(crate) fn ended_in_headers(&self) -> bool {
        matches!(&self.source, Source::Wire(wire) if wire.reader.ended_in_headers())
    }

    pub(crate) fn bind_retry_throttle(
        &mut self,
        throttle: crate::service_config::CallRetryThrottle,
    ) {
        if let Source::Wire(wire) = &mut self.source {
            wire.reader.bind_retry_throttle(throttle);
        }
    }

    pub(crate) fn bind_cancel_log(
        mut self,
        cancel_log: Option<crate::rpc_cancel::UnaryCancelLog>,
    ) -> Self {
        if let Source::Wire(wire) = &mut self.source {
            if !wire.reader.finished() {
                wire.cancel_log = cancel_log;
            }
        }
        self
    }

    /// Report the end of the call and attempt when this stream ends.
    pub(crate) fn bind_telemetry(
        mut self,
        call: Option<crate::telemetry::CallGuard>,
        attempt: Option<crate::telemetry::AttemptGuard>,
    ) -> Self {
        if let Source::Wire(wire) = &mut self.source {
            if call.is_some() {
                wire.call = call;
            }
            if attempt.is_some() {
                wire.attempt = attempt.map(Box::new);
            }
            if wire.reader.ended_in_headers() {
                wire.finish_telemetry(None);
            }
        }
        self
    }

    pub(crate) fn with_outbound_completion(
        mut self,
        completion: tokio::sync::oneshot::Sender<()>,
    ) -> Self {
        if let Source::Wire(wire) = &mut self.source {
            wire.outbound_completion = Some(completion);
        }
        self
    }

    /// Keep the client HTTP/2 driver (and idle lease) alive while this stream
    /// is read, so dropping the [`crate::Channel`] after headers is safe.
    /// `reset` is the RPC cancel sender: drop before end-of-stream resets
    /// the call, even if a bidi [`StreamSender`] is still held.
    pub(crate) fn bind_conn(
        mut self,
        lease: Option<crate::keepalive::Lease>,
        driver: Option<watch::Sender<bool>>,
        reset: Option<crate::rpc_cancel::RpcCancel>,
        load: crate::client::pool::AttemptLoad,
    ) -> Self {
        if let Source::Wire(wire) = &mut self.source {
            wire.load = load;
            wire.lease = lease;
            wire.driver = driver;
            wire.reset = reset;
        }
        self
    }

    /// Occupy a [`crate::Channel::max_concurrent_rpcs`] slot until drop.
    pub(crate) fn bind_rpc_slot(
        mut self,
        rpc_slot: Option<crate::client::call::RpcPermit>,
    ) -> Self {
        if let Source::Wire(wire) = &mut self.source {
            wire.rpc_slot = rpc_slot;
        }
        self
    }

    /// Attribute received messages and the stream end to a client socket.
    pub(crate) fn bind_channelz_socket(self, socket: Option<crate::channelz::SocketId>) -> Self {
        self.with_channelz(socket, false)
    }

    /// The server records the stream end separately.
    pub(crate) fn bind_channelz_socket_count_only(
        self,
        socket: Option<crate::channelz::SocketId>,
    ) -> Self {
        self.with_channelz(socket, true)
    }

    fn with_channelz(
        mut self,
        socket: Option<crate::channelz::SocketId>,
        count_only: bool,
    ) -> Self {
        if let Source::Wire(wire) = &mut self.source {
            wire.channelz =
                socket
                    .and_then(crate::channelz::socket_entry)
                    .map(|entry| ChannelzStream {
                        entry,
                        ended: false,
                        clean_end: false,
                        count_only,
                    });
        }
        self
    }

    /// The next message, `Ok(None)` at end of stream, `Err` on status.
    ///
    pub async fn message(&mut self) -> Result<Option<T>, Status> {
        let frame = poll_fn(|cx| self.poll_framed(cx)).await?;
        Ok(frame.map(|frame| frame.message))
    }

    /// [`Self::message`] keeping the Compressed-Flag.
    ///
    pub async fn next_framed(&mut self) -> Result<Option<Framed<T>>, Status> {
        poll_fn(|cx| self.poll_framed(cx)).await
    }

    pub(crate) fn poll_framed(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<Option<Framed<T>>, Status>> {
        if self.terminated {
            return Poll::Ready(Ok(None));
        }
        let poll = match &mut self.source {
            Source::External(input) => input
                .poll_next(cx)
                .map(|item| item.transpose().map_err(|error| (*error).into_status())),
            Source::Channel(rx) => match rx.poll_recv(cx) {
                Poll::Pending => Poll::Pending,
                Poll::Ready(None) => Poll::Ready(Ok(None)),
                Poll::Ready(Some(Ok(framed))) => Poll::Ready(Ok(Some(framed))),
                Poll::Ready(Some(Err(error))) => Poll::Ready(Err((*error).into_status())),
            },
            Source::Wire(wire) => wire.poll_message(cx),
        };
        if matches!(&poll, Poll::Ready(Ok(None) | Err(_))) {
            self.terminated = true;
        }
        poll
    }

    /// Collect the whole stream. Fails on the first error status.
    ///
    pub async fn collect(&mut self) -> Result<Vec<T>, Status> {
        let mut out = Vec::new();
        while let Some(msg) = self.message().await? {
            out.push(msg);
        }
        Ok(out)
    }

    /// Trailing metadata, after the stream has ended.
    ///
    /// On a received stream this waits for end-of-stream, discarding any
    /// unread messages, then returns the trailers that followed the last
    /// DATA frame. Call it before [`Self::message`] when you only need
    /// trailers. Once [`Self::message`] returns `Ok(None)` on a clean end or
    /// this method succeeds, the saved trailers remain available even after
    /// the deadline passes. Reading the last message alone does not establish
    /// a clean end. A non-OK trailing
    /// `grpc-status` is `Err`, with the custom trailers on
    /// [`Status::metadata`](crate::Status::metadata) and
    /// `grpc-status-details-bin` on [`Status::error_details`](crate::Status::error_details)
    /// when the peer sent one. Unary and client-streaming calls use
    /// [`crate::Response::trailers`].
    ///
    /// If the server ends the response in its initial headers with OK,
    /// read custom metadata from [`crate::Response::metadata`] before
    /// taking the stream. This method returns empty metadata in that case.
    /// When trailers arrive separately, their `-bin` values stay out of
    /// the initial headers, including over TLS, mTLS, Unix, and
    /// [`crate::Channel::from_io`].
    ///
    /// Streams made with [`Self::channel`] or [`Self::from_stream`] return empty
    /// metadata without consuming remaining messages.
    pub async fn trailers(&mut self) -> Result<Metadata, Status> {
        let Source::Wire(wire) = &mut self.source else {
            return Ok(Metadata::new());
        };
        let result = loop {
            match poll_fn(|cx| wire.poll_next(cx)).await {
                Ok(Some(_)) => {}
                Ok(None) => break Ok(wire.reader.trailers().clone()),
                Err(status) => break Err(status),
            }
        };
        self.terminated = true;
        wire.channelz_end(result.is_ok());
        result
    }

    /// Wait for at least one message, then take up to `limit` in total.
    ///
    /// This is what lets the wire layer batch: a burst of small messages
    /// becomes one write instead of one per message. Returns the number taken,
    /// or zero at end of stream.
    pub(crate) fn recv_many(
        &mut self,
        out: &mut Vec<Item<T>>,
        limit: usize,
    ) -> impl Future<Output = usize> {
        poll_fn(move |cx| match &mut self.source {
            Source::External(input) => input.poll_many(cx, out, limit),
            Source::Channel(rx) => rx.poll_recv_many(cx, out, limit),
            // Relayed responses must observe the same terminal status and
            // cancellation as an application polling the wire stream.
            Source::Wire(_) if limit == 0 => Poll::Ready(0),
            Source::Wire(_) => self.poll_framed(cx).map(|next| match next.transpose() {
                None => 0,
                Some(item) => {
                    out.push(item.map_err(|status| Box::new(ItemError::Other(status))));
                    1
                }
            }),
        })
    }

    /// Drain a closed in-memory channel. `None` when this stream is wire-backed
    /// or the sender is still alive, so the caller must keep the async pump.
    pub(crate) fn drain_closed_channel(&mut self) -> Option<Vec<Item<T>>> {
        let Source::Channel(rx) = &mut self.source else {
            return None;
        };
        if !rx.is_closed() {
            return None;
        }
        // Reserve for queued items only. The length is a hint, never a
        // receive limit, so both paths below can still grow the buffer.
        let mut out = Vec::with_capacity(rx.len());
        // One locked pop of everything already queued. `try_recv` locks once
        // per message. If the task budget is spent, fall back to that path so
        // a `Pending` poll cannot leave messages in the channel.
        let mut cx = Context::from_waker(std::task::Waker::noop());
        if rx
            .poll_recv_many(&mut cx, &mut out, usize::MAX)
            .is_pending()
        {
            while let Ok(item) = rx.try_recv() {
                out.push(item);
            }
        }
        Some(out)
    }

    /// Whether the producer is gone, so a scheduling yield cannot refill the queue.
    ///
    /// A wire-backed stream has no separate producer task.
    pub(crate) fn producer_finished(&self) -> bool {
        match &self.source {
            Source::Channel(rx) => rx.is_closed(),
            Source::Wire(_) | Source::External(_) => true,
        }
    }

    /// No sender, queued item or outstanding permit can contribute more
    /// input. Application and wire streams must report EOF by polling.
    pub(crate) fn channel_drained(&self) -> bool {
        matches!(&self.source, Source::Channel(rx) if rx.is_closed() && rx.capacity() == rx.max_capacity())
    }

    /// Number of direct responses allowed between cooperative polls. Channel
    /// and wire sources always use their regular receive operations.
    pub(crate) fn direct_response_limit(&self) -> usize {
        match &self.source {
            Source::External(input) => input.max_batch,
            _ => 0,
        }
    }

    /// The hint only sizes a bounded output buffer.
    pub(crate) fn direct_response_hint(&mut self, remaining: usize) -> usize {
        match &mut self.source {
            Source::External(input) if !input.done => {
                input.stream_mut().size_hint().0.min(remaining)
            }
            _ => 0,
        }
    }

    /// Continue the current cooperative pull, stopping at the first stall.
    pub(crate) async fn try_direct_response(&mut self) -> Option<Item<T>> {
        let Source::External(input) = &mut self.source else {
            return None;
        };
        poll_fn(|cx| {
            Poll::Ready(match input.poll_next(cx) {
                Poll::Ready(item) => item,
                Poll::Pending => None,
            })
        })
        .await
    }

    /// Reserve only the number of messages this source can supply in a burst.
    /// The buffer can grow if a channel refills concurrently.
    pub(crate) fn initial_batch_capacity(&self, burst: usize) -> usize {
        match &self.source {
            Source::Channel(rx) => rx.max_capacity().min(burst),
            Source::External(input) => input.max_batch.min(burst),
            Source::Wire(_) => 1.min(burst),
        }
    }

    /// Take up to `limit` already-queued messages without waiting.
    ///
    /// Used to top up a batch without blocking. A wire-backed stream has
    /// nothing available for free, so it yields nothing.
    pub(crate) fn try_recv_many(&mut self, out: &mut Vec<Item<T>>, limit: usize) -> usize {
        if limit == 0 {
            return 0;
        }
        let Source::Channel(rx) = &mut self.source else {
            return 0;
        };
        if rx.is_empty() {
            return 0;
        }
        let mut noop_cx = Context::from_waker(std::task::Waker::noop());
        if let Poll::Ready(n) = rx.poll_recv_many(&mut noop_cx, out, limit) {
            return n;
        }
        // Unlike recv_many, try_recv releases each permit immediately. A
        // producer can refill a short queue during this drain. Grow empty,
        // preallocated scratch to one burst only if a refill arrives.
        let sized_batch =
            out.is_empty() && out.capacity() != 0 && limit <= crate::wire::OutBatch::BURST;
        let mut taken = 0;
        while taken < limit {
            match rx.try_recv() {
                Ok(item) => {
                    if sized_batch && taken == out.capacity() {
                        out.reserve_exact(limit - taken);
                    }
                    out.push(item);
                    taken += 1;
                }
                Err(_) => break,
            }
        }
        taken
    }
}

impl<T> std::fmt::Debug for Streaming<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (source, wire) = match &self.source {
            Source::Channel(_) => ("channel", None),
            Source::Wire(wire) => ("wire", Some(wire)),
            Source::External(_) => ("external", None),
        };
        f.debug_struct("Streaming")
            .field("source", &source)
            .field("busy", &wire.is_some_and(|input| input.lease.is_some()))
            .field("driver", &wire.is_some_and(|input| input.driver.is_some()))
            .field("reset", &wire.is_some_and(|input| input.reset.is_some()))
            .field(
                "rpc_slot",
                &wire.is_some_and(|input| input.rpc_slot.is_some()),
            )
            .field("terminated", &self.terminated)
            .finish_non_exhaustive()
    }
}

impl<T> Stream for Streaming<T> {
    type Item = Result<T, Status>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.get_mut().poll_framed(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(None)) => Poll::Ready(None),
            Poll::Ready(Ok(Some(framed))) => Poll::Ready(Some(Ok(framed.message))),
            Poll::Ready(Err(status)) => Poll::Ready(Some(Err(status))),
        }
    }
}

impl<T> FusedStream for Streaming<T> {
    fn is_terminated(&self) -> bool {
        self.terminated
    }
}

/// The write half of a message stream.
///
/// Clones share the queue and have separate compression preferences.
/// Dropping the last sender closes the stream cleanly. [`Self::close`]
/// consumes one handle and [`Self::fail`] queues an error.
///
/// An RPC can only compress messages when its headers advertise a
/// `grpc-encoding`. Enable it on the [request](crate::Request::set_compress)
/// before opening an upload, or on the [response](crate::Response::set_compress)
/// before returning a stream. The server selects an encoding the client
/// accepts. Without an advertised encoding, messages stay uncompressed.
pub struct StreamSender<T> {
    tx: mpsc::Sender<Item<T>>,
    limits: MessageLimits,
    compress: bool,
    allow_compression: bool,
}

impl<T> Clone for StreamSender<T> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            limits: self.limits,
            compress: self.compress,
            allow_compression: self.allow_compression,
        }
    }
}

impl<T> StreamSender<T> {
    pub(crate) fn for_upload(mut self, limits: MessageLimits, advertised: bool) -> Self {
        self.limits = limits;
        self.compress = advertised;
        self.allow_compression = advertised;
        self
    }

    /// Whether this handle requests compression for [`Self::send`].
    ///
    /// An upload inherits the request setting after channel defaults and
    /// client interceptors run. Server response compression can also come
    /// from [`crate::Server::send_compressed`].
    #[must_use]
    pub fn compress(&self) -> bool {
        self.compress
    }

    /// Change this handle's preference for future [`Self::send`] calls.
    ///
    /// Queued messages, other handles and the stream's advertised
    /// encoding are unaffected.
    pub fn set_compress(&mut self, compress: bool) {
        self.compress = compress;
    }

    /// Queue one message, waiting if the buffer is full.
    ///
    /// `Ok(())` means the queue accepted the message. Encoding and transmission
    /// can still fail. Use the call or response stream to check the RPC outcome.
    ///
    /// If the queue closes while a write is waiting, that write returns
    /// [`crate::Code::Cancelled`]. A client response decoder can cause
    /// this by rejecting a reply.
    ///
    /// Exceeding the outbound cap returns [`crate::Code::ResourceExhausted`]
    /// and also ends a server response stream with that status.
    #[inline]
    pub fn send(&self, message: T) -> impl Future<Output = Result<(), Status>>
    where
        T: CodecMessage,
    {
        self.send_framed(Framed {
            message,
            compressed: self.compress,
        })
    }

    /// Request compression for one message, regardless of [`Self::compress`].
    ///
    /// The stream must already advertise an encoding to use compression.
    #[inline]
    pub fn send_compressed(&self, message: T) -> impl Future<Output = Result<(), Status>>
    where
        T: CodecMessage,
    {
        self.send_framed(Framed::compressed(message))
    }

    /// Queue a message with an explicit compression preference.
    ///
    /// On a response stream, the server default also applies to ordinary
    /// messages. For mixed replies, see [`crate::Response::set_compress`].
    ///
    /// An oversize message fails this send with [`crate::Code::ResourceExhausted`]
    /// and, on a server response producer, ends the stream with that status
    /// so a handler that ignores the error cannot ship OK trailers.
    pub fn send_framed(&self, mut item: Framed<T>) -> impl Future<Output = Result<(), Status>>
    where
        T: CodecMessage,
    {
        // Upload headers are fixed at call creation. Retries and the first
        // write must see the same compression flag.
        item.compressed &= self.allow_compression;
        async move {
            // Skip the length walk when no cap is set. The drain needs
            // the encoded length again when it writes the frame.
            let error = if self.limits.max_encoding().is_some() {
                self.limits.check_encode(item.message.encoded_len()).err()
            } else {
                None
            };
            let permit = self.tx.reserve().await;
            if let Some(status) = error {
                if let Ok(permit) = permit {
                    permit.send(Err(Box::new(ItemError::Other(status.clone()))));
                }
                return Err(status);
            }
            permit.map_err(|_| Status::cancelled())?.send(Ok(item));
            Ok(())
        }
    }

    /// Send every message of `messages`, then half-close this handle.
    ///
    /// This is the short form of an upload from a stream. Stopping early means
    /// the peer finished the RPC first, so await the call for its status:
    ///
    /// ```
    /// use pbrs_grpc::{GreeterClient, HelloRequest, Request, Status};
    ///
    /// # async fn demo(client: GreeterClient) -> Result<(), Status> {
    /// let names = ["Ada", "Grace"].map(|name| {
    ///     let mut request = HelloRequest::new();
    ///     request.set_name(name);
    ///     request
    /// });
    /// let (upload, call) = client.client_hello(Request::new(()));
    /// upload.send_all(futures_util::stream::iter(names)).await.ok();
    /// let reply = call.await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// For a bidirectional call, spawn this and read the replies meanwhile.
    pub async fn send_all<S>(self, messages: S) -> Result<(), Status>
    where
        T: CodecMessage,
        S: Stream<Item = T>,
    {
        let mut messages = std::pin::pin!(messages);
        loop {
            let next = tokio::select! {
                biased;
                // Do not wait for a slow source once the peer is gone.
                () = self.closed() => return Err(Status::cancelled()),
                next = poll_fn(|cx| messages.as_mut().poll_next(cx)) => next,
            };
            match next {
                Some(message) => self.send(message).await?,
                None => return Ok(()),
            }
        }
    }

    /// End the stream with an error status instead of a clean half-close.
    ///
    /// On a **server response** producer, trailing metadata and
    /// `grpc-status-details-bin` (see [`crate::Status::with_error_details`])
    /// both ship after any messages already sent, the same as a handler
    /// `Err`.
    /// [`crate::Status::from_error_details`] is the typed bag after this StreamSender fail on a server response producer; those trailers ship after any messages already sent.
    ///
    /// On a **client request** sender, this queues a failure. The peer can
    /// finish the response before the writer reaches it. Await the call or
    /// keep reading the response to learn which result won.
    ///
    /// If the writer reaches the failure first, it resets the HTTP/2 stream
    /// with CANCEL. A client-streaming call or a bidi call still waiting for
    /// headers returns `status`. After bidi headers, [`Streaming::message`]
    /// can still deliver an in-progress reply before the reset surfaces as
    /// [`crate::Code::Cancelled`]. Use [`crate::CallHandle::cancel`] to
    /// request cancellation directly.
    pub async fn fail(self, status: Status) {
        self.tx
            .send(Err(Box::new(ItemError::SenderFailure(status))))
            .await
            .ok();
    }

    /// Half-close this handle. Equivalent to dropping it.
    ///
    /// The peer sees end-of-stream and may answer `OK` (an empty
    /// client-stream is a successful empty aggregate) once every clone is
    /// gone. If this sender was cloned, other clones keep the stream open.
    /// To abort, keep a handle and cancel the [`crate::Call`].
    pub fn close(self) {
        drop(self.tx);
    }

    /// Whether the reader has gone away, so further sends would fail.
    ///
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    /// Resolves when the reader has gone away.
    ///
    /// Same condition as [`Self::is_closed`], as a future. A producer that
    /// waits on something else (a status map, a timer) should select on this
    /// so it does not sit after the client has cancelled or dropped the stream.
    pub async fn closed(&self) {
        self.tx.closed().await;
    }
}

impl<T> std::fmt::Debug for StreamSender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamSender")
            .field("closed", &self.tx.is_closed())
            .field("limits", &self.limits)
            .field("compress", &self.compress)
            .finish()
    }
}

#[cfg(test)]
mod tests;
