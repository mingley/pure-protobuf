//! HTTP/2 operations used by the RPC client and server.
//!
//! [`h2`] adapts the embedded HTTP/2 engine to these traits. Its stream
//! handles keep frame scheduling and flow control inside the transport.

use self::h2 as backend;

pub(crate) mod h2;
pub(crate) mod hosted;

pub(crate) use self::h2::{Error, Reason};

use bytes::Bytes;
use http::{HeaderMap, Request, Response};
use std::future::Future;
use std::task::{Context, Poll};

/// Outbound side of one HTTP/2 stream: capacity, DATA, trailers, reset.
pub(crate) trait SendStream {
    /// Currently available send window (stream + connection minima).
    #[cfg(test)]
    fn capacity(&self) -> usize;
    /// Ask the peer for more send window via WINDOW_UPDATE.
    #[cfg(test)]
    fn reserve_capacity(&mut self, capacity: usize);
    /// Poll until `capacity` grows or the stream closes.
    #[cfg(test)]
    fn poll_capacity(&mut self, cx: &mut Context<'_>) -> Poll<Option<Result<usize, Error>>>;
    /// Queue DATA, implicitly requesting capacity. This operation is unbounded.
    fn send_data(&mut self, data: Bytes, end_of_stream: bool) -> Result<(), Error>;
    /// Queue DATA within the configured stream buffer, or return ownership of
    /// the unsent bytes when it is full. Protocol failures use the inner result.
    fn try_send_data(
        &mut self,
        data: Bytes,
        end_of_stream: bool,
    ) -> Result<Result<(), Error>, Bytes>;
    /// Send trailers; the stream must not already be closed.
    fn send_trailers(&mut self, trailers: HeaderMap) -> Result<(), Error>;
    /// Abort the stream with RST_STREAM. Idempotent; never fails.
    fn send_reset(&mut self, reason: Reason);
    /// Poll for a reset sent by the peer.
    #[cfg(any(test, feature = "tower"))]
    fn poll_reset(&mut self, cx: &mut Context<'_>) -> Poll<Result<Reason, Error>>;
    /// Wait for queued, in-flight and retiring DATA to drain.
    /// A reset or transport error takes precedence over an empty queue.
    fn poll_send_drained(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>>;
}

/// Completion and trailers for one inbound HTTP/2 stream.
pub(crate) trait RecvStream {
    /// Poll for trailers once DATA is exhausted.
    fn poll_trailers(&mut self, cx: &mut Context<'_>) -> Poll<Result<Option<HeaderMap>, Error>>;
    /// Wait for trailers once DATA is exhausted.
    fn trailers(&mut self) -> impl Future<Output = Result<Option<HeaderMap>, Error>>;
    /// True once the peer closed its send side (headers-only or DATA done).
    fn is_end_stream(&self) -> bool;
}

/// Client handle that opens outbound streams on a connection.
pub(crate) trait SendRequest: Clone {
    /// Wait until the connection can open another stream.
    fn ready(self) -> backend::ReadySendRequest;
    /// Open a stream and send request headers.
    #[allow(
        dead_code,
        reason = "legacy immediate-open seam retained for transport protocol tests"
    )]
    fn send_request(
        &mut self,
        request: Request<()>,
        end_of_stream: bool,
    ) -> Result<(backend::ResponseFuture, backend::SendStream), Error>;
    /// Own request headers until the backend admits a real connection slot.
    /// Dropping a pending future does not allocate or queue an HTTP/2 stream.
    fn send_request_when_ready(
        &mut self,
        request: Request<()>,
        end_of_stream: bool,
    ) -> backend::Admission<'_>;
    /// Wait for capacity with the original target and default gRPC fields.
    fn send_stock_when_ready<'a>(
        &'a mut self,
        post: crate::wire::headers::StandardPost<'a>,
    ) -> backend::Admission<'a>;
    /// Peer's current MAX_CONCURRENT_STREAMS style send-stream budget.
    fn current_max_send_streams(&self) -> usize;
}

/// Server handle that answers one accepted stream.
pub(crate) trait SendResponse {
    /// Send response headers; returns the stream's send half unless `end_of_stream`.
    fn send_response(
        &mut self,
        response: Response<()>,
        end_of_stream: bool,
    ) -> Result<backend::SendStream, Error>;
    /// Stock HTTP 200 with an empty header map. The frame is replayed from
    /// the saved block, so the caller does not copy an `http::Response`.
    fn send_stock_response(&mut self, end_of_stream: bool) -> Result<backend::SendStream, Error>;
    /// Abort the stream with RST_STREAM. Idempotent; never fails.
    #[allow(
        dead_code,
        reason = "seam surface: production answers trailers-only, tests RST refused streams"
    )]
    fn send_reset(&mut self, reason: Reason);
    /// Poll for a reset sent by the peer.
    fn poll_reset(&mut self, cx: &mut Context<'_>) -> Poll<Result<Reason, Error>>;
}

/// Client connection driver: polled until the connection closes.
pub(crate) trait ClientConnection: Future<Output = Result<(), Error>> {
    /// Keepalive ping handle, if the connection still accepts pings.
    fn ping_pong(&mut self) -> Option<backend::PingPong>;
}

/// One accepted inbound stream: request headers plus the response handle.
pub(crate) type Accepted = (
    Request<backend::RecvStream>,
    backend::SendResponse,
    crate::wire::headers::RequestInfo,
);

/// Server connection driver: accepts streams until the connection closes.
pub(crate) trait ServerConnection {
    /// Poll for the next inbound stream: headers plus the response handle.
    fn poll_accept(
        &mut self,
        cx: &mut Context<'_>,
        queued_first: bool,
    ) -> Poll<Option<Result<Accepted, Error>>>;
    #[cfg(test)]
    async fn accept(
        &mut self,
    ) -> Option<Result<(Request<backend::RecvStream>, backend::SendResponse), Error>> {
        std::future::poll_fn(|cx| self.poll_accept(cx, false))
            .await
            .map(|result| {
                result.map(|(mut request, respond, info)| {
                    if let Some(shared) = info.shared {
                        *request.headers_mut() = shared.as_ref().clone();
                    }
                    (request, respond)
                })
            })
    }
    /// Keepalive ping handle, if the connection still accepts pings.
    fn ping_pong(&mut self) -> Option<backend::PingPong>;
    /// Send GOAWAY; in-flight streams run to completion.
    fn graceful_shutdown(&mut self);
}

/// Keepalive ping handle for one connection.
pub(crate) trait PingPong {
    /// Send a PING and wait for its ACK.
    fn ping(&mut self, ping: backend::Ping) -> impl Future<Output = Result<backend::Pong, Error>>;
}
