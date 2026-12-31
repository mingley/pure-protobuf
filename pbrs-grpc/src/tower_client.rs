//! Tower client adapter for [`Channel`].
//!
//! The adapter is opt-in behind the `tower` feature. It does not insert a
//! buffer into the native client path; tower layers wrap the returned service
//! exactly where the caller chooses.
//!
//! With the `tonic` feature, [`Channel`] also implements
//! `Service<http::Request<tonic::body::Body>>`. Unmodified tonic-generated
//! clients can use `Client::new(channel)` or `Client::with_interceptor(channel,
//! interceptor)`. Tonic owns message framing, codecs, compression and message
//! limits; this adapter forwards existing `Bytes` without decoding or copying
//! their payload. The channel supplies pooling, discovery, TLS, HTTP/2 tuning,
//! authority, wait-for-ready, RPC concurrency and deadline enforcement.
//! A trailers-only rejection exposes its status in the initial response
//! headers and has an already-ended body. Ordinary DATA and terminal
//! trailers are forwarded as body frames.
//! Tonic 0.14's decoder still copies received DATA into its `BytesMut` decode
//! buffer, as on tonic's own transport. Native prost stubs can instead slice a
//! complete uncompressed frame directly from its DATA chunk. This adapter
//! preserves tonic's codec behavior; it does not claim native-stub copy costs.
//!
//! Native typed-call interceptors, binary logging, finite transport-byte
//! budgets, custom native message/compression settings and matching method
//! service-config policies cannot be applied to opaque tonic bodies. Such
//! configurations are rejected before dispatch instead of bypassed. Configure
//! these policies on the tonic-generated client or its Tower layers. Native
//! per-call telemetry/retry accounting is not emitted by this HTTP adapter.
//!
//! On an `xds:` channel the control plane's routes, timeouts, retries, faults,
//! limits and load balancing apply to each request. A request can be retried
//! while its body so far is at most 4 MiB and no response has started.

use crate::codec::CodecMessage;
use crate::{Call, Channel, Request, Response, Status, Streaming};
use futures_core::Stream;
use std::marker::PhantomData;
use std::task::{Context, Poll};
use tower::Service;

/// A tower service for one unary gRPC method on a [`Channel`].
#[derive(Debug)]
pub struct UnaryService<Req, Resp> {
    channel: Channel,
    path: &'static str,
    _types: PhantomData<fn(Req) -> Resp>,
}

impl<Req, Resp> Clone for UnaryService<Req, Resp> {
    fn clone(&self) -> Self {
        Self {
            channel: self.channel.clone(),
            path: self.path,
            _types: PhantomData,
        }
    }
}

impl<Req, Resp> UnaryService<Req, Resp> {
    /// Wrap `channel` for calls to `path`.
    #[must_use]
    pub fn new(channel: Channel, path: &'static str) -> Self {
        Self {
            channel,
            path,
            _types: PhantomData,
        }
    }

    /// The gRPC path this service calls.
    #[must_use]
    pub fn path(&self) -> &'static str {
        self.path
    }

    /// The underlying channel.
    #[must_use]
    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// Recover the underlying channel.
    #[must_use]
    pub fn into_inner(self) -> Channel {
        self.channel
    }
}

impl Channel {
    /// Expose one unary method on this channel as a tower service.
    #[must_use]
    pub fn tower_unary<Req, Resp>(&self, path: &'static str) -> UnaryService<Req, Resp> {
        UnaryService::new(self.clone(), path)
    }
}

impl<Req, Resp> Service<Request<Req>> for UnaryService<Req, Resp>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
{
    type Response = Response<Resp>;
    type Error = Status;
    type Future = Call<Response<Resp>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<Req>) -> Self::Future {
        self.channel.unary(self.path, request)
    }
}

