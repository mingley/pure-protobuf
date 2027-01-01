//! RPC transport adapters for the embedded HTTP/2 engine.
//!
//! Outbound DATA can hold one buffer or a pair of shared buffers. The
//! engine applies the peer's frame size and flow-control limits to both.

use crate::bdp;
use crate::config::Http2Settings;
use bytes::{Buf, Bytes, buf::Chain};
use http::{HeaderMap, Request, Response};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(test)]
mod deadline_response_tests;

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "transport buffer regression tests"
)]
mod bounded_send_tests {
    use super::{DataBuf, SendStream};
    use bytes::Bytes;

    #[tokio::test]
    async fn small_writes_fit_the_buffer_without_polling_and_return_unsent_ownership() {
        let (io, _peer) = tokio::io::duplex(1024);
        let mut builder = crate::h2_backend::client::Builder::new();
        builder.max_send_buffer_size(7);
        let (mut requests, _unpolled_driver) = builder
            .handshake::<_, Bytes>(io)
            .await
            .expect("client preface");
        let request = http::Request::builder()
            .uri("http://localhost/bounded")
            .body(())
            .expect("headers");
        let (_response, mut send) = requests.send_request(request, false).expect("stream");
        assert!(
            send.try_send_data(Bytes::from_static(b"1234"), false)
                .unwrap()
                .is_ok()
        );
        let unsent = Bytes::from_static(b"5678");
        let original = unsent.as_ptr();
        let returned = send
            .try_send_data(unsent, false)
            .expect_err("buffer has only three bytes left");
        assert_eq!(
            returned.as_ptr(),
            original,
            "full buffer returns the original allocation"
        );
        assert_eq!(returned.as_ref(), b"5678");
        assert!(
            send.try_send_data(returned.slice(..3), false)
                .unwrap()
                .is_ok()
        );
        assert!(send.try_send_data(Bytes::from_static(b"8"), false).is_err());
        // Empty END_STREAM needs no buffer space; a protocol failure remains
        // distinct from a full buffer on the next write.
        assert!(send.try_send_data(Bytes::new(), true).unwrap().is_ok());
        assert!(send.try_send_data(Bytes::new(), false).unwrap().is_err());
    }

    #[tokio::test]
    async fn ready_sender_keeps_adaptive_window_on_a_reused_connection() {
        use crate::transport::SendRequest as _;
        use std::future::poll_fn;
        use std::task::Poll;
        use std::time::Duration;

        let timeout = Duration::from_secs(3);
        tokio::time::timeout(timeout, async {
            let (client, peer) = tokio::io::duplex(16 * 1024);
            let mut builder = super::ClientBuilder::new();
            builder.inner.initial_window_size(1024);
            builder.adaptive = Some(crate::bdp::Config::new(1024, 4096, None, timeout));
            let (pool, driver) = builder.handshake(client).await.unwrap();
            let task = tokio::spawn(driver);
            let mut peer = h2::server::handshake(peer).await.unwrap();

            let mut sender = pool.clone().ready().await.unwrap();
            let request = http::Request::builder()
                .uri("http://localhost/adaptive")
                .body(())
                .unwrap();
            let (response, _send) = sender.send_request_when_ready(request, true).await.unwrap();
            let (_, mut respond) = peer.accept().await.unwrap().unwrap();
            let mut send = respond
                .send_response(http::Response::new(()), false)
                .unwrap();
            send.send_data(Bytes::from(vec![0; 1024]), false).unwrap();
            send.reserve_capacity(4096);

            let receive = async {
                let mut body = response.await.unwrap().into_body();
                let chunk = poll_fn(|cx| body.poll_data_released(cx))
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(chunk.len(), 1024);
                body
            };
            // A normal WINDOW_UPDATE restores only 1 KiB. The independent
            // peer sees 2 KiB only if the BDP probe grows the stream window.
            let grown = poll_fn(|cx| {
                assert!(peer.poll_accept(cx).is_pending());
                if send.capacity() > 1024 {
                    Poll::Ready(send.capacity())
                } else {
                    Poll::Pending
                }
            });
            let (_body, capacity) = tokio::join!(receive, grown);
            assert_eq!(capacity, 2048);
            task.abort();
        })
        .await
        .expect("peer never observed the adaptive stream window");
    }

