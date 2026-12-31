//! Response metadata, interceptor settings and conversion to response parts.

use super::{HttpStr, MessageLimits, Metadata, Status, diagnostic_identity, split_path};
use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

/// Metadata carried on both local and received responses.
#[derive(Clone)]
struct ResponseHead {
    metadata: Metadata,
    trailers: Metadata,
    compress: Option<bool>,
    encoding: Option<String>,
    path: Option<HttpStr>,
    extensions: http::Extensions,
    diagnostic_config: Option<crate::telemetry::DiagnosticConfig>,
}

/// Settings observed by the server response interceptor and any retained parts.
#[derive(Clone, Copy)]
pub(crate) struct ResponsePolicy {
    pub(crate) wire: crate::config::Wire,
    pub(crate) compresses_outbound: bool,
    pub(crate) accepts_gzip: bool,
    pub(crate) deadline: Option<tokio::time::Instant>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) peer_timeout: Option<Duration>,
    pub(crate) rpc_timeout: Option<Duration>,
}

/// A successful RPC reply with initial metadata and trailers.
///
/// Use [`Self::metadata`] for headers sent before the message and
/// [`Self::trailers`] for metadata sent on success. Attach error metadata
/// to the [`Status`] instead.
///
/// ```
/// use pbrs_grpc::Response;
///
/// let mut response = Response::new(42);
/// response.metadata_mut().insert("x-cache", "miss")?;
/// response.trailers_mut().insert("x-rows-scanned", "17")?;
/// assert_eq!(response.trailers().get("x-rows-scanned"), Some("17"));
/// # Ok::<(), pbrs_grpc::Status>(())
/// ```
///
/// [`Self::extensions`] holds local typed values. On the server, a
/// [`crate::ResponseInterceptor`] also sees the call's deadline, limits
/// and compression policy. On new and received replies these server settings are absent,
/// with compression flags set to `false` and the gzip level at its default.
#[derive(Clone)]
pub struct Response<T> {
    message: T,
    head: ResponseHead,
    // Only a response rebuilt from captured interceptor parts keeps the
    // policy. Ordinary replies never allocate it.
    policy: Option<Box<ResponsePolicy>>,
    diagnostic_payload: bool,
}

/// A response with empty metadata, as from [`Response::new`]. A handler can
/// return `Ok(reply.into())`.
impl<T> From<T> for Response<T> {
    fn from(message: T) -> Self {
        Self::new(message)
    }
}

impl<T> Response<T> {
    /// Wrap a message with empty metadata and trailers.
    #[must_use]
    pub fn new(message: T) -> Self {
        Self::from_headers(message, Metadata::new(), Metadata::new(), None)
    }

    fn from_headers(
        message: T,
        metadata: Metadata,
        trailers: Metadata,
        compress: Option<bool>,
    ) -> Self {
        Self {
            message,
            head: ResponseHead {
                metadata,
                trailers,
                compress,
                encoding: None,
                path: None,
                extensions: http::Extensions::new(),
                diagnostic_config: None,
            },
            policy: None,
            diagnostic_payload: false,
        }
    }