macro_rules! streaming_service {
    ($(#[$attr:meta])* $name:ident) => {
        $(#[$attr])*
        #[derive(Debug)]
        pub struct $name<Req, Resp> {
            channel: Channel,
            path: &'static str,
            _types: PhantomData<fn(Req) -> Resp>,
        }

        impl<Req, Resp> Clone for $name<Req, Resp> {
            fn clone(&self) -> Self {
                Self::new(self.channel.clone(), self.path)
            }
        }

        impl<Req, Resp> $name<Req, Resp> {
            /// Wrap `channel` for calls to `path`.
            #[must_use]
            pub fn new(channel: Channel, path: &'static str) -> Self {
                Self { channel, path, _types: PhantomData }
            }

            /// The gRPC path this service calls.
            #[must_use]
            pub fn path(&self) -> &'static str { self.path }

            /// The underlying channel.
            #[must_use]
            pub fn channel(&self) -> &Channel { &self.channel }

            /// Recover the underlying channel.
            #[must_use]
            pub fn into_inner(self) -> Channel { self.channel }
        }
    };
}

streaming_service!(
    /// A Tower service for one server-streaming gRPC method.
    ///
    /// The response contains the native [`Streaming`], including trailers,
    /// deadline enforcement and cancellation when dropped before EOF.
    ServerStreamingService
);
streaming_service!(
    /// A Tower service for one client-streaming gRPC method.
    ///
    /// Accepts a [`Request`] containing any sendable [`Stream`] of
    /// `Result<Req, Status>`, including [`Streaming::channel`] streams.
    /// The native RPC pump reads the owned input directly when the [`Call`]
    /// is polled. No forwarding task or intermediate message queue is added.
    /// Live streams cannot be cloned for automatic middleware retries.
    ///
    /// ```no_run
    /// # use pbrs_grpc::{Channel, HelloRequest, HelloReply, Request, Streaming};
    /// # use tower::ServiceExt;
    /// # async fn run(channel: Channel) -> Result<(), pbrs_grpc::Status> {
    /// let (tx, input) = Streaming::channel(4);
    /// let service = channel.tower_client_streaming::<HelloRequest, HelloReply>(
    ///     "/helloworld.Greeter/ClientHello",
    /// );
    /// let send = async move {
    ///     let mut message = HelloRequest::new();
    ///     message.set_name("hello");
    ///     tx.send(message).await?;
    ///     tx.close();
    ///     Ok::<_, pbrs_grpc::Status>(())
    /// };
    /// let (sent, response) = tokio::join!(send, service.oneshot(Request::new(input)));
    /// sent?;
    /// let reply = response?.into_inner();
    /// # let _ = reply;
    /// # Ok(())
    /// # }
    /// ```
    ClientStreamingService
);
streaming_service!(
    /// A Tower service for one bidirectional gRPC method.
    ///
    /// Accepts the same request streams as [`ClientStreamingService`].
    /// The native upload pump continues after response headers arrive. Dropping
    /// the received [`Streaming`] cancels the RPC and releases input, even
    /// when the request producer is idle. Native trailers and deadlines apply.
    BidiService
);

impl Channel {
    /// Expose one server-streaming method as a Tower service.
    #[must_use]
    pub fn tower_server_streaming<Req, Resp>(
        &self,
        path: &'static str,
    ) -> ServerStreamingService<Req, Resp> {
        ServerStreamingService::new(self.clone(), path)
    }

    /// Expose one client-streaming method as a Tower service.
    ///
    /// Requests contain a [`Stream`] of `Result<Req, Status>`. Metadata,
    /// compression settings and the timeout are preserved on the native RPC.
    #[must_use]
    pub fn tower_client_streaming<Req, Resp>(
        &self,
        path: &'static str,
    ) -> ClientStreamingService<Req, Resp> {
        ClientStreamingService::new(self.clone(), path)
    }

    /// Expose one bidirectional method as a Tower service.
    ///
    /// Requests contain a [`Stream`] of `Result<Req, Status>`. The returned
    /// [`Call`] resolves at response headers; request production can continue.
    #[must_use]
    pub fn tower_bidi<Req, Resp>(&self, path: &'static str) -> BidiService<Req, Resp> {
        BidiService::new(self.clone(), path)
    }
}

impl<Req, Resp> Service<Request<Req>> for ServerStreamingService<Req, Resp>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
{
    type Response = Response<Streaming<Resp>>;
    type Error = Status;
    type Future = Call<Self::Response>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<Req>) -> Self::Future {
        self.channel.server_streaming(self.path, request)
    }
}

impl<Req, Resp, S> Service<Request<S>> for ClientStreamingService<Req, Resp>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
    S: Stream<Item = Result<Req, Status>> + Send + 'static,
{
    type Response = Response<Resp>;
    type Error = Status;
    type Future = Call<Self::Response>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<S>) -> Self::Future {
        self.channel
            .client_streaming_from_stream(self.path, request)
    }
}

impl<Req, Resp, S> Service<Request<S>> for BidiService<Req, Resp>
where
    Req: CodecMessage + Send + 'static,
    Resp: CodecMessage + Send + 'static,
    S: Stream<Item = Result<Req, Status>> + Send + 'static,
{
    type Response = Response<Streaming<Resp>>;
    type Error = Status;
    type Future = Call<Self::Response>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<S>) -> Self::Future {
        self.channel.bidi_from_stream(self.path, request)
    }
}