    #[tokio::test]
    async fn paired_data_respects_peer_limits_and_partial_writes() {
        use std::time::Duration;

        eprintln!(
            "native DATA buffer: {} bytes, prior Bytes: {} bytes",
            std::mem::size_of::<DataBuf>(),
            std::mem::size_of::<Bytes>(),
        );
        const LARGE: usize = 64 * 1024;
        const PREFIX: &[u8] = b"protobuf prefix";
        const DEFAULT_LIMIT: u32 = 128 * 1024;
        const REDUCED_FRAME: u32 = 16 * 1024;
        const REDUCED_WINDOW: u32 = 8 * 1024;
        for (window, max_frame) in [
            (DEFAULT_LIMIT, DEFAULT_LIMIT),
            (REDUCED_WINDOW, DEFAULT_LIMIT),
            (DEFAULT_LIMIT, REDUCED_FRAME),
        ] {
            let (client_io, server_io) = tokio::io::duplex(113);
            let server = tokio::spawn(async move {
                let mut builder = h2::server::Builder::new();
                builder
                    .initial_connection_window_size(256 * 1024)
                    .initial_window_size(window)
                    .max_frame_size(max_frame);
                let mut connection = builder.handshake::<_, Bytes>(server_io).await.unwrap();
                let (_, mut warmup) = connection.accept().await.unwrap().unwrap();
                warmup.send_response(http::Response::new(()), true).unwrap();
                let (request, mut respond) = connection.accept().await.unwrap().unwrap();
                let reader = tokio::spawn(async move {
                    let mut body = request.into_body();
                    let mut wire = Vec::new();
                    let mut sizes = Vec::new();
                    while let Some(chunk) = body.data().await {
                        let chunk = chunk.unwrap();
                        body.flow_control().release_capacity(chunk.len()).unwrap();
                        wire.extend_from_slice(&chunk);
                        sizes.push(chunk.len());
                    }
                    respond
                        .send_response(http::Response::new(()), true)
                        .unwrap();
                    (wire, sizes)
                });
                while connection.accept().await.is_some() {}
                reader.await.unwrap()
            });
            let (requests, connection) = crate::h2_backend::client::Builder::new()
                .handshake::<_, DataBuf>(client_io)
                .await
                .unwrap();
            let client = tokio::spawn(connection);
            let mut requests = requests.ready().await.unwrap();
            let request = || {
                http::Request::builder()
                    .uri("http://localhost/paired-data")
                    .body(())
                    .unwrap()
            };
            let (warmup, _) = requests.send_request(request(), true).unwrap();
            warmup.await.unwrap();
            let (response, send) = requests.send_request(request(), false).unwrap();
            SendStream(send)
                .try_send_pair(
                    Bytes::from_static(PREFIX),
                    Bytes::from(vec![0xb3; LARGE]),
                    true,
                )
                .unwrap()
                .unwrap();
            tokio::time::timeout(Duration::from_secs(3), response)
                .await
                .unwrap()
                .unwrap();
            drop(requests);
            client.abort();
            let (wire, sizes) = tokio::time::timeout(Duration::from_secs(3), server)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(wire.len(), PREFIX.len() + LARGE);
            assert!(wire.starts_with(PREFIX));
            assert!(wire.iter().skip(PREFIX.len()).all(|byte| *byte == 0xb3));
            if window == DEFAULT_LIMIT && max_frame == DEFAULT_LIMIT {
                assert_eq!(sizes, [wire.len()]);
            } else {
                assert!(sizes.len() > 1);
                assert!(sizes.iter().all(|&n| n <= window.min(max_frame) as usize));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Error
// ---------------------------------------------------------------------------

/// Transport error. Forwards `h2::Error` exactly: message, kind probes, and
/// `std::error::Error` cause chain.
pub(crate) struct Error(crate::h2_backend::Error);

impl Error {
    /// The reset reason carried by this error, if any.
    pub(crate) fn reason(&self) -> Option<Reason> {
        self.0.reason().map(Reason)
    }

    /// True when the error wraps an underlying I/O failure.
    pub(crate) fn is_io(&self) -> bool {
        self.0.is_io()
    }

    /// True when the connection failed before this stream sent any frame.
    pub(crate) fn is_unsent(&self) -> bool {
        self.0.is_unsent()
    }

    /// True when the error reports a GOAWAY frame.
    pub(crate) fn is_go_away(&self) -> bool {
        self.0.is_go_away()
    }

    /// True when the error reports a stream reset.
    pub(crate) fn is_reset(&self) -> bool {
        self.0.is_reset()
    }

    /// True when the error came from a frame received from the peer.
    pub(crate) fn is_remote(&self) -> bool {
        self.0.is_remote()
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.0.source()
    }
}

impl From<crate::h2_backend::Error> for Error {
    fn from(err: crate::h2_backend::Error) -> Self {
        Self(err)
    }
}

impl From<Reason> for Error {
    fn from(reason: Reason) -> Self {
        Self(crate::h2_backend::Error::from(reason.0))
    }
}

// ---------------------------------------------------------------------------
// Reason
// ---------------------------------------------------------------------------

/// HTTP/2 error code (RST_STREAM / GOAWAY). Same code points as `h2::Reason`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reason(crate::h2_backend::Reason);

#[allow(
    dead_code,
    reason = "complete RFC 9113 code space; the crate sends only CANCEL, INTERNAL_ERROR, and REFUSED_STREAM today"
)]
impl Reason {
    pub(crate) const NO_ERROR: Reason = Reason(crate::h2_backend::Reason::NO_ERROR);
    pub(crate) const PROTOCOL_ERROR: Reason = Reason(crate::h2_backend::Reason::PROTOCOL_ERROR);
    pub(crate) const INTERNAL_ERROR: Reason = Reason(crate::h2_backend::Reason::INTERNAL_ERROR);
    pub(crate) const FLOW_CONTROL_ERROR: Reason =
        Reason(crate::h2_backend::Reason::FLOW_CONTROL_ERROR);
    pub(crate) const SETTINGS_TIMEOUT: Reason = Reason(crate::h2_backend::Reason::SETTINGS_TIMEOUT);
    pub(crate) const STREAM_CLOSED: Reason = Reason(crate::h2_backend::Reason::STREAM_CLOSED);
    pub(crate) const FRAME_SIZE_ERROR: Reason = Reason(crate::h2_backend::Reason::FRAME_SIZE_ERROR);
    pub(crate) const REFUSED_STREAM: Reason = Reason(crate::h2_backend::Reason::REFUSED_STREAM);
    pub(crate) const CANCEL: Reason = Reason(crate::h2_backend::Reason::CANCEL);
    pub(crate) const COMPRESSION_ERROR: Reason =
        Reason(crate::h2_backend::Reason::COMPRESSION_ERROR);
    pub(crate) const CONNECT_ERROR: Reason = Reason(crate::h2_backend::Reason::CONNECT_ERROR);
    pub(crate) const ENHANCE_YOUR_CALM: Reason =
        Reason(crate::h2_backend::Reason::ENHANCE_YOUR_CALM);
    pub(crate) const INADEQUATE_SECURITY: Reason =
        Reason(crate::h2_backend::Reason::INADEQUATE_SECURITY);
    pub(crate) const HTTP_1_1_REQUIRED: Reason =
        Reason(crate::h2_backend::Reason::HTTP_1_1_REQUIRED);
}

impl fmt::Debug for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl From<u32> for Reason {
    fn from(code: u32) -> Self {
        Self(crate::h2_backend::Reason::from(code))
    }
}

impl From<Reason> for u32 {
    fn from(reason: Reason) -> u32 {
        u32::from(reason.0)
    }
}

// ---------------------------------------------------------------------------
// SendStream
// ---------------------------------------------------------------------------

/// Outbound half of one stream.
pub(crate) struct SendStream(crate::h2_backend::SendStream<DataBuf>);

enum DataBuf {
    Single(Bytes),
    Pair(Box<Chain<Bytes, Bytes>>),
}

impl fmt::Debug for DataBuf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataBuf")
            .field("remaining", &self.remaining())
            .finish()
    }
}

impl Buf for DataBuf {
    fn remaining(&self) -> usize {
        match self {
            Self::Single(bytes) => bytes.remaining(),
            Self::Pair(pair) => pair.remaining(),
        }
    }

    fn chunk(&self) -> &[u8] {
        match self {
            Self::Single(bytes) => bytes.chunk(),
            Self::Pair(pair) => pair.chunk(),
        }
    }

    fn advance(&mut self, count: usize) {
        match self {
            Self::Single(bytes) => bytes.advance(count),
            Self::Pair(pair) => pair.advance(count),
        }
    }