    /// Take the message, discarding headers, trailers and local state.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.message
    }

    /// Split the message from its [`ResponseParts`].
    ///
    /// The parts retain the diagnostic configuration. The local
    /// [`Self::allow_diagnostic_payload`] flag resets on reassembly.
    #[must_use]
    pub fn into_message_and_parts(self) -> (T, ResponseParts) {
        (
            self.message,
            ResponseParts {
                head: self.head,
                policy: self.policy.map(|policy| *policy),
            },
        )
    }

    /// Wrap a message in previously saved [`ResponseParts`].
    #[must_use]
    pub fn from_message_and_parts(message: T, parts: ResponseParts) -> Self {
        Self {
            message,
            head: parts.head,
            policy: parts.policy.map(Box::new),
            diagnostic_payload: false,
        }
    }

    /// Borrow the message.
    #[must_use]
    pub fn get_ref(&self) -> &T {
        &self.message
    }

    /// Mutably borrow the message.
    pub fn get_mut(&mut self) -> &mut T {
        &mut self.message
    }

    /// Transform the message, preserving its [`ResponseParts`].
    ///
    /// As with [`Self::into_message_and_parts`], the local diagnostic payload
    /// flag resets to its default.
    #[must_use]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Response<U> {
        Response {
            message: f(self.message),
            head: self.head,
            policy: self.policy,
            diagnostic_payload: false,
        }
    }

    /// Initial response metadata, sent before the message.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.head.metadata
    }

    /// Edit the initial response metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.head.metadata
    }

    /// Custom trailers sent with the final successful status.
    ///
    /// Unary and client-streaming calls return them here. On a response
    /// stream, read [`crate::Streaming::trailers`] after the last message.
    /// Binary trailers stay separate from the initial headers.
    #[must_use]
    pub fn trailers(&self) -> &Metadata {
        &self.head.trailers
    }

    /// Edit the trailers sent on success. For errors use [`Status::metadata_mut`].
    pub fn trailers_mut(&mut self) -> &mut Metadata {
        &mut self.head.trailers
    }

    /// Allow [`fmt::Debug`] to show the payload. It is redacted by default.
    ///
    /// An explicit [diagnostic configuration](Self::set_diagnostic_config)
    /// takes precedence over this flag.
    pub fn allow_diagnostic_payload(&mut self, allow: bool) -> &mut Self {
        self.diagnostic_payload = allow;
        self
    }

    /// Builder form of [`Self::allow_diagnostic_payload`].
    #[must_use]
    pub fn with_diagnostic_payload(mut self, allow: bool) -> Self {
        self.diagnostic_payload = allow;
        self
    }

    /// Set the diagnostic policy for this response.
    pub fn set_diagnostic_config(
        &mut self,
        config: crate::telemetry::DiagnosticConfig,
    ) -> &mut Self {
        self.head.diagnostic_config = Some(config);
        self
    }

    /// Builder form of [`Self::set_diagnostic_config`].
    #[must_use]
    pub fn with_diagnostic_config(mut self, config: crate::telemetry::DiagnosticConfig) -> Self {
        self.head.diagnostic_config = Some(config);
        self
    }

    /// Whether [`fmt::Debug`] may display the payload.
    #[must_use]
    pub fn is_diagnostic_payload_allowed(&self) -> bool {
        if let Some(config) = &self.head.diagnostic_config {
            config.is_payload_allowed()
        } else {
            self.diagnostic_payload
        }
    }

    /// Typed values local to this side of the RPC.
    ///
    /// A server [`crate::ResponseInterceptor`] can read extensions and set
    /// [`Self::metadata`] for the client. A received response starts with
    /// empty extensions until a local hook such as [`crate::Channel::on_response`]
    /// adds them.
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        &self.head.extensions
    }

    /// Edit the response's local extensions.
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        &mut self.head.extensions
    }

    /// Choose whether to compress the reply. An explicit `false` overrides
    /// [`crate::Server::send_compressed`]. The server negotiates an encoding
    /// the client accepts and advertises it in `grpc-encoding`.
    ///
    /// To mix compressed and plain messages, leave server-wide compression
    /// off and set this to `true` on the stream. Use
    /// [`crate::StreamSender::send_compressed`] for selected messages.
    /// Ordinary [`crate::StreamSender::send`] follows the server default.
    pub fn set_compress(&mut self, compress: bool) {
        self.head.compress = Some(compress);
    }

    /// Remove the compression override so the server default can apply.
    pub fn clear_compress(&mut self) {
        self.head.compress = None;
    }

    /// The requested compression setting, or `false` when unset.
    ///
    /// On received replies this returns [`Self::compressed`].
    #[must_use]
    pub fn compress(&self) -> bool {
        self.head.compress.unwrap_or(false)
    }

    /// Whether a compression setting or received flag is present, including
    /// an explicit `false`.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.head.compress.is_some()
    }

    /// Whether the received response message was compressed.
    ///
    /// For streams, inspect each [`crate::Framed`] item. On a response being
    /// built, this reports the [requested setting](Self::compress).
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.head.compress.unwrap_or(false)
    }

    /// The `grpc-encoding` advertised on a received reply.
    ///
    /// Returns `None` for identity or a locally built reply. Individual
    /// messages can still be uncompressed when an encoding is present.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.head.encoding.as_deref()
    }

    /// The gRPC method path, such as `/helloworld.Greeter/SayHello`.
    ///
    /// Server response interceptors and successful client calls see the
    /// path. A newly built response has none.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.head.path.as_deref()
    }

    /// The service name in [`Self::path`]. See [`crate::Request::service`].
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method name in [`Self::path`]. See [`crate::Request::method`].
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).1)
    }

    pub(crate) fn with_static_path(mut self, path: &'static str) -> Self {
        self.head.path = Some(Cow::Borrowed(path));
        self
    }

    /// The server's gzip level during response interception. New and
    /// received responses use [`crate::DEFAULT_GZIP_COMPRESSION_LEVEL`].
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.policy
            .as_ref()
            .map_or(crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL, |p| {
                p.wire.gzip_level
            })
    }

    /// Whether the server enables compression by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.policy.as_ref().is_some_and(|p| p.compresses_outbound)
    }

    /// Whether the client advertised support for gzip responses.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.policy.as_ref().is_some_and(|p| p.accepts_gzip)
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.policy.as_ref().is_some_and(|p| p.wire.accept_gzip)
    }

    /// The server's absolute deadline, if any, while intercepting the reply.
    ///
    /// It remains in force during the write. New and received responses
    /// have no server deadline.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.policy.as_ref().and_then(|p| p.deadline)
    }

    /// The server's effective timeout at dispatch, if any. Use
    /// [`Self::deadline`] to compute the time remaining during a write.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.policy.as_ref().and_then(|p| p.timeout)
    }

    /// The client's original `grpc-timeout`, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.policy.as_ref().and_then(|p| p.peer_timeout)
    }

    /// The configured server timeout, before any client or interceptor limits.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.policy.as_ref().and_then(|p| p.rpc_timeout)
    }

    /// Server message limits during response interception, otherwise `None`.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.policy.as_ref().map(|p| p.wire.limits)
    }

    /// Keep the server policy on the stack while the hook runs. Only the
    /// message and mutable headers are needed to write the response.
    pub(crate) fn intercept_server(
        mut self,
        hook: &dyn crate::ResponseInterceptor,
        path: Option<HttpStr>,
        policy: ResponsePolicy,
    ) -> Result<Self, Status> {
        self.head.path = path;
        let mut parts = ResponseParts {
            head: self.head,
            policy: Some(policy),
        };
        hook.intercept(&mut parts)?;
        Ok(Self {
            message: self.message,
            head: parts.head,
            policy: None,
            diagnostic_payload: false,
        })
    }

    /// The server's HTTP/2 send buffer threshold in bytes during response
    /// interception, otherwise `None`.
    #[must_use]
    pub fn send_buffer_size(&self) -> Option<usize> {
        self.policy.as_ref().map(|p| p.wire.send_buffer)
    }

    pub(crate) fn from_parts(message: T, metadata: Metadata, trailers: Metadata) -> Self {
        Self::from_parts_compress(message, metadata, trailers, false)
    }

    pub(crate) fn from_parts_compress(
        message: T,
        metadata: Metadata,
        trailers: Metadata,
        compress: bool,
    ) -> Self {
        Self::from_headers(message, metadata, trailers, Some(compress))
    }

    pub(crate) fn with_encoding(mut self, encoding: Option<String>) -> Self {
        self.head.encoding = encoding;
        self
    }

    pub(crate) fn split(self) -> (T, Metadata, Metadata, Option<bool>) {
        (
            self.message,
            self.head.metadata,
            self.head.trailers,
            self.head.compress,
        )
    }
}