#[cfg(feature = "tonic")]
mod tonic_transport {
    #[cfg(feature = "xds")]
    mod retry;

    use super::Channel;
    use crate::client::call::RpcPermit;
    use crate::client::channel::RequestRouting;
    use crate::client::pool::LiveConn;
    use crate::transport::{Reason, RecvStream, SendRequest, SendStream, h2};
    use bytes::Bytes;
    use http::{Request, Response, Uri};
    use http_body::{Body, Frame};
    use std::future::{Future, poll_fn};
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::sync::{oneshot, watch};
    use tokio::time::{Instant, Sleep};
    use tonic::Status;
    use tower::Service;

    impl Service<Request<tonic::body::Body>> for Channel {
        type Response = Response<tonic::body::Body>;
        type Error = Status;
        type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Status>> + Send>>;

        fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Status>> {
            // Pool capacity is awaited by call, without holding a slot lock.
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, request: Request<tonic::body::Body>) -> Self::Future {
            let channel = self.clone();
            let timeout = request
                .headers()
                .get("grpc-timeout")
                .and_then(|value| value.to_str().ok())
                .and_then(crate::timeout::parse_timeout);
            let timeout = match (timeout, self.local.config.rpc_timeout()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            #[cfg(feature = "xds")]
            if let crate::client::pool::Endpoint::Xds(router) = &self.inner.endpoint {
                return match check_policies(self, request.uri().path()) {
                    Ok(()) => call_routed(channel, router, request, timeout),
                    Err(status) => Box::pin(std::future::ready(Err(status))),
                };
            }
            // Start the deadline at dispatch, including time waiting for a pool.
            let deadline = crate::timeout::deadline_from(timeout);
            Box::pin(async move {
                check_policies(&channel, request.uri().path())?;
                call_until(deadline, channel, request, None).await
            })
        }
    }

    async fn call_until(
        deadline: Option<Instant>,
        channel: Channel,
        request: Request<tonic::body::Body>,
        routed: Option<crate::Metadata>,
    ) -> Result<Response<tonic::body::Body>, Status> {
        let attempts = async {
            let mut permit = channel.take_rpc_slot().map_err(status)?;
            #[cfg(feature = "xds")]
            if let Some(policy) = channel
                .method_config_for(request.uri().path())
                .and_then(|method| method.retry_policy)
            {
                let routed = routed.as_ref();
                return retry::call(channel, request, deadline, routed, permit, &policy).await;
            }
            let answer = call(&channel, request, deadline, routed.as_ref(), &mut permit).await;
            answer.map(Answer::into_response).map_err(Status::from)
        };
        match deadline {
            Some(at) => tokio::select! {
                biased;
                () = tokio::time::sleep_until(at) => Err(Status::deadline_exceeded("deadline exceeded")),
                result = attempts => result,
            },
            None => attempts.await,
        }
    }

    /// Why an attempt got no response headers.
    enum Failure {
        /// The request did not reach a backend, or the caller's body failed.
        Local(Status),
        /// The connection or the backend ended the stream.
        #[cfg_attr(not(feature = "xds"), expect(dead_code, reason = "read by retries"))]
        Stream(crate::Status, crate::client::pool::ConnectionRoute),
    }

    impl From<Status> for Failure {
        fn from(status: Status) -> Self {
            Self::Local(status)
        }
    }

    impl From<Failure> for Status {
        fn from(failure: Failure) -> Self {
            match failure {
                Failure::Local(status) => status,
                Failure::Stream(error, _) => status(error),
            }
        }
    }

    /// Response headers, and the body they announce.
    struct Answer {
        parts: http::response::Parts,
        body: ResponseBody,
    }

    impl Answer {
        fn into_response(self) -> Response<tonic::body::Body> {
            Response::from_parts(self.parts, self.body.into_tonic_body())
        }
    }