    fn chunks_vectored<'a>(&'a self, dst: &mut [std::io::IoSlice<'a>]) -> usize {
        match self {
            Self::Single(bytes) => bytes.chunks_vectored(dst),
            Self::Pair(pair) => pair.chunks_vectored(dst),
        }
    }
}

impl SendStream {
    pub(crate) fn poll_reset_cause(&mut self, cx: &mut Context<'_>) -> Poll<Error> {
        self.0.poll_reset_cause(cx).map(Error)
    }

    pub(crate) fn tcp_peer(&self) -> Option<std::net::SocketAddr> {
        self.0.tcp_peer()
    }

    pub(crate) fn capacity_and_limit(&self) -> (usize, usize) {
        self.0.capacity_and_limit()
    }

    /// Wait until the local queue can take `want` more bytes without passing
    /// `limit`, or is empty.
    pub(crate) fn poll_room(
        &mut self,
        cx: &Context<'_>,
        want: usize,
        limit: usize,
    ) -> Poll<Option<Result<(), Error>>> {
        self.0.poll_room(cx, want, limit).map_err(Error)
    }

    #[expect(
        clippy::unreachable,
        reason = "the backend returns the same DATA variant on refusal"
    )]
    pub(crate) fn try_send_pair(
        &mut self,
        prefix: Bytes,
        payload: Bytes,
        end_of_stream: bool,
    ) -> Result<Result<(), Error>, (Bytes, Bytes)> {
        let pair = DataBuf::Pair(Box::new(prefix.chain(payload)));
        match self.0.try_send_data(pair, end_of_stream) {
            Ok(result) => Ok(result.map_err(Error)),
            Err(DataBuf::Pair(pair)) => Err(pair.into_inner()),
            Err(DataBuf::Single(_)) => unreachable!("rejected DATA returned its original buffer"),
        }
    }

    /// The connection's reusable output buffers.
    pub(crate) fn spares(&self) -> std::sync::Arc<crate::wire::spares::Spares> {
        self.0.spares()
    }

    /// Queue a prefix and payload even if they exceed the send buffer.
    pub(crate) fn send_pair(
        &mut self,
        prefix: Bytes,
        payload: Bytes,
        end_of_stream: bool,
    ) -> Result<(), Error> {
        let pair = DataBuf::Pair(Box::new(prefix.chain(payload)));
        self.0.send_data(pair, end_of_stream).map_err(Error)
    }
}

impl fmt::Debug for SendStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendStream").finish_non_exhaustive()
    }
}

impl super::SendStream for SendStream {
    #[cfg(test)]
    fn capacity(&self) -> usize {
        self.0.capacity()
    }

    #[cfg(test)]
    fn reserve_capacity(&mut self, capacity: usize) {
        self.0.reserve_capacity(capacity);
    }

    #[cfg(test)]
    fn poll_capacity(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<usize, Error>>> {
        self.0.poll_capacity(cx).map_err(Error)
    }

    fn send_data(&mut self, data: Bytes, end_of_stream: bool) -> Result<(), Error> {
        self.0
            .send_data(DataBuf::Single(data), end_of_stream)
            .map_err(Error)
    }

    #[expect(
        clippy::unreachable,
        reason = "the backend returns the same DATA variant on refusal"
    )]
    fn try_send_data(
        &mut self,
        data: Bytes,
        end_of_stream: bool,
    ) -> Result<Result<(), Error>, Bytes> {
        self.0
            .try_send_data(DataBuf::Single(data), end_of_stream)
            .map(|result| result.map_err(Error))
            .map_err(|data| match data {
                DataBuf::Single(bytes) => bytes,
                DataBuf::Pair(_) => unreachable!("rejected DATA returned its original buffer"),
            })
    }

    fn send_trailers(&mut self, trailers: HeaderMap) -> Result<(), Error> {
        self.0.send_trailers(trailers).map_err(Error)
    }

    fn send_reset(&mut self, reason: Reason) {
        self.0.send_reset(reason.0);
    }

    #[cfg(any(test, feature = "tower"))]
    fn poll_reset(&mut self, cx: &mut Context<'_>) -> Poll<Result<Reason, Error>> {
        self.0.poll_reset(cx).map_ok(Reason).map_err(Error)
    }

    fn poll_send_drained(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        self.0.poll_send_drained(cx).map_err(Error)
    }
}

// ---------------------------------------------------------------------------
// RecvStream
// ---------------------------------------------------------------------------

/// Inbound half of one stream.
pub(crate) struct RecvStream {
    inner: crate::h2_backend::RecvStream,
    recorder: bdp::Recorder,
}

impl RecvStream {
    pub(crate) fn tcp_peer(&self) -> Option<std::net::SocketAddr> {
        self.inner.tcp_peer()
    }

    fn new(inner: crate::h2_backend::RecvStream, recorder: bdp::Recorder) -> Self {
        Self { inner, recorder }
    }

    /// Next DATA chunk, with its receive window returned in the same lock.
    pub(crate) fn poll_data_released(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Bytes, Error>>> {
        self.inner
            .poll_data_released(cx)
            .map_ok(|bytes| {
                self.recorder.record_data(bytes.len());
                bytes
            })
            .map_err(Error)
    }

    /// Next DATA chunk plus queued follow-on chunks, releasing their combined
    /// receive window in one lock.
    pub(crate) fn poll_data_batch_released(
        &mut self,
        cx: &mut Context<'_>,
        rest: &mut std::collections::VecDeque<Bytes>,
    ) -> Poll<Option<Result<Bytes, Error>>> {
        self.inner
            .poll_data_batch_released(cx, rest)
            .map_ok(|(bytes, total)| {
                self.recorder.record_data(total);
                bytes
            })
            .map_err(Error)
    }
}

impl fmt::Debug for RecvStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.inner, f)
    }
}

impl super::RecvStream for RecvStream {
    fn poll_trailers(&mut self, cx: &mut Context<'_>) -> Poll<Result<Option<HeaderMap>, Error>> {
        self.inner.poll_trailers(cx).map_err(Error)
    }