/// Metadata and call settings from [`Response::into_message_and_parts`].
///
/// Use [`Response::from_message_and_parts`] to attach a new body. Server
/// response interceptors see the same deadline, timeout and compression
/// policy here as on [`Response`]. Received replies carry no server policy.
#[derive(Clone)]
pub struct ResponseParts {
    head: ResponseHead,
    pub(super) policy: Option<ResponsePolicy>,
}

impl fmt::Debug for ResponseParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let config = self.head.diagnostic_config.as_ref();
        f.debug_struct("ResponseParts")
            .field("metadata", &self.head.metadata)
            .field("trailers", &self.head.trailers)
            .field("compress", &self.head.compress)
            .field(
                "encoding",
                &self
                    .encoding()
                    .map(|value| diagnostic_identity(value, config)),
            )
            .field(
                "path",
                &self.path().map(|value| diagnostic_identity(value, config)),
            )
            .field("gzip_level", &self.gzip_level())
            .field("compresses_outbound", &self.compresses_outbound())
            .field("accepts_gzip", &self.accepts_gzip())
            .field("accepts_compressed", &self.accepts_compressed())
            .field("deadline", &self.deadline())
            .field("timeout", &self.timeout())
            .field("peer_timeout", &self.peer_timeout())
            .field("rpc_timeout", &self.rpc_timeout())
            .field("limits", &self.limits())
            .field("send_buffer_size", &self.send_buffer_size())
            .field("extensions", &self.head.extensions.len())
            .finish()
    }
}