    /// Send a request where the control plane's routes say.
    #[cfg(feature = "xds")]
    fn call_routed(
        channel: Channel,
        router: &crate::xds::Router,
        request: Request<tonic::body::Body>,
        timeout: Option<std::time::Duration>,
    ) -> <Channel as Service<Request<tonic::body::Body>>>::Future {
        let metadata = crate::Metadata::from_headers(request.headers());
        let plan = router.plan(
            &channel,
            request.uri().path(),
            &metadata,
            timeout,
            channel.local.config.waits_for_ready(),
        );
        Box::pin(async move {
            // Keeps the routes current while the request waits for a backend.
            let _root = channel;
            if let Some((delay, active)) = plan.pause {
                tokio::time::sleep(delay).await;
                drop(active);
            }
            let deadline = crate::timeout::deadline_from(plan.timeout);
            let channel = plan.channel.map_err(status)?;
            let session = channel.session().cloned();
            let mut response = call_until(deadline, channel, request, Some(metadata)).await?;
            if let Some(cookie) = session.and_then(|session| session.cookie()) {
                let headers = response.headers_mut();
                headers.append(http::header::SET_COOKIE, cookie);
            }
            Ok(response)
        })
    }

    fn default_channel_config() -> &'static crate::ChannelConfig {
        static DEFAULTS: std::sync::OnceLock<crate::ChannelConfig> = std::sync::OnceLock::new();
        DEFAULTS.get_or_init(crate::ChannelConfig::default)
    }

    fn check_policies(channel: &Channel, path: &str) -> Result<(), Status> {
        let defaults = default_channel_config();
        if !channel.local.interceptors.is_empty()
            || !channel.local.response_interceptors.is_empty()
            || !channel.local.credentials.is_empty()
            || channel.local.binlog.is_some()
            || channel.local.byte_budget.limit().is_some()
            || channel.local.config.limits() != defaults.limits()
            || channel.local.config.compresses_outbound() != defaults.compresses_outbound()
            || channel.local.config.accepts_compressed() != defaults.accepts_compressed()
            || channel.local.config.send_codec() != defaults.send_codec()
            || channel.local.config.gzip_level() != defaults.gzip_level()
            || channel.method_config_for(path).is_some()
        {
            return Err(Status::failed_precondition(
                "native typed-call policies cannot apply to tonic HTTP bodies; configure interceptors, credentials, compression, message limits, logging and retries on the tonic client or Tower layers",
            ));
        }
        Ok(())
    }