    fn trailers(&mut self) -> impl Future<Output = Result<Option<HeaderMap>, Error>> {
        let fut = self.inner.trailers();
        async move { fut.await.map_err(Error) }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

// ---------------------------------------------------------------------------
// Client: SendRequest, ReadySendRequest, ResponseFuture, Connection, Builder
// ---------------------------------------------------------------------------

/// Client handle that opens outbound streams. Cheap to clone.
#[derive(Clone)]
pub(crate) struct SendRequest {
    inner: crate::h2_backend::client::SendRequest<DataBuf>,
    recorder: bdp::Recorder,
}

impl SendRequest {
    pub(crate) fn set_tcp_peer(&self, peer: std::net::SocketAddr) {
        self.inner.set_tcp_peer(peer);
    }

    fn new(inner: crate::h2_backend::client::SendRequest<DataBuf>) -> Self {
        Self {
            inner,
            recorder: bdp::Recorder::disabled(),
        }
    }

    fn set_recorder(&mut self, recorder: bdp::Recorder) {
        self.recorder = recorder;
    }

    /// Same readiness check as [`super::SendRequest::ready`], without building
    /// the ready future. `Pending` leaves `self` usable for a later poll.
    pub(crate) fn poll_ready(
        &mut self,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), crate::transport::Error>> {
        self.inner.poll_ready(cx).map_err(Error)
    }
}

impl fmt::Debug for SendRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.inner, f)
    }
}

impl super::SendRequest for SendRequest {
    fn ready(self) -> ReadySendRequest {
        ReadySendRequest {
            inner: self.inner.ready(),
            recorder: self.recorder,
        }
    }

    fn send_request(
        &mut self,
        request: Request<()>,
        end_of_stream: bool,
    ) -> Result<(ResponseFuture, SendStream), Error> {
        self.inner
            .send_request(request, end_of_stream)
            .map(|(rsp, send)| {
                (
                    ResponseFuture {
                        inner: rsp,
                        recorder: self.recorder.clone(),
                    },
                    SendStream(send),
                )
            })
            .map_err(Error)
    }

    fn current_max_send_streams(&self) -> usize {
        self.inner.current_max_send_streams()
    }

    fn send_request_when_ready(
        &mut self,
        request: Request<()>,
        end_of_stream: bool,
    ) -> Admission<'_> {
        Admission {
            inner: self.inner.send_request_when_ready(request, end_of_stream),
            recorder: self.recorder.clone(),
        }
    }

    fn send_stock_when_ready<'a>(
        &'a mut self,
        post: crate::wire::headers::StandardPost<'a>,
    ) -> Admission<'a> {
        Admission {
            inner: self.inner.send_stock_when_ready(post),
            recorder: self.recorder.clone(),
        }
    }
}

/// Owned request headers awaiting authoritative connection-wide admission.
pub(crate) struct Admission<'a> {
    inner: crate::h2_backend::client::SendRequestWhenReady<'a, DataBuf>,
    recorder: bdp::Recorder,
}

impl Admission<'_> {
    /// See [`crate::h2_backend::client::SendRequestWhenReady::queue_ahead`].
    pub(crate) fn queue_ahead(&mut self) {
        self.inner.queue_ahead();
    }

    /// Refresh headers outside the backend stream lock, before each poll.
    pub(crate) fn request_mut(&mut self) -> Option<&mut Request<()>> {
        self.inner.request_mut()
    }
}

impl fmt::Debug for Admission<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Admission").finish_non_exhaustive()
    }
}

impl Future for Admission<'_> {
    type Output = Result<(ResponseFuture, SendStream), Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let (response, send) =
            std::task::ready!(Pin::new(&mut this.inner).poll(cx)).map_err(Error)?;
        let recorder = std::mem::take(&mut this.recorder);
        Poll::Ready(Ok((
            ResponseFuture {
                inner: response,
                recorder,
            },
            SendStream(send),
        )))
    }
}

/// Future that resolves to a ready [`SendRequest`].
pub(crate) struct ReadySendRequest {
    inner: crate::h2_backend::client::ReadySendRequest<DataBuf>,
    recorder: bdp::Recorder,
}

impl fmt::Debug for ReadySendRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadySendRequest").finish_non_exhaustive()
    }
}

impl Future for ReadySendRequest {
    type Output = Result<SendRequest, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let inner = std::task::ready!(Pin::new(&mut self.inner).poll(cx)).map_err(Error)?;
        Poll::Ready(Ok(SendRequest {
            inner,
            recorder: std::mem::take(&mut self.recorder),
        }))
    }
}

/// Future that resolves to the response headers of one request.
pub(crate) struct ResponseFuture {
    inner: crate::h2_backend::client::ResponseFuture,
    recorder: bdp::Recorder,
}

impl ResponseFuture {
    /// Where the driver takes this stream's upload while no other is open.
    pub(crate) fn lone_upload_slot(&self) -> Option<&super::hosted::UploadSlot> {
        self.inner.lone_upload_slot()
    }
}

impl fmt::Debug for ResponseFuture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponseFuture").finish_non_exhaustive()
    }
}

impl Future for ResponseFuture {
    type Output = Result<Response<RecvStream>, Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let response = std::task::ready!(Pin::new(&mut self.inner).poll(cx)).map_err(Error)?;
        let recorder = std::mem::take(&mut self.recorder);
        Poll::Ready(Ok(response.map(|recv| RecvStream::new(recv, recorder))))
    }
}

#[derive(Debug)]
struct KeepaliveFeedback {
    interval: crate::keepalive::ClientInterval,
    used: std::time::Duration,
}

impl crate::h2_backend::client::GoAwayObserver for KeepaliveFeedback {
    fn received(&self, reason: crate::h2_backend::Reason, debug_data: &[u8]) {
        if reason == crate::h2_backend::Reason::ENHANCE_YOUR_CALM && debug_data == b"too_many_pings"
        {
            self.interval.back_off(self.used);
        }
    }
}

#[test]
fn keepalive_feedback_is_exact_and_relative_to_the_reporting_connection() {
    use crate::h2_backend::Reason as H2Reason;
    use crate::h2_backend::client::GoAwayObserver as _;
    use crate::keepalive::ClientInterval;
    use std::time::Duration;

    let initial = Duration::from_secs(30);
    let channel = ClientInterval::new(initial);
    let other = ClientInterval::new(initial);
    let connection = || KeepaliveFeedback {
        interval: channel.clone(),
        used: channel.current(),
    };
    let first = connection();
    let sibling = connection();
    let calm = H2Reason::ENHANCE_YOUR_CALM;
    first.received(H2Reason::NO_ERROR, b"too_many_pings");
    first.received(calm, b"too_many_data_frames");
    first.received(calm, b"too_many_pings\0");
    assert_eq!(channel.current(), initial);
    first.received(calm, b"too_many_pings");
    sibling.received(calm, b"too_many_pings");
    assert_eq!(channel.current(), initial * 2);
    connection().received(calm, b"too_many_pings");
    first.received(calm, b"too_many_pings");
    assert_eq!(channel.current(), initial * 4);
    assert_eq!(other.current(), initial);

    let huge = ClientInterval::new(Duration::from_secs(u64::MAX));
    huge.back_off(huge.current());
    assert_eq!(huge.current(), Duration::MAX);
}