impl ResponseParts {
    /// Initial response metadata.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.head.metadata
    }

    /// Edit the initial response metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.head.metadata
    }

    /// Trailers for a successful response. See [`Response::trailers`].
    #[must_use]
    pub fn trailers(&self) -> &Metadata {
        &self.head.trailers
    }

    /// Edit the trailers sent on success.
    pub fn trailers_mut(&mut self) -> &mut Metadata {
        &mut self.head.trailers
    }

    /// Set the diagnostic policy for these parts and any rebuilt response.
    pub fn set_diagnostic_config(
        &mut self,
        config: crate::telemetry::DiagnosticConfig,
    ) -> &mut Self {
        self.head.diagnostic_config = Some(config);
        self
    }

    /// Builder form of [`Self::set_diagnostic_config`].
    #[must_use]
    pub fn with_diagnostic_config(mut self, config: crate::telemetry::DiagnosticConfig) -> Self {
        self.head.diagnostic_config = Some(config);
        self
    }

    /// The diagnostic configuration, if set.
    #[must_use]
    pub fn diagnostic_config(&self) -> Option<&crate::telemetry::DiagnosticConfig> {
        self.head.diagnostic_config.as_ref()
    }

    /// Set the response compression preference. See [`Response::set_compress`]
    /// for streaming behavior.
    pub fn set_compress(&mut self, compress: bool) {
        self.head.compress = Some(compress);
    }

    /// Remove the compression override so the server default can apply.
    pub fn clear_compress(&mut self) {
        self.head.compress = None;
    }

    /// The compression setting or received flag, or `false` when unset.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.head.compress.unwrap_or(false)
    }

    /// Whether a compression setting or received flag is present.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.head.compress.is_some()
    }

    /// The message's compression flag. See [`Response::compressed`].
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.head.compress.unwrap_or(false)
    }

    /// The received `grpc-encoding`, or `None` for identity or a local reply.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.head.encoding.as_deref()
    }

    /// The gRPC path from [`Response::path`], if available.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.head.path.as_deref()
    }

    /// The service name in [`Self::path`], if present.
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method name in [`Self::path`], if present.
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).1)
    }

    /// The server's gzip level or [`crate::DEFAULT_GZIP_COMPRESSION_LEVEL`].
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.policy
            .as_ref()
            .map_or(crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL, |p| {
                p.wire.gzip_level
            })
    }

    /// Whether the server enables compression by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.policy.as_ref().is_some_and(|p| p.compresses_outbound)
    }

    /// Whether the client advertised gzip support.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.policy.as_ref().is_some_and(|p| p.accepts_gzip)
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.policy.as_ref().is_some_and(|p| p.wire.accept_gzip)
    }

    /// The absolute deadline enforced while the server writes the reply.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.policy.as_ref().and_then(|p| p.deadline)
    }

    /// The server's effective timeout at dispatch, if any.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.policy.as_ref().and_then(|p| p.timeout)
    }

    /// The client's original `grpc-timeout`, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.policy.as_ref().and_then(|p| p.peer_timeout)
    }

    /// The server's configured timeout, if any.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.policy.as_ref().and_then(|p| p.rpc_timeout)
    }

    /// Server message limits, if available.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.policy.as_ref().map(|p| p.wire.limits)
    }

    /// The server's HTTP/2 send buffer threshold in bytes, if available.
    #[must_use]
    pub fn send_buffer_size(&self) -> Option<usize> {
        self.policy.as_ref().map(|p| p.wire.send_buffer)
    }

    /// Local typed values from [`Response::extensions`].
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        &self.head.extensions
    }

    /// Edit the response's local extensions.
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        &mut self.head.extensions
    }
}

impl<T: fmt::Debug> fmt::Debug for Response<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message_display: &dyn fmt::Debug = if self.is_diagnostic_payload_allowed() {
            &self.message
        } else {
            &"[REDACTED]"
        };
        let config = self.head.diagnostic_config.as_ref();
        let path = self.path().map(|value| diagnostic_identity(value, config));
        let service = self
            .service()
            .map(|value| diagnostic_identity(value, config));
        let method = self
            .method()
            .map(|value| diagnostic_identity(value, config));
        let encoding = self
            .encoding()
            .map(|value| diagnostic_identity(value, config));
        f.debug_struct("Response")
            .field("message", message_display)
            .field("metadata", &self.head.metadata)
            .field("trailers", &self.head.trailers)
            .field("compress", &self.head.compress)
            .field("encoding", &encoding)
            .field("path", &path)
            .field("service", &service)
            .field("method", &method)
            .field("gzip_level", &self.gzip_level())
            .field("compresses_outbound", &self.compresses_outbound())
            .field("accepts_gzip", &self.accepts_gzip())
            .field("accepts_compressed", &self.accepts_compressed())
            .field("deadline", &self.deadline())
            .field("timeout", &self.timeout())
            .field("peer_timeout", &self.peer_timeout())
            .field("rpc_timeout", &self.rpc_timeout())
            .field("limits", &self.limits())
            .field("send_buffer_size", &self.send_buffer_size())
            .field("extensions", &self.head.extensions.len())
            .finish()
    }
}

#[cfg(test)]
pub(crate) fn response_policy_fixture(at: tokio::time::Instant) -> ResponsePolicy {
    ResponsePolicy {
        wire: crate::ServerConfig::new().gzip_compression_level(9).wire(),
        compresses_outbound: true,
        accepts_gzip: true,
        deadline: Some(at),
        timeout: Some(Duration::from_secs(5)),
        peer_timeout: Some(Duration::from_secs(30)),
        rpc_timeout: Some(Duration::from_secs(9)),
    }
}