    /// Send one attempt. An answer takes the permit; a failure leaves it.
    async fn call(
        channel: &Channel,
        request: Request<tonic::body::Body>,
        deadline: Option<Instant>,
        routed: Option<&crate::Metadata>,
        permit: &mut Option<RpcPermit>,
    ) -> Result<Answer, Failure> {
        let (mut parts, mut body) = request.into_parts();
        channel.local.request_scheme().map_err(status)?;
        let headers = crate::client::pool::RequestMetadata::Headers {
            path: parts.uri.path(),
            headers: &parts.headers,
        };
        #[cfg(feature = "xds")]
        let headers = match (routed, &channel.local.xds) {
            (Some(metadata), Some(routed)) => crate::client::pool::RequestMetadata::Routed {
                path: parts.uri.path(),
                metadata,
                routed,
            },
            _ => headers,
        };
        #[cfg(not(feature = "xds"))]
        let _ = routed;
        let mut live = channel
            .inner
            .acquire(
                channel.local.config.waits_for_ready(),
                channel.local.observer.as_deref(),
                channel.health_directive(),
                Some(headers),
            )
            .await
            .map_err(status)?;
        let routing = channel.local.for_attempt(&live.route);
        let mut uri_parts = http::uri::Parts::default();
        uri_parts.scheme = Some(routing.request_scheme().map_err(status)?.clone());
        uri_parts.authority = Some(routing.authority().clone());
        uri_parts.path_and_query =
            Some(parts.uri.path_and_query().cloned().ok_or_else(|| {
                Status::invalid_argument("gRPC request URI requires a method path")
            })?);
        parts.uri = Uri::from_parts(uri_parts)
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        parts.version = http::Version::HTTP_2;
        if !parts.headers.contains_key(http::header::USER_AGENT) {
            parts
                .headers
                .insert(http::header::USER_AGENT, channel.local.user_agent.clone());
        }
        let end_stream = body.is_end_stream();
        let mut admission = live
            .send
            .send_request_when_ready(Request::from_parts(parts, ()), end_stream);
        // Keep local deadline failures outside the backend-error branch below:
        // exhausting a healthy connection's stream quota must not evict it.
        // The outer biased deadline race also cancels a pending owned request.
        let opened = poll_fn(|cx| {
            let remaining = match crate::timeout::remaining_timeout(deadline) {
                Ok(remaining) => remaining,
                Err(error) => return Poll::Ready(Err(status(error))),
            };
            if let Some(remaining) = remaining {
                let value = match crate::timeout::timeout_header(remaining) {
                    Ok(value) => value,
                    Err(error) => return Poll::Ready(Err(status(error))),
                };
                if let Some(request) = admission.request_mut() {
                    request.headers_mut().insert("grpc-timeout", value);
                }
            }
            Pin::new(&mut admission).poll(cx).map(Ok)
        })
        .await?;
        drop(admission);
        let (response, mut send) = match opened {
            Ok(stream) => stream,
            Err(error) => {
                channel.inner.discard_conn(&live.route).await;
                let error = crate::Status::from_h2_pre_headers(error);
                return Err(Failure::Stream(error, live.route));
            }
        };
        let send_buffer = channel.local.config.send_buffer_size();
        let mut ended = end_stream;
        let mut pending_chunk: Option<(Bytes, bool)> = None;
        let mut buffered_frame: Option<Result<Frame<Bytes>, Status>> = None;
        let mut early_upload_error: Option<UploadError> = None;

        // Unary and server-streaming tonic bodies yield their single encoded
        // message on the first poll and None on the second. Sending that frame
        // inline with END_STREAM=true avoids spawning a forwarding task, two
        // channels, and a separate empty DATA(END_STREAM) frame.
        if !ended {
            if send_buffer == 0 {
                send.send_reset(Reason::CANCEL);
                return Err(
                    Status::invalid_argument("HTTP/2 send buffer size must be nonzero").into(),
                );
            }
            let first = poll_fn(|cx| Poll::Ready(Pin::new(&mut body).poll_frame(cx))).await;
            match first {
                Poll::Ready(Some(Ok(frame))) => match frame.into_data() {
                    Ok(bytes) => {
                        let tail = if body.is_end_stream() {
                            Poll::Ready(None)
                        } else {
                            poll_fn(|cx| Poll::Ready(Pin::new(&mut body).poll_frame(cx))).await
                        };
                        match tail {
                            Poll::Ready(None) => {
                                if bytes.is_empty() {
                                    match send.send_data(bytes, true) {
                                        Ok(()) => ended = true,
                                        Err(err) => {
                                            ended = true;
                                            early_upload_error = Some(UploadError::native(
                                                crate::Status::from_h2_send(err),
                                            ));
                                        }
                                    }
                                } else if bytes.len() <= send_buffer {
                                    match send.try_send_data(bytes, true) {
                                        Ok(Ok(())) => ended = true,
                                        Ok(Err(err)) => {
                                            ended = true;
                                            early_upload_error = Some(UploadError::native(
                                                crate::Status::from_h2_send(err),
                                            ));
                                        }
                                        Err(unsent) => pending_chunk = Some((unsent, true)),
                                    }
                                } else {
                                    pending_chunk = Some((bytes, true));
                                }
                            }
                            Poll::Ready(Some(second)) => {
                                pending_chunk = Some((bytes, false));
                                buffered_frame = Some(second);
                            }
                            Poll::Pending => {
                                pending_chunk = Some((bytes, false));
                            }
                        }
                    }
                    Err(frame) => {
                        if let Ok(trailers) = frame.into_trailers() {
                            match send.send_trailers(trailers) {
                                Ok(()) => ended = true,
                                Err(err) => {
                                    ended = true;
                                    early_upload_error =
                                        Some(UploadError::native(crate::Status::from_h2_send(err)));
                                }
                            }
                        }
                    }
                },
                Poll::Ready(Some(Err(err))) => {
                    send.send_reset(Reason::CANCEL);
                    return Err(err.into());
                }
                Poll::Ready(None) => match send.send_data(Bytes::new(), true) {
                    Ok(()) => ended = true,
                    Err(err) => {
                        ended = true;
                        early_upload_error =
                            Some(UploadError::native(crate::Status::from_h2_send(err)));
                    }
                },
                Poll::Pending => {}
            }
        }

        if ended && early_upload_error.is_none() && deadline.is_none() {
            let mut idle_send = SendResetOnDrop(Some(send));
            let response = match response.await {
                Ok(response) => response,
                Err(error) => {
                    let error = crate::Status::from_h2_post_dispatch(error);
                    return Err(Failure::Stream(error, live.route));
                }
            };
            let (parts, recv) = response.into_parts();
            let idle_send = if recv.is_end_stream() {
                idle_send.disarm();
                None
            } else {
                Some(idle_send)
            };
            let initial_status = parts
                .headers
                .contains_key("grpc-status")
                .then(|| crate::wire::status_from(&parts.headers, None));
            return Ok(Answer {
                parts,
                body: ResponseBody {
                    recv,
                    deadline: None,
                    upload_error: None,
                    transport_upload_error: None,
                    data_done: false,
                    done: false,
                    guard: None,
                    idle_send,
                    _channel: channel.clone(),
                    initial_status,
                    reported: false,
                    live: Some(live),
                    rpc_permit: permit.take(),
                },
            });
        }

        if let Some(error) = early_upload_error {
            let error = match error {
                UploadError::Transport(error) => error,
                UploadError::Local(error) => {
                    send.send_reset(Reason::CANCEL);
                    return Err(error.into());
                }
            };
            let response = match response.await {
                Ok(response) => response,
                Err(_) => return Err(Failure::Stream(error, live.route)),
            };
            let (parts, recv) = response.into_parts();
            let initial_status = parts
                .headers
                .contains_key("grpc-status")
                .then(|| crate::wire::status_from(&parts.headers, None));
            return Ok(Answer {
                parts,
                body: ResponseBody {
                    recv,
                    deadline: deadline.map(|at| Box::pin(tokio::time::sleep_until(at))),
                    upload_error: None,
                    transport_upload_error: Some(error),
                    data_done: false,
                    done: false,
                    guard: None,
                    idle_send: Some(SendResetOnDrop(Some(send))),
                    _channel: channel.clone(),
                    initial_status,
                    reported: false,
                    live: Some(live),
                    rpc_permit: permit.take(),
                },
            });
        }

        let (cancel, cancelled) = watch::channel(false);
        let guard = CancelOnDrop(cancel);
        let (upload_tx, mut upload_error) = oneshot::channel();
        // Multi-frame, flow-control-blocked, or deadline-watched calls keep one
        // background pump so full-duplex streaming and unpolled deadlines work.
        drop(tokio::spawn(forward_body(
            body,
            send,
            ended,
            pending_chunk,
            buffered_frame,
            send_buffer,
            deadline,
            cancelled,
            upload_tx,
        )));
        tokio::pin!(response);
        let mut upload_pending = true;
        let mut transport_upload_error = None;
        let response = tokio::select! {
            biased;
            response = &mut response => match response {
                Ok(response) => response,
                Err(error) => {
                    // A reset caused by a local tonic encoder failure must
                    // retain that failure's status (e.g. message-size limits).
                    let error = match upload_error.try_recv() {
                        Ok(UploadError::Local(error)) => return Err(error.into()),
                        Ok(UploadError::Transport(error)) => error,
                        Err(_) => crate::Status::from_h2_post_dispatch(error),
                    };
                    return Err(Failure::Stream(error, live.route));
                }
            },
            error = &mut upload_error => {
                upload_pending = false;
                // A peer can close the upload half after either a
                // trailers-only rejection or normal headers followed by
                // terminal trailers. Retain that response for tonic.
                transport_upload_error = match error {
                    Ok(UploadError::Local(error)) => return Err(error.into()),
                    Ok(UploadError::Transport(error)) => Some(error),
                    Err(_) => None,
                };
                match response.await {
                    Ok(response) => response,
                    Err(error) => {
                        let error = transport_upload_error
                            .unwrap_or_else(|| crate::Status::from_h2_post_dispatch(error));
                        return Err(Failure::Stream(error, live.route));
                    }
                }
            }
        };
        let (parts, recv) = response.into_parts();
        let initial_status = parts
            .headers
            .contains_key("grpc-status")
            .then(|| crate::wire::status_from(&parts.headers, None));
        Ok(Answer {
            parts,
            body: ResponseBody {
                recv,
                deadline: deadline.map(|at| Box::pin(tokio::time::sleep_until(at))),
                upload_error: upload_pending.then_some(upload_error),
                transport_upload_error,
                data_done: false,
                done: false,
                guard: Some(guard),
                idle_send: None,
                _channel: channel.clone(),
                initial_status,
                reported: false,
                live: Some(live),
                rpc_permit: permit.take(),
            },
        })
    }