/// Client connection driver: polled until the connection closes.
pub(crate) struct ClientConnection<IO> {
    inner: crate::h2_backend::client::Connection<IO, DataBuf>,
    ping: Option<bdp::Driver>,
    timed_out: bool,
}

impl<IO> ClientConnection<IO> {
    fn new(inner: crate::h2_backend::client::Connection<IO, DataBuf>) -> Self {
        Self {
            inner,
            ping: None,
            timed_out: false,
        }
    }

    /// Why the connection ended, in the words of A94. The first reason that
    /// was seen counts.
    pub(crate) fn end_reason(&self, error: Option<Error>) -> std::borrow::Cow<'static, str>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        use std::io::ErrorKind;
        if let Some(reason) = self.inner.peer_go_away() {
            // The peer chooses the code, and this becomes a metric label.
            const LAST: u32 = 13;
            return if u32::from(reason) <= LAST {
                format!("GOAWAY {reason:?}").into()
            } else {
                "GOAWAY UNKNOWN".into()
            };
        }
        if self.timed_out {
            return "connection timed out".into();
        }
        let kind = error.as_ref().and_then(|error| error.0.get_io());
        match kind.map(std::io::Error::kind) {
            Some(ErrorKind::ConnectionReset) => "connection reset",
            Some(ErrorKind::TimedOut) => "connection timed out",
            Some(ErrorKind::ConnectionAborted) => "connection aborted",
            Some(_) => "socket error",
            None if self.inner.closed_unused() => "subchannel shutdown",
            None => "unknown",
        }
        .into()
    }

    pub(crate) fn observe_keepalive(
        &mut self,
        interval: crate::keepalive::ClientInterval,
        used: std::time::Duration,
    ) where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        self.inner
            .observe_go_away(KeepaliveFeedback { interval, used });
    }

    pub(crate) fn set_keepalive_activity(
        &mut self,
        activity: Option<std::sync::Arc<crate::keepalive::Busy>>,
    ) {
        if let Some(driver) = &mut self.ping {
            driver.set_keepalive_activity(activity);
        }
    }

    fn install_ping_driver(&mut self, driver: bdp::Driver) {
        self.ping = Some(driver);
    }
}

impl<IO> fmt::Debug for ClientConnection<IO> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientConnection").finish_non_exhaustive()
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> Future for ClientConnection<IO> {
    type Output = Result<(), Error>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        if let Some(driver) = &mut self.ping {
            match driver.poll(cx) {
                Poll::Ready(Ok(bdp::Event::SizeUpdate(window))) => {
                    if let Err(error) = self.inner.set_initial_window_size(window) {
                        return Poll::Ready(Err(Error(error)));
                    }
                }
                Poll::Ready(Ok(bdp::Event::KeepAliveTimedOut)) => {
                    self.timed_out = true;
                    return Poll::Ready(Ok(()));
                }
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Pending => {}
            }
        }
        Pin::new(&mut self.inner).poll(cx).map_err(Error)
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> super::hosted::HostConnection for ClientConnection<IO> {
    fn upload_slot(&self) -> &super::hosted::UploadSlot {
        self.inner.upload_slot()
    }

    fn open_streams(&self) -> usize {
        self.inner.num_send_streams()
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> super::ClientConnection for ClientConnection<IO> {
    fn ping_pong(&mut self) -> Option<PingPong> {
        if self.ping.is_some() {
            None
        } else {
            self.inner.ping_pong().map(PingPong)
        }
    }
}

// The two embedded builders have distinct concrete types. Apply every
// shared setting here so a new limit reaches both sides of the connection.
macro_rules! configure_http2 {
    ($builder:expr, $settings:expr) => {{
        let settings = $settings;
        let adaptive = settings.adaptive_flow_control();
        let (stream_window, connection_window) = match adaptive {
            Some(config) => (config.initial_window(), config.connection_window()),
            None => (
                settings.initial_stream_window_size,
                settings.initial_connection_window_size,
            ),
        };
        $builder
            .initial_window_size(stream_window)
            .initial_connection_window_size(connection_window)
            .max_frame_size(settings.max_frame_size)
            .max_concurrent_streams(settings.max_concurrent_streams)
            .max_send_buffer_size(settings.max_send_buffer_size)
            .max_header_list_size(settings.max_header_list_size)
            .header_table_size(settings.header_table_size)
            .data_frame_budget(settings.data_budget())
            .max_pending_accept_reset_streams(settings.pending_accept_resets())
            .max_local_error_reset_streams(Some(settings.max_local_error_reset_streams))
            .max_concurrent_reset_streams(settings.max_concurrent_reset_streams)
            .reset_stream_duration(settings.reset_stream_duration);
        adaptive
    }};
}

/// Builder for client connections.
pub(crate) struct ClientBuilder {
    inner: crate::h2_backend::client::Builder,
    adaptive: Option<bdp::Config>,
}

impl ClientBuilder {
    #[cfg(test)]
    pub(crate) fn default_small_data_reserve_enabled(&self) -> bool {
        self.inner.default_small_data_reserve_enabled()
    }
}

impl fmt::Debug for ClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientBuilder").finish_non_exhaustive()
    }
}

impl ClientBuilder {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self {
            inner: crate::h2_backend::client::Builder::new(),
            adaptive: None,
        }
    }

    pub(crate) fn configured(settings: &Http2Settings, small_data_reserve: bool) -> Self {
        let mut inner = crate::h2_backend::client::Builder::new();
        let adaptive = configure_http2!(inner, settings);
        // Disable server push for gRPC. Start at zero streams until
        // finish_h2 has observed the peer's initial SETTINGS.
        inner.enable_push(false).initial_max_send_streams(0);
        inner.default_small_data_reserve(small_data_reserve);
        Self { inner, adaptive }
    }

    pub(crate) fn handshake<IO>(
        self,
        io: IO,
    ) -> impl Future<Output = Result<(SendRequest, ClientConnection<IO>), Error>>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        // The handshake takes ownership of the stream. Box the initial
        // capture so a suspended future holds only one full TLS stream.
        let builder = self.inner;
        let adaptive = self.adaptive;
        let io = Box::new(io);
        async move {
            let (inner_send, inner_conn) =
                builder.handshake::<IO, DataBuf>(*io).await.map_err(Error)?;
            let mut send = SendRequest::new(inner_send);
            let mut conn = ClientConnection::new(inner_conn);
            if let Some(config) = adaptive {
                if let Some(ping_pong) = conn.inner.ping_pong().map(PingPong) {
                    let (recorder, driver) = bdp::Driver::new(ping_pong, config);
                    send.set_recorder(recorder);
                    conn.install_ping_driver(driver);
                }
            }
            Ok((send, conn))
        }
    }
}

// ---------------------------------------------------------------------------
// Server: SendResponse, Connection, Builder
// ---------------------------------------------------------------------------

/// Server handle that answers one accepted stream.
pub(crate) struct SendResponse(crate::h2_backend::server::SendResponse<DataBuf>);

/// Service-owned response capability for peer reset and finite deadlines.
#[derive(Debug)]
pub(crate) struct DeadlineResponse(crate::h2_backend::server::DeadlineResponse<DataBuf>);

pub(crate) use crate::h2_backend::server::DeadlineEnding;

impl DeadlineResponse {
    pub(crate) fn poll_reset_cause(&mut self, cx: &mut Context<'_>) -> Poll<Error> {
        self.0.poll_reset_cause(cx).map(Error)
    }

    pub(crate) fn finish(
        &mut self,
        response: Response<()>,
        trailers: HeaderMap,
        ending_data: Option<Bytes>,
        post_header: DeadlineEnding,
    ) -> Result<bool, Error> {
        self.0
            .finish(
                response,
                trailers,
                ending_data.map(DataBuf::Single),
                post_header,
            )
            .map_err(Error)
    }
}

impl SendResponse {
    pub(crate) fn deadline_response(&self) -> Option<DeadlineResponse> {
        self.0.deadline_response().map(DeadlineResponse)
    }
}

impl fmt::Debug for SendResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendResponse").finish_non_exhaustive()
    }
}

impl super::SendResponse for SendResponse {
    fn send_response(
        &mut self,
        response: Response<()>,
        end_of_stream: bool,
    ) -> Result<SendStream, Error> {
        self.0
            .send_response(response, end_of_stream)
            .map(SendStream)
            .map_err(Error)
    }

    fn send_stock_response(&mut self, end_of_stream: bool) -> Result<SendStream, Error> {
        self.0
            .send_stock_response(end_of_stream)
            .map(SendStream)
            .map_err(Error)
    }

    fn send_reset(&mut self, reason: Reason) {
        self.0.send_reset(reason.0);
    }

    fn poll_reset(&mut self, cx: &mut Context<'_>) -> Poll<Result<Reason, Error>> {
        self.0.poll_reset(cx).map_ok(Reason).map_err(Error)
    }
}

/// Server connection driver: accepts streams until the connection closes.
pub(crate) struct ServerConnection<IO> {
    inner: crate::h2_backend::server::Connection<IO, DataBuf>,
    recorder: bdp::Recorder,
    ping: Option<bdp::Driver>,
    ping_timed_out: bool,
}

impl<IO> ServerConnection<IO> {
    fn new(inner: crate::h2_backend::server::Connection<IO, DataBuf>) -> Self {
        Self {
            inner,
            recorder: bdp::Recorder::disabled(),
            ping: None,
            ping_timed_out: false,
        }
    }

    fn install_ping_driver(&mut self, recorder: bdp::Recorder, driver: bdp::Driver) {
        self.recorder = recorder;
        self.ping = Some(driver);
    }

    fn poll_ping(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        let Some(driver) = &mut self.ping else {
            return Poll::Pending;
        };
        match driver.poll(cx) {
            Poll::Ready(Ok(bdp::Event::SizeUpdate(window))) => {
                match self.inner.set_initial_window_size(window) {
                    Ok(()) => Poll::Ready(Ok(())),
                    Err(error) => Poll::Ready(Err(Error(error))),
                }
            }
            Poll::Ready(Ok(bdp::Event::KeepAliveTimedOut)) => {
                self.ping_timed_out = true;
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<IO> fmt::Debug for ServerConnection<IO> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerConnection").finish_non_exhaustive()
    }
}

impl<IO: AsyncRead + AsyncWrite + Unpin> super::ServerConnection for ServerConnection<IO> {
    /// The accept loop stores the stream in a side slot. Inlining lets that
    /// slot be the return destination instead of a second copy of the head.
    #[inline(always)]
    fn poll_accept(
        &mut self,
        cx: &mut Context<'_>,
        queued_first: bool,
    ) -> Poll<Option<Result<super::Accepted, Error>>> {
        // Adaptive window and keepalive are off unless a driver was installed.
        // The timed-out flag is only set from that driver.
        if self.ping.is_some() {
            if self.ping_timed_out {
                return Poll::Ready(None);
            }
            if let Poll::Ready(Err(error)) = self.poll_ping(cx) {
                return Poll::Ready(Some(Err(error)));
            }
        }
        // One map, inside `poll_accept_with`. Mapping the finished request
        // here copied the head a second time.
        match self.inner.poll_accept_with(cx, queued_first, |flow| {
            RecvStream::new(
                crate::h2_backend::RecvStream::new(flow),
                self.recorder.clone(),
            )
        }) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Ready(Some(Ok((request, respond, info)))) => {
                Poll::Ready(Some(Ok((request, SendResponse(respond), info))))
            }
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(Error(error)))),
        }
    }

    fn ping_pong(&mut self) -> Option<PingPong> {
        if self.ping.is_some() {
            None
        } else {
            self.inner.ping_pong().map(PingPong)
        }
    }

    fn graceful_shutdown(&mut self) {
        self.inner.graceful_shutdown();
    }
}

/// Builder for server connections.
pub(crate) struct ServerBuilder {
    inner: crate::h2_backend::server::Builder,
    adaptive: Option<bdp::Config>,
    pings: Option<crate::h2_backend::PingPolicy>,
}

impl fmt::Debug for ServerBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerBuilder").finish_non_exhaustive()
    }
}