    fn status(status: crate::Status) -> Status {
        Status::new(
            tonic::Code::from_i32(status.code().to_i32()),
            status.message(),
        )
    }

    struct CancelOnDrop(watch::Sender<bool>);

    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.send_replace(true);
        }
    }

    struct SendResetOnDrop(Option<h2::SendStream>);

    impl SendResetOnDrop {
        fn disarm(&mut self) {
            self.0 = None;
        }
    }

    impl Drop for SendResetOnDrop {
        fn drop(&mut self) {
            if let Some(mut send) = self.0.take() {
                send.send_reset(Reason::CANCEL);
            }
        }
    }

    enum UploadError {
        /// The caller's body or this side's configuration.
        Local(Status),
        Transport(crate::Status),
    }

    impl UploadError {
        fn native(error: crate::Status) -> Self {
            // Send/reset/window errors are transport failures even when
            // their native public status is INTERNAL. A zero send budget
            // is the local configuration error from send_bytes instead.
            if error.code() == crate::Code::InvalidArgument {
                Self::Local(status(error))
            } else {
                Self::Transport(error)
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "internal body forwarder passes decomposed stream state directly"
    )]
    async fn forward_body(
        mut body: tonic::body::Body,
        mut send: h2::SendStream,
        mut ended: bool,
        pending_chunk: Option<(Bytes, bool)>,
        mut buffered_frame: Option<Result<Frame<Bytes>, Status>>,
        send_buffer: usize,
        deadline: Option<Instant>,
        mut cancelled: watch::Receiver<bool>,
        upload_error: oneshot::Sender<UploadError>,
    ) {
        let forward = async {
            if !ended {
                if let Some((bytes, end_after_chunk)) = pending_chunk {
                    crate::wire::send::send_bytes(&mut send, bytes, end_after_chunk, send_buffer)
                        .await
                        .map_err(UploadError::native)?;
                    if end_after_chunk {
                        ended = true;
                    }
                }
            }
            if !ended {
                loop {
                    let next = match buffered_frame.take() {
                        Some(frame) => Some(frame),
                        None => poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await,
                    };
                    let Some(frame) = next else { break };
                    let frame = frame.map_err(UploadError::Local)?;
                    match frame.into_data() {
                        Ok(bytes) => {
                            let end_now = body.is_end_stream();
                            crate::wire::send::send_bytes(&mut send, bytes, end_now, send_buffer)
                                .await
                                .map_err(UploadError::native)?;
                            if end_now {
                                ended = true;
                                break;
                            }
                        }
                        Err(frame) => {
                            if let Ok(trailers) = frame.into_trailers() {
                                send.send_trailers(trailers).map_err(|error| {
                                    UploadError::native(crate::Status::from_h2_send(error))
                                })?;
                                ended = true;
                                break;
                            }
                        }
                    }
                }
                if !ended {
                    send.send_data(Bytes::new(), true)
                        .map_err(|error| UploadError::native(crate::Status::from_h2_send(error)))?;
                }
            }
            Ok::<(), UploadError>(())
        };
        let result = tokio::select! {
            biased;
            _ = cancelled.wait_for(|cancel| *cancel) => Err(UploadError::Local(Status::cancelled("RPC cancelled"))),
            () = until_deadline(deadline) => Err(UploadError::Local(Status::deadline_exceeded("deadline exceeded"))),
            result = forward => result,
        };
        if let Err(error) = result {
            if matches!(error, UploadError::Local(_)) {
                send.send_reset(Reason::CANCEL);
            }
            upload_error.send(error).ok();
            return;
        }
        // Retain the send half to reset an idle/half-closed RPC when its
        // response is dropped or the receiving deadline expires.
        tokio::select! {
            biased;
            _ = cancelled.wait_for(|cancel| *cancel) => send.send_reset(Reason::CANCEL),
            () = until_deadline(deadline) => {
                send.send_reset(Reason::CANCEL);
                upload_error.send(UploadError::Local(Status::deadline_exceeded("deadline exceeded"))).ok();
                return;
            },
            _ = poll_fn(|cx| send.poll_reset(cx)) => {},
        }
        drop(upload_error);
    }

    async fn until_deadline(deadline: Option<Instant>) {
        match deadline {
            Some(at) => tokio::time::sleep_until(at).await,
            None => std::future::pending().await,
        }
    }

    struct ResponseBody {
        recv: h2::RecvStream,
        deadline: Option<Pin<Box<Sleep>>>,
        upload_error: Option<oneshot::Receiver<UploadError>>,
        transport_upload_error: Option<crate::Status>,
        data_done: bool,
        done: bool,
        guard: Option<CancelOnDrop>,
        idle_send: Option<SendResetOnDrop>,
        // Keep the pool, resolver and channel telemetry alive through trailers.
        _channel: Channel,
        initial_status: Option<crate::Status>,
        reported: bool,
        live: Option<LiveConn>,
        rpc_permit: Option<RpcPermit>,
    }

    impl ResponseBody {
        fn into_tonic_body(self) -> tonic::body::Body {
            // This receive predicate requires END_STREAM and an empty frame queue.
            if self
                .initial_status
                .as_ref()
                .is_some_and(|status| status.code() != crate::Code::Ok)
                && self.recv.is_end_stream()
            {
                // Drop still reports the initial status and releases the call.
                tonic::body::Body::empty()
            } else {
                tonic::body::Body::new(self)
            }
        }

        fn report(&mut self, status: &crate::Status) {
            self.report_end(status, None);
        }

        fn report_end(&mut self, status: &crate::Status, trailers: Option<&http::HeaderMap>) {
            if !self.reported {
                if let Some(live) = &mut self.live {
                    live.load.note_status(status.code(), trailers);
                }
                self.reported = true;
            }
        }

        fn finish(&mut self) {
            self.done = true;
            self.guard.take();
            self.idle_send.take();
            self.live.take();
            self.rpc_permit.take();
        }

        fn finish_complete(&mut self) {
            if let Some(mut idle_send) = self.idle_send.take() {
                idle_send.disarm();
            }
            self.finish();
        }

        fn upload_failure(&mut self) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
            match self.transport_upload_error.take() {
                Some(error) => {
                    self.report(&error);
                    self.finish();
                    Poll::Ready(Some(Err(status(error))))
                }
                None => Poll::Pending,
            }
        }
    }

    impl Body for ResponseBody {
        type Data = Bytes;
        type Error = Status;

        fn poll_frame(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
            if self.done {
                return Poll::Ready(None);
            }
            if self
                .deadline
                .as_mut()
                .is_some_and(|sleep| sleep.as_mut().poll(cx).is_ready())
            {
                self.report(&crate::Status::deadline_exceeded());
                self.finish();
                return Poll::Ready(Some(Err(Status::deadline_exceeded("deadline exceeded"))));
            }
            if let Some(error) = &mut self.upload_error {
                match Pin::new(error).poll(cx) {
                    Poll::Ready(Ok(error)) => {
                        self.upload_error = None;
                        match error {
                            UploadError::Transport(error) => {
                                self.transport_upload_error = Some(error);
                            }
                            UploadError::Local(error) => {
                                self.report(&crate::Status::new(
                                    crate::Code::from_i32(error.code() as i32),
                                    error.message().to_owned(),
                                ));
                                self.finish();
                                return Poll::Ready(Some(Err(error)));
                            }
                        }
                    }
                    Poll::Ready(Err(_)) => self.upload_error = None,
                    Poll::Pending => {}
                }
            }
            if !self.data_done {
                match self.recv.poll_data_released(cx) {
                    Poll::Pending => return self.upload_failure(),
                    Poll::Ready(Some(Ok(bytes))) => {
                        return Poll::Ready(Some(Ok(Frame::data(bytes))));
                    }
                    Poll::Ready(Some(Err(error))) => {
                        let error = crate::Status::from_h2_post_dispatch(error);
                        self.report(&error);
                        self.finish();
                        return Poll::Ready(Some(Err(status(error))));
                    }
                    Poll::Ready(None) => self.data_done = true,
                }
            }
            match self.recv.poll_trailers(cx) {
                Poll::Pending => self.upload_failure(),
                Poll::Ready(trailers) => {
                    let terminal_status = match &trailers {
                        Ok(Some(trailers)) => crate::wire::status_from(trailers, None),
                        Ok(None) => self
                            .initial_status
                            .clone()
                            .unwrap_or_else(|| crate::Status::unknown("missing grpc-status")),
                        Err(error) => crate::Status::unavailable(error.to_string()),
                    };
                    if terminal_status.code() == crate::Code::Ok
                        && self.transport_upload_error.is_some()
                    {
                        // A successful response cannot acknowledge an upload
                        // that failed before its declared end of stream.
                        return self.upload_failure();
                    }
                    let metadata = trailers.as_ref().ok().and_then(Option::as_ref);
                    self.report_end(&terminal_status, metadata);
                    if trailers.is_ok() {
                        self.finish_complete();
                    } else {
                        self.finish();
                    }
                    Poll::Ready(match trailers {
                        Ok(Some(trailers)) => Some(Ok(Frame::trailers(trailers))),
                        Ok(None) => None,
                        Err(error) => {
                            Some(Err(status(crate::Status::from_h2_post_dispatch(error))))
                        }
                    })
                }
            }
        }

        fn is_end_stream(&self) -> bool {
            self.done
        }
    }

    impl Drop for ResponseBody {
        fn drop(&mut self) {
            if let Some(status) = self.initial_status.clone() {
                self.report(&status);
            } else if !self.done {
                self.report(&crate::Status::cancelled());
            }
        }
    }
}