impl ServerBuilder {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self {
            inner: crate::h2_backend::server::Builder::new(),
            adaptive: None,
            pings: None,
        }
    }

    pub(crate) fn configured(settings: &Http2Settings) -> Self {
        let mut inner = crate::h2_backend::server::Builder::new();
        let adaptive = configure_http2!(inner, settings);
        Self {
            inner,
            adaptive,
            pings: None,
        }
    }

    /// Close connections whose peer sends PINGs more often than `policy`
    /// permits.
    pub(crate) fn enforce_pings(mut self, policy: crate::h2_backend::PingPolicy) -> Self {
        self.pings = Some(policy);
        self
    }

    pub(crate) fn handshake<IO>(
        self,
        io: IO,
    ) -> impl Future<Output = Result<ServerConnection<IO>, Error>>
    where
        IO: AsyncRead + AsyncWrite + Unpin,
    {
        // The handshake takes ownership of the stream. Box the initial
        // capture so a suspended future holds only one full TLS stream.
        let builder = self.inner;
        let adaptive = self.adaptive;
        let pings = self.pings;
        let io = Box::new(io);
        async move {
            let mut inner = builder.handshake::<IO, DataBuf>(*io).await.map_err(Error)?;
            inner.gather_output();
            if let Some(policy) = pings {
                inner.enforce_pings(policy);
            }
            let mut conn = ServerConnection::new(inner);
            if let Some(config) = adaptive {
                if let Some(ping_pong) = conn.inner.ping_pong().map(PingPong) {
                    let (recorder, driver) = bdp::Driver::new(ping_pong, config);
                    conn.install_ping_driver(recorder, driver);
                }
            }
            Ok(conn)
        }
    }
}

// ---------------------------------------------------------------------------
// Ping / Pong / PingPong
// ---------------------------------------------------------------------------

/// Keepalive ping handle for one connection.
pub(crate) struct PingPong(crate::h2_backend::PingPong);

impl fmt::Debug for PingPong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl super::PingPong for PingPong {
    fn ping(&mut self, ping: Ping) -> impl Future<Output = Result<Pong, Error>> {
        let fut = self.0.ping(ping.0);
        async move { fut.await.map(Pong).map_err(Error) }
    }
}

impl PingPong {
    /// Whether the peer sent DATA after it answered the last PING.
    pub(crate) fn data_since_pong(&self) -> bool {
        self.0.data_since_pong()
    }

    pub(crate) fn send_ping(&mut self, ping: Ping) -> Result<(), Error> {
        self.0.send_ping(ping.0).map_err(Error)
    }

    pub(crate) fn poll_pong(&mut self, cx: &mut Context<'_>) -> Poll<Result<Pong, Error>> {
        self.0.poll_pong(cx).map_ok(Pong).map_err(Error)
    }
}

/// Outbound PING frame. Payload is always empty (`opaque`), as in h2.
pub(crate) struct Ping(crate::h2_backend::Ping);

impl fmt::Debug for Ping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl Ping {
    pub(crate) fn opaque() -> Self {
        Self(crate::h2_backend::Ping::opaque())
    }
}

/// Acknowledgement of a [`Ping`].
pub(crate) struct Pong(crate::h2_backend::Pong);

impl fmt::Debug for Pong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

#[cfg(all(test, feature = "tonic"))]
mod embedding_status_oracles {
    use super::{Error, Reason};
    use crate::{Code, Status};
    use std::error::Error as _;

    #[test]
    fn registry_and_private_bare_reason_paths_retain_distinct_tonic_mappings() {
        let cases = [
            (0, tonic::Code::Internal),
            (1, tonic::Code::Internal),
            (2, tonic::Code::Internal),
            (3, tonic::Code::Internal),
            (4, tonic::Code::Internal),
            (5, tonic::Code::Unknown),
            (6, tonic::Code::Unknown),
            (7, tonic::Code::Unavailable),
            (8, tonic::Code::Cancelled),
            (9, tonic::Code::Internal),
            (10, tonic::Code::Internal),
            (11, tonic::Code::ResourceExhausted),
            (12, tonic::Code::PermissionDenied),
            (13, tonic::Code::Unknown),
            (u32::MAX, tonic::Code::Unknown),
        ];
        for (number, expected) in cases {
            let registry: ::h2::Error = ::h2::Reason::from(number).into();
            let registry_display = registry.to_string();
            let registry_status = tonic::Status::from_error(Box::new(registry));
            assert_eq!(registry_status.code(), expected, "registry reason {number}");
            assert_eq!(
                registry_status.message(),
                format!("h2 protocol error: {registry_display}")
            );

            let seam: Error = Reason::from(number).into();
            assert_eq!(seam.to_string(), registry_display);
            assert!(seam.source().is_none());
            assert_eq!(seam.reason().map(u32::from), Some(number));
            assert!(!seam.is_reset() && !seam.is_go_away() && !seam.is_io());
            let seam_status = tonic::Status::from_error(Box::new(seam));
            assert_eq!(
                seam_status.code(),
                tonic::Code::Unknown,
                "seam reason {number}"
            );
            assert_eq!(seam_status.message(), registry_display);
            assert!(seam_status.details().is_empty());
            assert!(seam_status.metadata().is_empty());

            let before = Status::from_h2_pre_headers(Reason::from(number));
            let after = Status::from_h2_post_dispatch(Reason::from(number));
            assert_eq!(before.code(), Code::Unavailable);
            assert_eq!(after.code(), Code::Unavailable);
            assert_eq!(before.message(), registry_display);
            assert_eq!(after.message(), registry_display);
            assert_eq!(before.is_transparent_retryable(), number == 7);
            assert_eq!(after.is_transparent_retryable(), number == 7);
            assert!(before.source().is_some());
            assert!(after.source().is_some());
        }
    }

    fn io_error() -> Error {
        crate::h2_backend::Error::from_io(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "embedding IO oracle",
        ))
        .into()
    }

    #[test]
    fn private_io_path_retains_cause_display_and_native_retry_phase() {
        let error = io_error();
        assert!(error.is_io());
        assert!(!error.is_reset() && !error.is_go_away());
        assert!(error.reason().is_none());
        assert!(error.source().is_none());
        let status = tonic::Status::from_error(Box::new(error));
        assert_eq!(status.code(), tonic::Code::Unknown);
        assert_eq!(status.message(), "embedding IO oracle");

        let before = Status::from_h2_pre_headers(io_error());
        let after = Status::from_h2_post_dispatch(io_error());
        let sending = Status::from_h2_send(io_error());
        for status in [&before, &after, &sending] {
            assert_eq!(status.code(), Code::Unavailable);
            assert_eq!(status.message(), "embedding IO oracle");
            assert_eq!(
                status.source().map(ToString::to_string).as_deref(),
                Some("embedding IO oracle")
            );
        }
        assert!(before.is_transparent_retryable());
        assert!(!after.is_transparent_retryable());
        assert!(!sending.is_transparent_retryable());
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "bounded independent-peer cancellation cause and normal-end controls"
)]
mod reset_cause_tests {
    use super::{DeadlineResponse, SendResponse};
    use crate::transport::{SendResponse as _, SendStream as _, ServerConnection as _};
    use bytes::Bytes;
    use std::future::{Future, poll_fn};
    use std::task::{Context, Waker};
    use std::time::Duration;

    async fn bounded<T>(future: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(3), future)
            .await
            .expect("reset cause peer watchdog")
    }

    struct Peer {
        response: h2::client::ResponseFuture,
        send: h2::SendStream<Bytes>,
        respond: SendResponse,
        capability: DeadlineResponse,
        server: tokio::task::JoinHandle<()>,
        client: tokio::task::JoinHandle<()>,
        _requests: h2::client::SendRequest<Bytes>,
    }

    impl Peer {
        async fn new() -> Self {
            let (client_io, server_io) = tokio::io::duplex(4096);
            let (accepted, receiver) = tokio::sync::oneshot::channel();
            let server = tokio::spawn(async move {
                let mut connection = super::ServerBuilder::new()
                    .handshake(server_io)
                    .await
                    .unwrap();
                let (_, respond) = connection.accept().await.unwrap().unwrap();
                accepted.send(respond).unwrap();
                while let Some(Ok(request)) = connection.accept().await {
                    drop(request);
                }
            });
            let (requests, connection) = bounded(h2::client::handshake(client_io)).await.unwrap();
            let client = tokio::spawn(async move {
                let _closed = connection.await;
            });
            let mut requests = bounded(requests.ready()).await.unwrap();
            let (response, send) = requests
                .send_request(
                    http::Request::builder()
                        .uri("http://local/reset-cause")
                        .body(())
                        .unwrap(),
                    true,
                )
                .unwrap();
            let respond = bounded(receiver).await.unwrap();
            let capability = respond.deadline_response().unwrap();
            Self {
                response,
                send,
                respond,
                capability,
                server,
                client,
                _requests: requests,
            }
        }
    }

    impl Drop for Peer {
        fn drop(&mut self) {
            self.client.abort();
            self.server.abort();
        }
    }

    #[tokio::test]
    async fn reset_capability_preserves_remote_local_and_transport_causes() {
        let mut remote = Peer::new().await;
        remote.send.send_reset(h2::Reason::CANCEL);
        let cause = bounded(poll_fn(|cx| remote.capability.poll_reset_cause(cx))).await;
        assert!(cause.is_reset() && cause.is_remote());
        assert_eq!(cause.reason(), Some(super::Reason::CANCEL));

        let mut local = Peer::new().await;
        local.respond.send_reset(super::Reason::CANCEL);
        let cause = bounded(poll_fn(|cx| local.capability.poll_reset_cause(cx))).await;
        assert!(cause.is_reset() && !cause.is_remote());
        assert_eq!(cause.reason(), Some(super::Reason::CANCEL));

        let mut disconnected = Peer::new().await;
        disconnected.client.abort();
        let cause = bounded(poll_fn(|cx| disconnected.capability.poll_reset_cause(cx))).await;
        assert!(
            cause.is_io(),
            "connection closure preserves its I/O cause: {cause:?}"
        );
        assert!(!cause.is_remote());
    }

    #[tokio::test]
    async fn pending_writer_preserves_local_reset_and_disconnect_causes() {
        for local_reset in [true, false] {
            let mut peer = Peer::new().await;
            let mut send = peer
                .respond
                .send_response(http::Response::new(()), false)
                .unwrap();
            if local_reset {
                send.send_reset(super::Reason::CANCEL);
            } else {
                peer.client.abort();
            }
            let cause = bounded(poll_fn(|cx| send.poll_reset_cause(cx))).await;
            assert!(!cause.is_remote());
            if local_reset {
                assert!(cause.is_reset());
                assert_eq!(cause.reason(), Some(super::Reason::CANCEL));
            } else {
                assert!(cause.is_io());
            }
        }
    }

    #[tokio::test]
    async fn drain_waits_for_credit_and_reports_a_peer_reset() {
        let mut peer = Peer::new().await;
        let mut send = peer
            .respond
            .send_response(http::Response::new(()), false)
            .unwrap();
        // More than the default HTTP/2 window. Keep the peer's credit
        // withheld and reset only after the drain waiter is registered.
        send.send_data(Bytes::from(vec![0; 128 * 1024]), false)
            .unwrap();
        let mut reset = false;
        let cause = bounded(poll_fn(|cx| {
            let drained = send.poll_send_drained(cx);
            if !reset {
                assert!(drained.is_pending());
                peer.send.send_reset(h2::Reason::CANCEL);
                reset = true;
            }
            drained
        }))
        .await
        .unwrap_err();
        assert!(cause.is_reset() && cause.is_remote());
        assert_eq!(cause.reason(), Some(super::Reason::CANCEL));
    }

    #[tokio::test]
    async fn reset_capability_does_not_report_normal_response_completion_as_cancel() {
        let mut peer = Peer::new().await;
        let mut cx = Context::from_waker(Waker::noop());
        assert!(peer.capability.poll_reset_cause(&mut cx).is_pending());
        let mut send = peer
            .respond
            .send_response(http::Response::new(()), false)
            .unwrap();
        assert!(peer.capability.poll_reset_cause(&mut cx).is_pending());
        send.send_data(Bytes::from_static(b"complete"), true)
            .unwrap();
        let response = bounded(&mut peer.response).await.unwrap();
        assert_eq!(response.status(), http::StatusCode::OK);
        let mut body = response.into_body();
        assert_eq!(
            bounded(body.data()).await.unwrap().unwrap(),
            b"complete".as_slice()
        );
        assert!(bounded(body.data()).await.is_none());
        bounded(poll_fn(|cx| send.poll_send_drained(cx)))
            .await
            .unwrap();
        assert!(peer.capability.poll_reset_cause(&mut cx).is_pending());
    }
}
