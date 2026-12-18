//! RPC messages, call settings and cancellable [`Call`] futures.

use crate::limits::MessageLimits;
use crate::metadata::Metadata;
use crate::server::http_name::HttpStr;
use crate::server::{PeerCred, split_path};
use crate::status::Status;
use crate::telemetry::{diagnostic_debug_value, diagnostic_identity};
use crate::tls::PeerIdentity;
use futures_core::future::FusedFuture;
use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

/// Socket addresses for a TCP connection.
///
/// Servers expose these in [request extensions](Request::extensions) as
/// `TcpConnectInfo` for cleartext and `TlsConnectInfo<TcpConnectInfo>` for TLS.
/// You can also use [`Request::local_addr`] and [`Request::remote_addr`] directly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TcpConnectInfo {
    /// Local address of this accepted connection.
    pub local_addr: Option<SocketAddr>,
    /// Remote peer address of this accepted connection.
    pub remote_addr: Option<SocketAddr>,
}

impl TcpConnectInfo {
    /// Local address of this accepted connection.
    #[must_use]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    /// Remote peer address of this accepted connection.
    #[must_use]
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_addr
    }
}

/// Unix socket information in [request extensions](Request::extensions).
///
/// The peer address can be unnamed. [`Request::peer_cred`] exposes the same
/// process credentials when the platform provides them.
#[cfg(unix)]
#[derive(Clone, Debug)]
pub struct UdsConnectInfo {
    /// Peer Unix socket address, when the OS reports one.
    pub peer_addr: Option<Arc<tokio::net::unix::SocketAddr>>,
    /// Peer process credentials, when the OS reports them.
    pub peer_cred: Option<PeerCred>,
}

#[cfg(unix)]
impl UdsConnectInfo {
    /// Peer Unix socket address, when the OS reports one.
    #[must_use]
    pub fn peer_addr(&self) -> Option<Arc<tokio::net::unix::SocketAddr>> {
        self.peer_addr.clone()
    }

    /// Peer process credentials, when the OS reports them.
    #[must_use]
    pub fn peer_cred(&self) -> Option<PeerCred> {
        self.peer_cred
    }
}

/// Connection information for TLS over a transport such as [`TcpConnectInfo`].
///
/// On the built-in TLS transport, the peer identity contains the verified
/// client certificate chain for mutual TLS. It is absent for anonymous clients.
#[derive(Clone, Debug)]
pub struct TlsConnectInfo<T = TcpConnectInfo> {
    inner: T,
    peer_identity: Option<PeerIdentity>,
}

impl<T> TlsConnectInfo<T> {
    /// Wrap transport information with a caller-supplied peer identity.
    #[must_use]
    pub fn new(inner: T, peer_identity: Option<PeerIdentity>) -> Self {
        Self {
            inner,
            peer_identity,
        }
    }

    /// Borrow the underlying transport connect info.
    #[must_use]
    pub fn get_ref(&self) -> &T {
        &self.inner
    }

    /// Mutably borrow the underlying transport connect info.
    pub fn get_mut(&mut self) -> &mut T {
        &mut self.inner
    }

    /// The peer certificate chain, leaf first, if supplied.
    #[must_use]
    pub fn peer_identity(&self) -> Option<&PeerIdentity> {
        self.peer_identity.as_ref()
    }

    /// Alias for [`Self::peer_identity`].
    #[must_use]
    pub fn peer_certs(&self) -> Option<&PeerIdentity> {
        self.peer_identity()
    }
}

pub(crate) fn insert_connect_info(
    map: &mut http::Extensions,
    scheme: Option<&str>,
    remote_addr: Option<SocketAddr>,
    local_addr: Option<SocketAddr>,
    peer_identity: Option<&PeerIdentity>,
) {
    if remote_addr.is_none() && local_addr.is_none() {
        return;
    }
    let tcp = TcpConnectInfo {
        local_addr,
        remote_addr,
    };
    if scheme == Some("https") {
        if map.get::<TlsConnectInfo>().is_none() {
            map.insert(TlsConnectInfo::new(tcp, peer_identity.cloned()));
        }
        return;
    }
    if map.get::<TcpConnectInfo>().is_none() {
        map.insert(tcp);
    }
    #[cfg(feature = "tonic")]
    if map
        .get::<tonic::transport::server::TcpConnectInfo>()
        .is_none()
    {
        map.insert(tonic::transport::server::TcpConnectInfo {
            local_addr,
            remote_addr,
        });
    }
}

/// An RPC message with metadata and call settings.
///
/// On the client, use the setters to override defaults for a single call.
/// The generated method supplies the path.
///
/// ```
/// use pbrs_grpc::Request;
/// use std::time::Duration;
///
/// let mut request = Request::new("payload");
/// request.set_timeout(Duration::from_secs(5));
/// request.metadata_mut().insert("x-tenant", "acme")?;
/// assert_eq!(request.timeout(), Some(Duration::from_secs(5)));
/// # Ok::<(), pbrs_grpc::Status>(())
/// ```
///
/// On the server, a handler sees the incoming [path](Self::path), the
/// enforced [deadline](Self::deadline) and any metadata or typed
/// [extensions](Self::extensions) added by interceptors.
#[derive(Clone)]
pub struct Request<T> {
    pub(crate) message: T,
    pub(crate) metadata: Metadata,
    timeout: Option<Duration>,
    pub(crate) compress: Option<bool>,
    compressed: bool,
    remote_addr: Option<SocketAddr>,
    local_addr: Option<SocketAddr>,
    peer_identity: Option<PeerIdentity>,
    peer_cred: Option<PeerCred>,
    authority: Option<HttpStr>,
    scheme: Option<HttpStr>,
    path: Option<HttpStr>,
    deadline: Option<tokio::time::Instant>,
    wait_for_ready: Option<bool>,
    limits: Option<MessageLimits>,
    peer_timeout: Option<Duration>,
    rpc_timeout: Option<Duration>,
    accepts_gzip: bool,
    compresses_outbound: bool,
    gzip_level: u32,
    accepts_compressed: bool,
    concurrent_rpc_limit: Option<usize>,
    send_buffer_size: usize,
    encoding: Option<String>,
    cancel: Option<Arc<crate::server::drain::CancelFlag>>,
    extensions: crate::lazy_ext::LazyExt,
    /// Call-site [`Request::set_user_agent`] / interceptor
    /// [`Outgoing::set_user_agent`] override. `None` uses the channel value.
    pub(crate) user_agent: Option<http::HeaderValue>,
    diagnostic_payload: bool,
    diagnostic_config: Option<crate::telemetry::DiagnosticConfig>,
}

impl<T> Request<T> {
    /// Wrap a message with empty metadata and no per-call overrides.
    #[must_use]
    pub fn new(message: T) -> Self {
        Self {
            message,
            metadata: Metadata::new(),
            timeout: None,
            compress: None,
            compressed: false,
            remote_addr: None,
            local_addr: None,
            peer_identity: None,
            peer_cred: None,
            authority: None,
            scheme: None,
            path: None,
            deadline: None,
            wait_for_ready: None,
            limits: None,
            peer_timeout: None,
            rpc_timeout: None,
            accepts_gzip: false,
            compresses_outbound: false,
            gzip_level: crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL,
            accepts_compressed: true,
            concurrent_rpc_limit: None,
            send_buffer_size: crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE,
            encoding: None,
            cancel: None,
            extensions: crate::lazy_ext::LazyExt::new(),
            user_agent: None,
            diagnostic_payload: false,
            diagnostic_config: None,
        }
    }

    /// Take the message, discarding the rest of the request.
    #[must_use]
    pub fn into_inner(self) -> T {
        self.message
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

    /// Split the message from its [`Parts`].
    ///
    /// The parts retain the diagnostic configuration. The local
    /// [`Self::allow_diagnostic_payload`] flag resets on reassembly.
    #[must_use]
    pub fn into_message_and_parts(self) -> (T, Parts) {
        self.publish_connect_info();
        self.into_parts_inner()
    }

    fn into_parts_inner(self) -> (T, Parts) {
        let extensions = self.extensions.into_inner();
        (
            self.message,
            Parts {
                metadata: self.metadata,
                timeout: self.timeout,
                compress: self.compress,
                compressed: self.compressed,
                remote_addr: self.remote_addr,
                local_addr: self.local_addr,
                peer_identity: self.peer_identity,
                peer_cred: self.peer_cred,
                authority: self.authority,
                scheme: self.scheme,
                path: self.path,
                deadline: self.deadline,
                wait_for_ready: self.wait_for_ready,
                limits: self.limits,
                peer_timeout: self.peer_timeout,
                rpc_timeout: self.rpc_timeout,
                accepts_gzip: self.accepts_gzip,
                compresses_outbound: self.compresses_outbound,
                gzip_level: self.gzip_level,
                accepts_compressed: self.accepts_compressed,
                concurrent_rpc_limit: self.concurrent_rpc_limit,
                send_buffer_size: self.send_buffer_size,
                encoding: self.encoding,
                cancel: self.cancel,
                extensions,
                user_agent: self.user_agent,
                diagnostic_config: self.diagnostic_config,
            },
        )
    }

    /// Wrap a message in previously saved [`Parts`].
    #[must_use]
    pub fn from_message_and_parts<U>(message: U, parts: Parts) -> Request<U> {
        let mut request = Request {
            message,
            metadata: parts.metadata,
            timeout: parts.timeout,
            compress: parts.compress,
            compressed: parts.compressed,
            remote_addr: parts.remote_addr,
            local_addr: parts.local_addr,
            peer_identity: parts.peer_identity,
            peer_cred: parts.peer_cred,
            authority: parts.authority,
            scheme: parts.scheme,
            path: parts.path,
            deadline: parts.deadline,
            wait_for_ready: parts.wait_for_ready,
            limits: parts.limits,
            peer_timeout: parts.peer_timeout,
            rpc_timeout: parts.rpc_timeout,
            accepts_gzip: parts.accepts_gzip,
            compresses_outbound: parts.compresses_outbound,
            gzip_level: parts.gzip_level,
            accepts_compressed: parts.accepts_compressed,
            concurrent_rpc_limit: parts.concurrent_rpc_limit,
            send_buffer_size: parts.send_buffer_size,
            encoding: parts.encoding,
            cancel: parts.cancel,
            extensions: crate::lazy_ext::LazyExt::from_extensions(parts.extensions),
            user_agent: parts.user_agent,
            diagnostic_payload: false,
            diagnostic_config: parts.diagnostic_config,
        };
        request.publish_existing_connect_info();
        request
    }

    /// Transform the message, preserving its [`Parts`].
    ///
    /// As with [`Self::into_message_and_parts`], the local diagnostic payload
    /// flag resets to its default.
    #[must_use]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Request<U> {
        // Both envelopes retain the addresses needed for lazy connect info.
        let (message, parts) = self.into_parts_inner();
        Request::<U>::from_message_and_parts(f(message), parts)
    }

    /// Initial request metadata.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Edit the initial request metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.metadata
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

    /// Set the diagnostic policy for this request and its telemetry context.
    pub fn set_diagnostic_config(
        &mut self,
        config: crate::telemetry::DiagnosticConfig,
    ) -> &mut Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// Builder form of [`Self::set_diagnostic_config`].
    #[must_use]
    pub fn with_diagnostic_config(mut self, config: crate::telemetry::DiagnosticConfig) -> Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// Whether [`fmt::Debug`] may display the payload.
    #[must_use]
    pub fn is_diagnostic_payload_allowed(&self) -> bool {
        if let Some(config) = &self.diagnostic_config {
            config.is_payload_allowed()
        } else {
            self.diagnostic_payload
        }
    }

    /// Build a server telemetry context from the request metadata and
    /// labels. Sensitive headers and payloads are redacted by default.
    #[must_use]
    pub fn telemetry_context(&self) -> crate::telemetry::TelemetryContext<'_> {
        let path = self.path().unwrap_or("");
        let authority = self.authority();
        let labels =
            crate::telemetry::CallLabels::new(path, authority, crate::telemetry::CallRole::Server);
        let mut ctx = crate::telemetry::TelemetryContext::new(labels).with_metadata(&self.metadata);
        if let Some(config) = &self.diagnostic_config {
            ctx = ctx.with_config(config.clone());
        }
        ctx
    }

    /// Set the client's relative timeout for this call (`grpc-timeout`).
    ///
    /// In a server handler, changing this field leaves the enforced
    /// [deadline](Self::deadline) in place.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = Some(timeout);
    }

    /// Remove the relative timeout. A channel or service default can still
    /// supply one when the client dispatches this request.
    pub fn clear_timeout(&mut self) {
        self.timeout = None;
    }

    /// The relative timeout, if set.
    ///
    /// On the server this starts at the effective duration chosen at dispatch
    /// from the client, server and interceptor limits. It does not count down.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// The absolute deadline enforced by the server, if any.
    ///
    /// To forward the remaining budget, set the downstream timeout to
    /// `deadline.saturating_duration_since(tokio::time::Instant::now())`.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.deadline
    }

    /// Choose whether to wait for the channel to connect.
    ///
    /// `false` overrides [`crate::Channel::wait_for_ready`] and lets the call
    /// fail with [`crate::Code::Unavailable`]. When enabling this on a lazy
    /// channel, set a [timeout](Self::set_timeout) so an unreachable peer
    /// cannot leave the call waiting indefinitely.
    pub fn set_wait_for_ready(&mut self, wait: bool) {
        self.wait_for_ready = Some(wait);
    }

    /// Remove the wait-for-ready override so channel defaults can apply.
    pub fn clear_wait_for_ready(&mut self) {
        self.wait_for_ready = None;
    }

    /// The wait-for-ready setting, or `false` when unset.
    #[must_use]
    pub fn wait_for_ready(&self) -> bool {
        self.wait_for_ready.unwrap_or(false)
    }

    /// Whether wait-for-ready was set, including an explicit `false`.
    #[must_use]
    pub fn wait_for_ready_is_set(&self) -> bool {
        self.wait_for_ready.is_some()
    }

    /// Local typed values shared with interceptors.
    ///
    /// On the server these include connection information for supported
    /// transports. Extensions do not travel over the wire.
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        self.publish_connect_info();
        self.extensions.get()
    }

    /// Edit the local values returned by [`Self::extensions`].
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        self.publish_connect_info();
        self.extensions.get_mut()
    }

    /// Enable or disable compression of outgoing request messages for this
    /// call. An explicit `false` overrides [`crate::Channel::send_compressed`].
    pub fn set_compress(&mut self, compress: bool) {
        self.compress = Some(compress);
    }

    /// Remove the compression override so channel defaults can apply.
    pub fn clear_compress(&mut self) {
        self.compress = None;
    }

    /// The outbound compression setting, or `false` when unset.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// Whether compression was set, including an explicit `false`.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.compress.is_some()
    }

    /// The full per-call `user-agent` override, if set and visible as text.
    ///
    /// To inspect the effective value in a client interceptor, use
    /// [`Outgoing::user_agent`].
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.user_agent
            .as_ref()
            .and_then(|value| value.to_str().ok())
    }

    /// Prefix `pbrs-grpc/<version>` in the outgoing `user-agent` header.
    ///
    /// Whitespace is trimmed. A blank prefix selects the built-in value
    /// alone. Invalid HTTP header values return [`crate::Code::InvalidArgument`]
    /// and leave the override unchanged. Client interceptors can replace it.
    /// The transport overwrites any `user-agent` supplied in metadata.
    pub fn set_user_agent(&mut self, prefix: impl AsRef<str>) -> Result<(), Status> {
        self.user_agent = Some(crate::wire::user_agent_value(prefix.as_ref())?);
        Ok(())
    }

    /// Whether the request overrides the channel's `user-agent`.
    #[must_use]
    pub fn user_agent_is_set(&self) -> bool {
        self.user_agent.is_some()
    }

    /// Restore the channel's `user-agent`.
    pub fn clear_user_agent(&mut self) {
        self.user_agent = None;
    }

    /// Whether the received request message was compressed.
    ///
    /// Returns `false` for locally built requests and for streaming inputs.
    /// For client or bidirectional streams, inspect each [`crate::Framed`] item.
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.compressed
    }

    /// The remote socket address, if available on the server.
    #[must_use]
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_addr
    }

    /// The server's local socket address, if supplied by the transport.
    ///
    /// TCP reports the accepted socket's address. Custom transports can
    /// provide one through [`crate::Incoming::peer`].
    #[must_use]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    /// The client certificate chain on a mutual TLS connection.
    ///
    /// Anonymous TLS and cleartext connections have no chain. A custom
    /// transport can supply an identity through [`crate::Incoming::peer`].
    #[must_use]
    pub fn peer_identity(&self) -> Option<&PeerIdentity> {
        self.peer_identity.as_ref()
    }

    /// Unix peer credentials, if the server obtained them from the socket
    /// or from [`crate::Incoming::peer`].
    #[must_use]
    pub fn peer_cred(&self) -> Option<PeerCred> {
        self.peer_cred
    }

    /// The client's original `grpc-timeout` before server and interceptor
    /// limits, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.peer_timeout
    }

    /// The server's [configured timeout](crate::Server::timeout), if any.
    ///
    /// See [`Self::timeout`] for the duration after client and interceptor
    /// limits apply.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.rpc_timeout
    }

    /// Whether the client advertised gzip in `grpc-accept-encoding`.
    ///
    /// This governs support for gzip responses even when the request itself
    /// was uncompressed. Locally built requests return `false`.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.accepts_gzip
    }

    /// Whether the server enables response compression by default.
    ///
    /// The selected encoding still needs peer support.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.compresses_outbound
    }

    /// The server's gzip compression level. New requests use
    /// [`crate::DEFAULT_GZIP_COMPRESSION_LEVEL`].
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.gzip_level
    }

    /// Whether the server accepts compressed requests. Defaults to `true`.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.accepts_compressed
    }

    /// The server's [concurrent RPC limit](crate::Server::max_concurrent_rpcs),
    /// if configured. Excess calls fail with [`crate::Code::ResourceExhausted`]
    /// before reaching the handler.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.concurrent_rpc_limit
    }

    /// The server's HTTP/2 send buffer threshold in bytes.
    ///
    /// This threshold is independent of frame sizes and flow-control windows.
    /// New requests use [`crate::DEFAULT_MAX_SEND_BUFFER_SIZE`].
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.send_buffer_size
    }

    /// The incoming `grpc-encoding` for the call, or `None` for identity
    /// or a locally built request. See [`Self::compressed`] for the flag on
    /// the individual message.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.encoding.as_deref()
    }

    /// Whether this server RPC was cancelled or finished.
    ///
    /// Locally built requests return `false`. Use [`Self::cancelled`] to wait.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|flag| flag.is_cancelled())
    }

    /// Wait for the server RPC to end.
    ///
    /// This resolves on a client reset, deadline expiry, or completion of the
    /// response write. A streaming response stays live after the handler
    /// returns until its stream drains or the call is cancelled.
    ///
    /// The server can drop a pending handler on cancellation. Give spawned
    /// work this owned future so it can stop independently. On a locally
    /// built request the future never resolves.
    #[must_use = "cancelled does nothing unless awaited"]
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + 'static + use<T> {
        crate::server::drain::wait_cancel(self.cancel.clone())
    }

    pub(crate) fn set_cancel(&mut self, flag: Arc<crate::server::drain::CancelFlag>) {
        self.cancel = Some(flag);
    }

    /// The incoming HTTP/2 `:authority`, such as `example.org:443`.
    ///
    /// This is a client-supplied routing value and can differ from TLS SNI.
    #[must_use]
    pub fn authority(&self) -> Option<&str> {
        self.authority.as_deref()
    }

    /// The incoming scheme, usually `http` or `https`.
    ///
    /// Built-in TCP and Unix transports report the transport scheme.
    /// [`crate::Server::serve_connection`] and custom connections without a
    /// scheme from [`crate::Incoming::peer`] can expose a peer-supplied value.
    /// Do not use it as proof of TLS.
    #[must_use]
    pub fn scheme(&self) -> Option<&str> {
        self.scheme.as_deref()
    }

    /// The incoming gRPC path, such as `/helloworld.Greeter/SayHello`.
    ///
    /// New requests have no path. The generated client supplies it at dispatch.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// The service in [`Self::path`], such as `helloworld.Greeter`.
    ///
    /// Returns `None` for an absent path and `Some("")` if it cannot be split.
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method in [`Self::path`], such as `SayHello`.
    ///
    /// Returns `None` for an absent path and `Some("")` if it cannot be split.
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).1)
    }

    /// The server's message limits for this call. Locally built requests
    /// return `None` even when the channel has limits.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.limits
    }

    pub(crate) fn from_metadata(
        message: T,
        metadata: Metadata,
        remote_addr: Option<SocketAddr>,
        local_addr: Option<SocketAddr>,
        peer_identity: Option<PeerIdentity>,
    ) -> Self {
        Self {
            message,
            metadata,
            timeout: None,
            compress: None,
            compressed: false,
            remote_addr,
            local_addr,
            peer_identity,
            peer_cred: None,
            authority: None,
            scheme: None,
            path: None,
            deadline: None,
            wait_for_ready: None,
            limits: None,
            peer_timeout: None,
            rpc_timeout: None,
            accepts_gzip: false,
            compresses_outbound: false,
            gzip_level: crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL,
            accepts_compressed: true,
            concurrent_rpc_limit: None,
            send_buffer_size: crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE,
            encoding: None,
            cancel: None,
            extensions: crate::lazy_ext::LazyExt::new(),
            user_agent: None,
            diagnostic_config: None,
            diagnostic_payload: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_http(
        mut self,
        authority: Option<HttpStr>,
        scheme: Option<HttpStr>,
        path: Option<HttpStr>,
    ) -> Self {
        self.set_http(authority, scheme, path);
        self
    }

    /// Install the HTTP target without moving the request.
    pub(crate) fn set_http(
        &mut self,
        authority: Option<HttpStr>,
        scheme: Option<HttpStr>,
        path: Option<HttpStr>,
    ) {
        self.authority = authority;
        self.scheme = scheme;
        self.path = path;
        self.publish_existing_connect_info();
    }

    pub(crate) fn set_deadline(&mut self, at: tokio::time::Instant) {
        self.deadline = Some(at);
    }

    pub(crate) fn set_peer_cred(&mut self, cred: Option<PeerCred>) {
        self.peer_cred = cred;
    }

    pub(crate) fn set_limits(&mut self, limits: MessageLimits) {
        self.limits = Some(limits);
    }

    pub(crate) fn set_compressed(&mut self, compressed: bool) {
        self.compressed = compressed;
    }

    pub(crate) fn set_peer_timeout(&mut self, timeout: Option<Duration>) {
        self.peer_timeout = timeout;
    }

    pub(crate) fn set_rpc_timeout(&mut self, timeout: Option<Duration>) {
        self.rpc_timeout = timeout;
    }

    pub(crate) fn set_accepts_gzip(&mut self, accepts: bool) {
        self.accepts_gzip = accepts;
    }

    pub(crate) fn set_compresses_outbound(&mut self, gzip: bool) {
        self.compresses_outbound = gzip;
    }

    pub(crate) fn set_gzip_level(&mut self, level: u32) {
        self.gzip_level = level;
    }

    pub(crate) fn set_accepts_compressed(&mut self, accept: bool) {
        self.accepts_compressed = accept;
    }

    pub(crate) fn set_concurrent_rpc_limit(&mut self, n: Option<usize>) {
        self.concurrent_rpc_limit = n;
    }

    pub(crate) fn set_send_buffer_size(&mut self, bytes: usize) {
        self.send_buffer_size = bytes;
    }

    pub(crate) fn set_encoding(&mut self, encoding: Option<String>) {
        self.encoding = encoding;
    }

    pub(crate) fn set_lazy_extensions(&mut self, extensions: crate::lazy_ext::LazyExt) {
        self.extensions = extensions;
        // Context can arrive before set_http installs the transport scheme.
        // Let set_http classify it once, without inventing cleartext TLS info.
        if self.scheme.is_some() {
            self.publish_existing_connect_info();
        }
    }

    // Nonempty user context is moved into its final map. Add transport facts
    // while exclusive, so the first shared lookup never clones user values.
    fn publish_existing_connect_info(&mut self) {
        if let Some(map) = self.extensions.initialized_mut() {
            insert_connect_info(
                map,
                self.scheme.as_deref(),
                self.remote_addr,
                self.local_addr,
                self.peer_identity.as_ref(),
            );
        }
    }

    /// TCP and TLS connect info are derived from the address fields. Handlers
    /// that never read the map do not hash it.
    fn publish_connect_info(&self) {
        let remote_addr = self.remote_addr;
        let local_addr = self.local_addr;
        if remote_addr.is_none() && local_addr.is_none() {
            return;
        }
        let https = self.scheme.as_deref() == Some("https");
        let identity = self.peer_identity.as_ref();
        self.extensions.publish(|map| {
            insert_connect_info(
                map,
                https.then_some("https"),
                remote_addr,
                local_addr,
                identity,
            );
        });
    }

    pub(crate) fn outgoing<'a>(
        &'a mut self,
        path: &'static str,
        authority: &'a str,
        https: bool,
        user_agent: &'a str,
        config: crate::ChannelConfig,
    ) -> Outgoing<'a> {
        Outgoing {
            path,
            authority,
            scheme: if https { "https" } else { "http" },
            channel_user_agent: user_agent,
            user_agent: &mut self.user_agent,
            limits: config.limits(),
            rpc_timeout: config.rpc_timeout(),
            waits_for_ready: config.waits_for_ready(),
            compresses_outbound: config.compresses_outbound(),
            accepts_compressed: config.accepts_compressed(),
            gzip_level: config.gzip_level(),
            concurrent_rpc_limit: config.concurrent_rpc_limit(),
            stream_buffer_size: config.stream_buffer_size(),
            send_buffer_size: config.send_buffer_size(),
            metadata: &mut self.metadata,
            timeout: &mut self.timeout,
            wait_for_ready: &mut self.wait_for_ready,
            compress: &mut self.compress,
            extensions: self.extensions.get_mut(),
            connected: false,
        }
    }
}

/// A client interceptor's view of an outgoing call.
///
/// Interceptors can edit call settings, metadata and extensions without
/// access to the message. Service and channel defaults apply before the
/// first interceptor. Later interceptors see any changes, including
/// settings cleared by earlier interceptors.
///
/// Use [`Self::timeout`] for the current call and [`Self::rpc_timeout`] for
/// the channel default. The `*_is_set` methods detect explicit values,
/// including `false` and values supplied by defaults.
///
/// ```
/// use pbrs_grpc::{Outgoing, Status};
/// use std::time::Duration;
///
/// fn stamp(call: &mut Outgoing<'_>) -> Result<(), Status> {
///     let service = call.service();
///     call.metadata_mut().insert("x-service", service)?;
///     if call.timeout().is_none() {
///         call.set_timeout(Duration::from_secs(5));
///     }
///     Ok(())
/// }
/// ```
pub struct Outgoing<'a> {
    path: &'static str,
    authority: &'a str,
    scheme: &'static str,
    channel_user_agent: &'a str,
    user_agent: &'a mut Option<http::HeaderValue>,
    limits: MessageLimits,
    rpc_timeout: Option<Duration>,
    waits_for_ready: bool,
    compresses_outbound: bool,
    accepts_compressed: bool,
    gzip_level: u32,
    concurrent_rpc_limit: Option<usize>,
    stream_buffer_size: usize,
    send_buffer_size: usize,
    metadata: &'a mut Metadata,
    timeout: &'a mut Option<Duration>,
    wait_for_ready: &'a mut Option<bool>,
    compress: &'a mut Option<bool>,
    extensions: &'a mut http::Extensions,
    connected: bool,
}

impl<'a> Outgoing<'a> {
    pub(crate) fn with_connected(mut self, connected: bool) -> Self {
        self.connected = connected;
        self
    }

    /// The configured channel authority, such as `example.org:443`.
    ///
    /// Interceptors run before load balancing selects an endpoint. Unless
    /// [`crate::Channel::origin`] sets a logical authority, the channel target
    /// shown here can differ from the authority sent on a given attempt.
    /// TLS SNI is configured separately.
    #[must_use]
    pub fn authority(&self) -> &'a str {
        self.authority
    }

    /// The channel's transport scheme (`http` or `https`).
    ///
    /// TLS and [`crate::Channel::https_scheme`] select `https`. A logical
    /// origin can change [`crate::Channel::request_scheme`] on the wire
    /// without changing this value.
    #[must_use]
    pub fn scheme(&self) -> &'static str {
        self.scheme
    }

    /// The full per-call `user-agent`, falling back to the channel value
    /// when the override is absent or cannot be represented as visible text.
    #[must_use]
    pub fn user_agent(&self) -> Cow<'a, str> {
        match self
            .user_agent
            .as_ref()
            .and_then(|value| value.to_str().ok())
        {
            Some(text) => Cow::Owned(text.to_owned()),
            None => Cow::Borrowed(self.channel_user_agent),
        }
    }

    /// Set the `user-agent` prefix for this call, replacing any earlier
    /// override. See [`Request::set_user_agent`] for formatting and errors.
    pub fn set_user_agent(&mut self, prefix: impl AsRef<str>) -> Result<(), Status> {
        *self.user_agent = Some(crate::wire::user_agent_value(prefix.as_ref())?);
        Ok(())
    }

    /// Whether a caller or interceptor supplied a `user-agent` override.
    #[must_use]
    pub fn user_agent_is_set(&self) -> bool {
        self.user_agent.is_some()
    }

    /// Restore the channel's `user-agent`.
    pub fn clear_user_agent(&mut self) {
        *self.user_agent = None;
    }

    /// The channel's send and receive message limits.
    #[must_use]
    pub fn limits(&self) -> MessageLimits {
        self.limits
    }

    /// The channel's [default timeout](crate::Channel::timeout), even when
    /// the call's [timeout](Self::timeout) has been changed or cleared.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.rpc_timeout
    }

    /// The channel's default for [`Self::wait_for_ready`].
    #[must_use]
    pub fn waits_for_ready(&self) -> bool {
        self.waits_for_ready
    }

    /// The channel's default for compressing outgoing requests.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.compresses_outbound
    }

    /// Whether the channel accepts compressed responses.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.accepts_compressed
    }

    /// The channel's gzip compression level.
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.gzip_level
    }

    /// The channel's optional limit on concurrent RPCs.
    ///
    /// Excess calls fail with [`crate::Code::ResourceExhausted`]. The HTTP/2
    /// stream limit can separately make a call wait for a free stream.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.concurrent_rpc_limit
    }

    /// The channel's queue capacity in messages for client and bidirectional
    /// request streams. Received messages are decoded inline.
    #[must_use]
    pub fn stream_buffer_size(&self) -> usize {
        self.stream_buffer_size
    }

    /// The channel's HTTP/2 send buffer threshold in bytes, independent of
    /// frame sizes and flow-control windows.
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.send_buffer_size
    }

    /// The gRPC method path, such as `/helloworld.Greeter/SayHello`.
    #[must_use]
    pub fn path(&self) -> &'static str {
        self.path
    }

    /// The service name in [`Self::path`], or `""` if it cannot be split.
    #[must_use]
    pub fn service(&self) -> &'static str {
        split_path(self.path).0
    }

    /// The method name in [`Self::path`], or `""` if it cannot be split.
    #[must_use]
    pub fn method(&self) -> &'static str {
        split_path(self.path).1
    }

    /// Outgoing request metadata.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        self.metadata
    }

    /// Edit the metadata before the request is sent.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        self.metadata
    }

    /// The current call timeout, including any defaults and earlier edits.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        *self.timeout
    }

    /// Compute the deadline from now and the current [`Self::timeout`].
    ///
    /// Returns `None` if the timeout is unset or exceeds the clock's range.
    /// The relative timeout is preserved in either case.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        crate::timeout::deadline_from(*self.timeout)
    }

    /// Set the relative timeout for this call.
    pub fn set_timeout(&mut self, timeout: Duration) {
        *self.timeout = Some(timeout);
    }

    /// Clear the timeout, including any default already applied. A later
    /// interceptor can set a new one.
    pub fn clear_timeout(&mut self) {
        *self.timeout = None;
    }

    /// Whether this call waits for a connection. Defaults to `false`.
    #[must_use]
    pub fn wait_for_ready(&self) -> bool {
        self.wait_for_ready.unwrap_or(false)
    }

    /// Whether wait-for-ready is set, including an explicit `false`.
    #[must_use]
    pub fn wait_for_ready_is_set(&self) -> bool {
        self.wait_for_ready.is_some()
    }

    /// Choose whether to wait for a connection. Pair `true` with a
    /// [timeout](Self::set_timeout) to bound the wait.
    pub fn set_wait_for_ready(&mut self, wait: bool) {
        *self.wait_for_ready = Some(wait);
    }

    /// Clear wait-for-ready, including any default already applied. A later
    /// interceptor can set it again.
    pub fn clear_wait_for_ready(&mut self) {
        *self.wait_for_ready = None;
    }

    /// Whether the channel had a live connection when this interceptor ran.
    ///
    /// This snapshot can change before the call starts. On a pool, any
    /// connected slot counts.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.connected
    }

    /// Whether to compress outgoing messages. Defaults to `false`.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// Whether compression is set, including an explicit `false`.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.compress.is_some()
    }

    /// Enable or disable compression for this call's request messages.
    pub fn set_compress(&mut self, compress: bool) {
        *self.compress = Some(compress);
    }

    /// Clear the compression setting, including any default already applied.
    /// A later interceptor can set it again.
    pub fn clear_compress(&mut self) {
        *self.compress = None;
    }

    /// Local typed values supplied by the caller and earlier interceptors.
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        self.extensions
    }

    /// Edit the local extensions shared with later interceptors.
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        self.extensions
    }
}

impl fmt::Debug for Outgoing<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outgoing")
            .field("path", &self.path)
            .field("service", &split_path(self.path).0)
            .field("method", &split_path(self.path).1)
            .field("authority", &diagnostic_identity(self.authority, None))
            .field("scheme", &self.scheme)
            .field(
                "user_agent",
                &diagnostic_identity(self.user_agent().as_ref(), None),
            )
            .field("limits", &self.limits)
            .field("rpc_timeout", &self.rpc_timeout)
            .field("waits_for_ready", &self.waits_for_ready)
            .field("compresses_outbound", &self.compresses_outbound)
            .field("accepts_compressed", &self.accepts_compressed)
            .field("gzip_level", &self.gzip_level)
            .field("concurrent_rpc_limit", &self.concurrent_rpc_limit)
            .field("stream_buffer_size", &self.stream_buffer_size)
            .field("send_buffer_size", &self.send_buffer_size)
            .field("metadata", &self.metadata)
            .field("timeout", &self.timeout)
            .field("deadline", &self.deadline())
            .field("wait_for_ready", &self.wait_for_ready)
            .field("connected", &self.connected)
            .field("compress", &self.compress)
            .field("extensions", &self.extensions.len())
            .finish_non_exhaustive()
    }
}

impl<T: fmt::Debug> fmt::Debug for Request<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message_display: &dyn fmt::Debug = if self.is_diagnostic_payload_allowed() {
            &self.message
        } else {
            &"[REDACTED]"
        };
        let config = self.diagnostic_config.as_ref();
        let authority = self
            .authority()
            .map(|value| diagnostic_identity(value, config));
        let path = self.path().map(|value| diagnostic_identity(value, config));
        let service = self
            .service()
            .map(|value| diagnostic_identity(value, config));
        let method = self
            .method()
            .map(|value| diagnostic_identity(value, config));
        let scheme = self
            .scheme()
            .map(|value| diagnostic_identity(value, config));
        let encoding = self
            .encoding()
            .map(|value| diagnostic_identity(value, config));
        let user_agent = self
            .user_agent()
            .map(|value| diagnostic_identity(value, config));
        f.debug_struct("Request")
            .field("message", message_display)
            .field("metadata", &self.metadata)
            .field("timeout", &self.timeout)
            .field("deadline", &self.deadline)
            .field("compress", &self.compress)
            .field("compressed", &self.compressed)
            .field(
                "remote_addr",
                &self
                    .remote_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "local_addr",
                &self
                    .local_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_identity",
                &self
                    .peer_identity
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_cred",
                &self
                    .peer_cred
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field("authority", &authority)
            .field("scheme", &scheme)
            .field("path", &path)
            .field("service", &service)
            .field("method", &method)
            .field("wait_for_ready", &self.wait_for_ready)
            .field("limits", &self.limits)
            .field("peer_timeout", &self.peer_timeout)
            .field("rpc_timeout", &self.rpc_timeout)
            .field("accepts_gzip", &self.accepts_gzip)
            .field("compresses_outbound", &self.compresses_outbound)
            .field("gzip_level", &self.gzip_level)
            .field("accepts_compressed", &self.accepts_compressed)
            .field("concurrent_rpc_limit", &self.concurrent_rpc_limit)
            .field("send_buffer_size", &self.send_buffer_size)
            .field("encoding", &encoding)
            .field("cancelled", &self.is_cancelled())
            .field("extensions", &self.extensions.len())
            .field("user_agent", &user_agent)
            .finish_non_exhaustive()
    }
}

/// Everything in a [`Request`] except the message and its local diagnostic
/// payload flag.
///
/// [`Request::into_message_and_parts`] preserves the RPC's deadline,
/// cancellation signal, metadata, extensions and call settings. Reuse
/// them with [`Request::from_message_and_parts`] or use [`Request::map`]
/// when only the message changes.
///
/// ```
/// use pbrs_grpc::Request;
///
/// let request = Request::new("items");
/// let (name, mut parts) = request.into_message_and_parts();
/// parts.set_wait_for_ready(true);
/// let request = Request::<String>::from_message_and_parts(name.to_owned(), parts);
/// assert!(request.wait_for_ready());
/// ```
#[derive(Clone)]
pub struct Parts {
    metadata: Metadata,
    timeout: Option<Duration>,
    compress: Option<bool>,
    compressed: bool,
    remote_addr: Option<SocketAddr>,
    local_addr: Option<SocketAddr>,
    peer_identity: Option<PeerIdentity>,
    peer_cred: Option<PeerCred>,
    authority: Option<HttpStr>,
    scheme: Option<HttpStr>,
    path: Option<HttpStr>,
    deadline: Option<tokio::time::Instant>,
    wait_for_ready: Option<bool>,
    limits: Option<MessageLimits>,
    peer_timeout: Option<Duration>,
    rpc_timeout: Option<Duration>,
    accepts_gzip: bool,
    compresses_outbound: bool,
    gzip_level: u32,
    accepts_compressed: bool,
    concurrent_rpc_limit: Option<usize>,
    send_buffer_size: usize,
    encoding: Option<String>,
    cancel: Option<Arc<crate::server::drain::CancelFlag>>,
    extensions: http::Extensions,
    user_agent: Option<http::HeaderValue>,
    diagnostic_config: Option<crate::telemetry::DiagnosticConfig>,
}

impl Parts {
    /// Initial request metadata.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Edit the initial request metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.metadata
    }

    /// Set the diagnostic policy for these parts and any rebuilt request.
    pub fn set_diagnostic_config(
        &mut self,
        config: crate::telemetry::DiagnosticConfig,
    ) -> &mut Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// Builder form of [`Self::set_diagnostic_config`].
    #[must_use]
    pub fn with_diagnostic_config(mut self, config: crate::telemetry::DiagnosticConfig) -> Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// The diagnostic configuration, if set.
    #[must_use]
    pub fn diagnostic_config(&self) -> Option<&crate::telemetry::DiagnosticConfig> {
        self.diagnostic_config.as_ref()
    }

    /// Build a server telemetry context from the request metadata and labels.
    #[must_use]
    pub fn telemetry_context(&self) -> crate::telemetry::TelemetryContext<'_> {
        let path = self.path().unwrap_or("");
        let authority = self.authority();
        let labels =
            crate::telemetry::CallLabels::new(path, authority, crate::telemetry::CallRole::Server);
        let mut ctx = crate::telemetry::TelemetryContext::new(labels).with_metadata(&self.metadata);
        if let Some(config) = &self.diagnostic_config {
            ctx = ctx.with_config(config.clone());
        }
        ctx
    }

    /// The relative timeout. See [`Request::timeout`].
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// Set a relative timeout without changing the server's deadline.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = Some(timeout);
    }

    /// Clear the relative timeout. Client defaults can still apply.
    pub fn clear_timeout(&mut self) {
        self.timeout = None;
    }

    /// The absolute deadline enforced by the server, if any.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.deadline
    }

    /// The outbound compression setting, or `false` when unset.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// Whether the request includes a compression setting.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.compress.is_some()
    }

    /// Enable or disable compression of outgoing request messages.
    pub fn set_compress(&mut self, compress: bool) {
        self.compress = Some(compress);
    }

    /// Remove the request's compression override.
    pub fn clear_compress(&mut self) {
        self.compress = None;
    }

    /// Whether the received request message was compressed.
    /// See [`Request::compressed`] for streaming inputs.
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.compressed
    }

    /// The wait-for-ready setting, or `false` when unset.
    #[must_use]
    pub fn wait_for_ready(&self) -> bool {
        self.wait_for_ready.unwrap_or(false)
    }

    /// Whether the request includes a wait-for-ready setting.
    #[must_use]
    pub fn wait_for_ready_is_set(&self) -> bool {
        self.wait_for_ready.is_some()
    }

    /// Choose whether to wait for a connection. See [`Request::set_wait_for_ready`].
    pub fn set_wait_for_ready(&mut self, wait: bool) {
        self.wait_for_ready = Some(wait);
    }

    /// Remove the wait-for-ready override.
    pub fn clear_wait_for_ready(&mut self) {
        self.wait_for_ready = None;
    }

    /// The full per-call `user-agent` override, if set and visible as text.
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.user_agent
            .as_ref()
            .and_then(|value| value.to_str().ok())
    }

    /// Set a `user-agent` prefix. See [`Request::set_user_agent`] for validation.
    pub fn set_user_agent(&mut self, prefix: impl AsRef<str>) -> Result<(), Status> {
        self.user_agent = Some(crate::wire::user_agent_value(prefix.as_ref())?);
        Ok(())
    }

    /// Whether the request overrides the channel's `user-agent`.
    #[must_use]
    pub fn user_agent_is_set(&self) -> bool {
        self.user_agent.is_some()
    }

    /// Restore the channel's `user-agent`.
    pub fn clear_user_agent(&mut self) {
        self.user_agent = None;
    }

    /// Local typed values from [`Request::extensions`].
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        &self.extensions
    }

    /// Edit the request's local extensions.
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        &mut self.extensions
    }

    /// The remote socket address, if available.
    #[must_use]
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_addr
    }

    /// The server's local socket address, if available.
    #[must_use]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    /// The client certificate chain, if supplied by the transport.
    #[must_use]
    pub fn peer_identity(&self) -> Option<&PeerIdentity> {
        self.peer_identity.as_ref()
    }

    /// Unix peer credentials, if available.
    #[must_use]
    pub fn peer_cred(&self) -> Option<PeerCred> {
        self.peer_cred
    }

    /// The client's original `grpc-timeout`, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.peer_timeout
    }

    /// The configured server timeout, if any.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.rpc_timeout
    }

    /// Whether the client advertised support for gzip responses.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.accepts_gzip
    }

    /// Whether the server enables response compression by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.compresses_outbound
    }

    /// The server's gzip compression level.
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.gzip_level
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.accepts_compressed
    }

    /// The server's concurrent RPC limit, if configured.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.concurrent_rpc_limit
    }

    /// The server's HTTP/2 send buffer threshold in bytes.
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.send_buffer_size
    }

    /// The incoming `grpc-encoding`, or `None` for identity or a local request.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.encoding.as_deref()
    }

    /// Whether the server RPC was cancelled or finished.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|flag| flag.is_cancelled())
    }

    /// Wait for the RPC to end. See [`Request::cancelled`] for timing.
    #[must_use = "cancelled does nothing unless awaited"]
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        crate::server::drain::wait_cancel(self.cancel.clone())
    }

    /// The incoming HTTP/2 `:authority`, if supplied.
    #[must_use]
    pub fn authority(&self) -> Option<&str> {
        self.authority.as_deref()
    }

    /// The incoming scheme. See [`Request::scheme`] before trusting this value.
    #[must_use]
    pub fn scheme(&self) -> Option<&str> {
        self.scheme.as_deref()
    }

    /// The incoming gRPC method path, if present.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// The service name from [`Request::service`].
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method name from [`Request::method`].
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).1)
    }

    /// The server's message limits for the call, if available.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.limits
    }
}

impl fmt::Debug for Parts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let config = self.diagnostic_config.as_ref();
        let authority = self
            .authority()
            .map(|value| diagnostic_identity(value, config));
        let path = self.path().map(|value| diagnostic_identity(value, config));
        let service = self
            .service()
            .map(|value| diagnostic_identity(value, config));
        let method = self
            .method()
            .map(|value| diagnostic_identity(value, config));
        let scheme = self
            .scheme()
            .map(|value| diagnostic_identity(value, config));
        let encoding = self
            .encoding()
            .map(|value| diagnostic_identity(value, config));
        let user_agent = self
            .user_agent()
            .map(|value| diagnostic_identity(value, config));
        f.debug_struct("Parts")
            .field("metadata", &self.metadata)
            .field("timeout", &self.timeout)
            .field("deadline", &self.deadline)
            .field("compress", &self.compress)
            .field("compressed", &self.compressed)
            .field(
                "remote_addr",
                &self
                    .remote_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "local_addr",
                &self
                    .local_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_identity",
                &self
                    .peer_identity
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_cred",
                &self
                    .peer_cred
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field("authority", &authority)
            .field("scheme", &scheme)
            .field("path", &path)
            .field("service", &service)
            .field("method", &method)
            .field("wait_for_ready", &self.wait_for_ready)
            .field("limits", &self.limits)
            .field("peer_timeout", &self.peer_timeout)
            .field("rpc_timeout", &self.rpc_timeout)
            .field("accepts_gzip", &self.accepts_gzip)
            .field("compresses_outbound", &self.compresses_outbound)
            .field("gzip_level", &self.gzip_level)
            .field("accepts_compressed", &self.accepts_compressed)
            .field("concurrent_rpc_limit", &self.concurrent_rpc_limit)
            .field("send_buffer_size", &self.send_buffer_size)
            .field("encoding", &encoding)
            .field("cancelled", &self.is_cancelled())
            .field("extensions", &self.extensions.len())
            .field("user_agent", &user_agent)
            .finish_non_exhaustive()
    }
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
    metadata: Metadata,
    trailers: Metadata,
    compress: Option<bool>,
    encoding: Option<String>,
    path: Option<Cow<'static, str>>,
    gzip_level: u32,
    compresses_outbound: bool,
    accepts_gzip: bool,
    accepts_compressed: bool,
    deadline: Option<tokio::time::Instant>,
    timeout: Option<Duration>,
    peer_timeout: Option<Duration>,
    rpc_timeout: Option<Duration>,
    limits: Option<MessageLimits>,
    send_buffer_size: Option<usize>,
    extensions: http::Extensions,
    diagnostic_payload: bool,
    diagnostic_config: Option<crate::telemetry::DiagnosticConfig>,
}

impl<T> Response<T> {
    /// Wrap a message with empty metadata and trailers.
    #[must_use]
    pub fn new(message: T) -> Self {
        Self {
            message,
            metadata: Metadata::new(),
            trailers: Metadata::new(),
            compress: None,
            encoding: None,
            path: None,
            gzip_level: crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL,
            compresses_outbound: false,
            accepts_gzip: false,
            accepts_compressed: false,
            deadline: None,
            timeout: None,
            peer_timeout: None,
            rpc_timeout: None,
            limits: None,
            send_buffer_size: None,
            extensions: http::Extensions::new(),
            diagnostic_payload: false,
            diagnostic_config: None,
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
                metadata: self.metadata,
                trailers: self.trailers,
                compress: self.compress,
                encoding: self.encoding,
                path: self.path,
                gzip_level: self.gzip_level,
                compresses_outbound: self.compresses_outbound,
                accepts_gzip: self.accepts_gzip,
                accepts_compressed: self.accepts_compressed,
                deadline: self.deadline,
                timeout: self.timeout,
                peer_timeout: self.peer_timeout,
                rpc_timeout: self.rpc_timeout,
                limits: self.limits,
                send_buffer_size: self.send_buffer_size,
                extensions: self.extensions,
                diagnostic_config: self.diagnostic_config,
            },
        )
    }

    /// Wrap a message in previously saved [`ResponseParts`].
    #[must_use]
    pub fn from_message_and_parts(message: T, parts: ResponseParts) -> Self {
        Self {
            message,
            metadata: parts.metadata,
            trailers: parts.trailers,
            compress: parts.compress,
            encoding: parts.encoding,
            path: parts.path,
            gzip_level: parts.gzip_level,
            compresses_outbound: parts.compresses_outbound,
            accepts_gzip: parts.accepts_gzip,
            accepts_compressed: parts.accepts_compressed,
            deadline: parts.deadline,
            timeout: parts.timeout,
            peer_timeout: parts.peer_timeout,
            rpc_timeout: parts.rpc_timeout,
            limits: parts.limits,
            send_buffer_size: parts.send_buffer_size,
            extensions: parts.extensions,
            diagnostic_payload: false,
            diagnostic_config: parts.diagnostic_config,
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
        let (message, parts) = self.into_message_and_parts();
        Response::from_message_and_parts(f(message), parts)
    }

    /// Initial response metadata, sent before the message.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Edit the initial response metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.metadata
    }

    /// Custom trailers sent with the final successful status.
    ///
    /// Unary and client-streaming calls return them here. On a response
    /// stream, read [`crate::Streaming::trailers`] after the last message.
    /// Binary trailers stay separate from the initial headers.
    #[must_use]
    pub fn trailers(&self) -> &Metadata {
        &self.trailers
    }

    /// Edit the trailers sent on success. For errors use [`Status::metadata_mut`].
    pub fn trailers_mut(&mut self) -> &mut Metadata {
        &mut self.trailers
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
        self.diagnostic_config = Some(config);
        self
    }

    /// Builder form of [`Self::set_diagnostic_config`].
    #[must_use]
    pub fn with_diagnostic_config(mut self, config: crate::telemetry::DiagnosticConfig) -> Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// Whether [`fmt::Debug`] may display the payload.
    #[must_use]
    pub fn is_diagnostic_payload_allowed(&self) -> bool {
        if let Some(config) = &self.diagnostic_config {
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
        &self.extensions
    }

    /// Edit the response's local extensions.
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        &mut self.extensions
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
        self.compress = Some(compress);
    }

    /// Remove the compression override so the server default can apply.
    pub fn clear_compress(&mut self) {
        self.compress = None;
    }

    /// The requested compression setting, or `false` when unset.
    ///
    /// On received replies this returns [`Self::compressed`].
    #[must_use]
    pub fn compress(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// Whether a compression setting or received flag is present, including
    /// an explicit `false`.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.compress.is_some()
    }

    /// Whether the received response message was compressed.
    ///
    /// For streams, inspect each [`crate::Framed`] item. On a response being
    /// built, this reports the [requested setting](Self::compress).
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// The `grpc-encoding` advertised on a received reply.
    ///
    /// Returns `None` for identity or a locally built reply. Individual
    /// messages can still be uncompressed when an encoding is present.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.encoding.as_deref()
    }

    /// The gRPC method path, such as `/helloworld.Greeter/SayHello`.
    ///
    /// Server response interceptors and successful client calls see the
    /// path. A newly built response has none.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// The service name in [`Self::path`]. See [`Request::service`].
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method name in [`Self::path`]. See [`Request::method`].
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).1)
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_path(mut self, path: Option<String>) -> Self {
        self.path = path.map(Cow::Owned);
        self
    }

    pub(crate) fn with_static_path(mut self, path: &'static str) -> Self {
        self.path = Some(Cow::Borrowed(path));
        self
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_gzip_level(mut self, gzip_level: u32) -> Self {
        self.gzip_level = gzip_level;
        self
    }

    /// The server's gzip level during response interception. New and
    /// received responses use [`crate::DEFAULT_GZIP_COMPRESSION_LEVEL`].
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.gzip_level
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_compresses_outbound(mut self, compresses_outbound: bool) -> Self {
        self.compresses_outbound = compresses_outbound;
        self
    }

    /// Whether the server enables compression by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.compresses_outbound
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_accepts_gzip(mut self, accepts_gzip: bool) -> Self {
        self.accepts_gzip = accepts_gzip;
        self
    }

    /// Whether the client advertised support for gzip responses.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.accepts_gzip
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_accepts_compressed(mut self, accepts_compressed: bool) -> Self {
        self.accepts_compressed = accepts_compressed;
        self
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.accepts_compressed
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_deadline(mut self, deadline: Option<tokio::time::Instant>) -> Self {
        self.deadline = deadline;
        self
    }

    /// The server's absolute deadline, if any, while intercepting the reply.
    ///
    /// It remains in force during the write. New and received responses
    /// have no server deadline.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.deadline
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    /// The server's effective timeout at dispatch, if any. Use
    /// [`Self::deadline`] to compute the time remaining during a write.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_peer_timeout(mut self, peer_timeout: Option<Duration>) -> Self {
        self.peer_timeout = peer_timeout;
        self
    }

    /// The client's original `grpc-timeout`, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.peer_timeout
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_rpc_timeout(mut self, rpc_timeout: Option<Duration>) -> Self {
        self.rpc_timeout = rpc_timeout;
        self
    }

    /// The configured server timeout, before any client or interceptor limits.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.rpc_timeout
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_limits(mut self, limits: Option<MessageLimits>) -> Self {
        self.limits = limits;
        self
    }

    /// Server message limits during response interception, otherwise `None`.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.limits
    }

    #[allow(
        dead_code,
        reason = "unit tests chain this; RPC stamping uses apply_outbound"
    )]
    pub(crate) fn with_send_buffer_size(mut self, send_buffer_size: Option<usize>) -> Self {
        self.send_buffer_size = send_buffer_size;
        self
    }

    /// Attach the server's call settings before invoking the response interceptor.
    #[inline]
    #[allow(
        clippy::too_many_arguments,
        reason = "stamp the existing outbound overlays in place without moving response maps"
    )]
    pub(crate) fn apply_outbound(
        &mut self,
        path: Option<HttpStr>,
        gzip_level: u32,
        compresses_outbound: bool,
        accepts_gzip: bool,
        accepts_compressed: bool,
        deadline: Option<tokio::time::Instant>,
        timeout: Option<Duration>,
        peer_timeout: Option<Duration>,
        rpc_timeout: Option<Duration>,
        limits: Option<MessageLimits>,
        send_buffer_size: Option<usize>,
    ) {
        self.path = path;
        self.gzip_level = gzip_level;
        self.compresses_outbound = compresses_outbound;
        self.accepts_gzip = accepts_gzip;
        self.accepts_compressed = accepts_compressed;
        self.deadline = deadline;
        self.timeout = timeout;
        self.peer_timeout = peer_timeout;
        self.rpc_timeout = rpc_timeout;
        self.limits = limits;
        self.send_buffer_size = send_buffer_size;
    }

    /// The server's HTTP/2 send buffer threshold in bytes during response
    /// interception, otherwise `None`.
    #[must_use]
    pub fn send_buffer_size(&self) -> Option<usize> {
        self.send_buffer_size
    }

    pub(crate) fn from_parts(message: T, metadata: Metadata, trailers: Metadata) -> Self {
        Self {
            message,
            metadata,
            trailers,
            compress: Some(false),
            encoding: None,
            path: None,
            gzip_level: crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL,
            compresses_outbound: false,
            accepts_gzip: false,
            accepts_compressed: false,
            deadline: None,
            timeout: None,
            peer_timeout: None,
            rpc_timeout: None,
            limits: None,
            send_buffer_size: None,
            extensions: http::Extensions::new(),
            diagnostic_payload: false,
            diagnostic_config: None,
        }
    }

    pub(crate) fn from_parts_compress(
        message: T,
        metadata: Metadata,
        trailers: Metadata,
        compress: bool,
    ) -> Self {
        Self {
            message,
            metadata,
            trailers,
            compress: Some(compress),
            encoding: None,
            path: None,
            gzip_level: crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL,
            compresses_outbound: false,
            accepts_gzip: false,
            accepts_compressed: false,
            deadline: None,
            timeout: None,
            peer_timeout: None,
            rpc_timeout: None,
            limits: None,
            send_buffer_size: None,
            extensions: http::Extensions::new(),
            diagnostic_payload: false,
            diagnostic_config: None,
        }
    }

    pub(crate) fn with_encoding(mut self, encoding: Option<String>) -> Self {
        self.encoding = encoding;
        self
    }

    pub(crate) fn split(self) -> (T, Metadata, Metadata, Option<bool>) {
        let (message, parts) = self.into_message_and_parts();
        (message, parts.metadata, parts.trailers, parts.compress)
    }
}

/// Metadata and call settings from [`Response::into_message_and_parts`].
///
/// Use [`Response::from_message_and_parts`] to attach a new body. Server
/// response interceptors see the same deadline, timeout and compression
/// policy here as on [`Response`]. Received replies carry no server policy.
#[derive(Clone)]
pub struct ResponseParts {
    metadata: Metadata,
    trailers: Metadata,
    compress: Option<bool>,
    encoding: Option<String>,
    path: Option<Cow<'static, str>>,
    gzip_level: u32,
    compresses_outbound: bool,
    accepts_gzip: bool,
    accepts_compressed: bool,
    deadline: Option<tokio::time::Instant>,
    timeout: Option<Duration>,
    peer_timeout: Option<Duration>,
    rpc_timeout: Option<Duration>,
    limits: Option<MessageLimits>,
    send_buffer_size: Option<usize>,
    extensions: http::Extensions,
    diagnostic_config: Option<crate::telemetry::DiagnosticConfig>,
}

impl fmt::Debug for ResponseParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let config = self.diagnostic_config.as_ref();
        f.debug_struct("ResponseParts")
            .field("metadata", &self.metadata)
            .field("trailers", &self.trailers)
            .field("compress", &self.compress)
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
            .field("gzip_level", &self.gzip_level)
            .field("compresses_outbound", &self.compresses_outbound)
            .field("accepts_gzip", &self.accepts_gzip)
            .field("accepts_compressed", &self.accepts_compressed)
            .field("deadline", &self.deadline)
            .field("timeout", &self.timeout)
            .field("peer_timeout", &self.peer_timeout)
            .field("rpc_timeout", &self.rpc_timeout)
            .field("limits", &self.limits)
            .field("send_buffer_size", &self.send_buffer_size)
            .field("extensions", &self.extensions.len())
            .finish()
    }
}

impl ResponseParts {
    /// Initial response metadata.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Edit the initial response metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.metadata
    }

    /// Trailers for a successful response. See [`Response::trailers`].
    #[must_use]
    pub fn trailers(&self) -> &Metadata {
        &self.trailers
    }

    /// Edit the trailers sent on success.
    pub fn trailers_mut(&mut self) -> &mut Metadata {
        &mut self.trailers
    }

    /// Set the diagnostic policy for these parts and any rebuilt response.
    pub fn set_diagnostic_config(
        &mut self,
        config: crate::telemetry::DiagnosticConfig,
    ) -> &mut Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// Builder form of [`Self::set_diagnostic_config`].
    #[must_use]
    pub fn with_diagnostic_config(mut self, config: crate::telemetry::DiagnosticConfig) -> Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// The diagnostic configuration, if set.
    #[must_use]
    pub fn diagnostic_config(&self) -> Option<&crate::telemetry::DiagnosticConfig> {
        self.diagnostic_config.as_ref()
    }

    /// Set the response compression preference. See [`Response::set_compress`]
    /// for streaming behavior.
    pub fn set_compress(&mut self, compress: bool) {
        self.compress = Some(compress);
    }

    /// Remove the compression override so the server default can apply.
    pub fn clear_compress(&mut self) {
        self.compress = None;
    }

    /// The compression setting or received flag, or `false` when unset.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// Whether a compression setting or received flag is present.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.compress.is_some()
    }

    /// The message's compression flag. See [`Response::compressed`].
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.compress.unwrap_or(false)
    }

    /// The received `grpc-encoding`, or `None` for identity or a local reply.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.encoding.as_deref()
    }

    /// The gRPC path from [`Response::path`], if available.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }

    /// The service name in [`Self::path`], if present.
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method name in [`Self::path`], if present.
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.path.as_deref().map(|p| split_path(p).1)
    }

    /// The server's gzip level or [`crate::DEFAULT_GZIP_COMPRESSION_LEVEL`].
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.gzip_level
    }

    /// Whether the server enables compression by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.compresses_outbound
    }

    /// Whether the client advertised gzip support.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.accepts_gzip
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.accepts_compressed
    }

    /// The absolute deadline enforced while the server writes the reply.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.deadline
    }

    /// The server's effective timeout at dispatch, if any.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// The client's original `grpc-timeout`, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.peer_timeout
    }

    /// The server's configured timeout, if any.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.rpc_timeout
    }

    /// Server message limits, if available.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.limits
    }

    /// The server's HTTP/2 send buffer threshold in bytes, if available.
    #[must_use]
    pub fn send_buffer_size(&self) -> Option<usize> {
        self.send_buffer_size
    }

    /// Local typed values from [`Response::extensions`].
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        &self.extensions
    }

    /// Edit the response's local extensions.
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        &mut self.extensions
    }
}

impl<T: fmt::Debug> fmt::Debug for Response<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message_display: &dyn fmt::Debug = if self.is_diagnostic_payload_allowed() {
            &self.message
        } else {
            &"[REDACTED]"
        };
        let config = self.diagnostic_config.as_ref();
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
            .field("metadata", &self.metadata)
            .field("trailers", &self.trailers)
            .field("compress", &self.compress)
            .field("encoding", &encoding)
            .field("path", &path)
            .field("service", &service)
            .field("method", &method)
            .field("gzip_level", &self.gzip_level)
            .field("compresses_outbound", &self.compresses_outbound)
            .field("accepts_gzip", &self.accepts_gzip)
            .field("accepts_compressed", &self.accepts_compressed)
            .field("deadline", &self.deadline)
            .field("timeout", &self.timeout)
            .field("peer_timeout", &self.peer_timeout)
            .field("rpc_timeout", &self.rpc_timeout)
            .field("limits", &self.limits)
            .field("send_buffer_size", &self.send_buffer_size)
            .field("extensions", &self.extensions.len())
            .finish()
    }
}

/// A future for an RPC result.
///
/// Await the call to receive a result or a [`Status`]. Dropping a pending
/// call cancels it and resets any open HTTP/2 stream. To observe the
/// cancellation result, call [`Self::cancel`] and keep awaiting.
///
/// A server-streaming or bidirectional call can finish while its response
/// stream is still live. Drop the [`crate::Streaming`] before the end or
/// use a [`CallHandle`] to cancel the remaining work. The call deadline
/// still applies while waiting for headers and reading the stream.
///
/// [`FusedFuture::is_terminated`] becomes true when the future returns
/// `Ready`, regardless of [`Self::is_cancelled`].
#[must_use = "an RPC does nothing until awaited"]
pub struct Call<T> {
    fut: Pin<Box<dyn Future<Output = Result<T, Status>> + Send>>,
    cancel: crate::rpc_cancel::RpcCancel,
    /// Set when [`Future::poll`] returns `Ready`, so [`Drop`] does not RST a
    /// finished RPC.
    done: bool,
}

impl<T> Call<T> {
    pub(crate) fn new(
        cancel: crate::rpc_cancel::RpcCancel,
        fut: Pin<Box<dyn Future<Output = Result<T, Status>> + Send>>,
    ) -> Self {
        Self {
            fut,
            cancel,
            done: false,
        }
    }

    /// Cancel the RPC. A pending call can then return [`crate::Code::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.signal();
    }

    /// Whether cancellation has been signalled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Get a handle for cancelling this RPC from another task.
    ///
    /// Take it before awaiting the call so you can cancel a live response
    /// stream after the call returns.
    ///
    /// ```no_run
    /// # async fn run(call: pbrs_grpc::Call<u32>) {
    /// let handle = call.handle();
    /// tokio::spawn(async move {
    ///     tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    ///     handle.cancel();
    /// });
    /// let result = call.await;
    /// # let _ = result;
    /// # }
    /// ```
    #[must_use]
    pub fn handle(&self) -> CallHandle {
        CallHandle {
            cancel: std::panic::AssertUnwindSafe(self.cancel.clone()),
        }
    }
}

impl<T> Future for Call<T> {
    type Output = Result<T, Status>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let poll = self.fut.as_mut().poll(cx);
        if poll.is_ready() {
            self.done = true;
        }
        poll
    }
}

impl<T> FusedFuture for Call<T> {
    fn is_terminated(&self) -> bool {
        self.done
    }
}

impl<T> Drop for Call<T> {
    fn drop(&mut self) {
        if !self.done {
            // Wakes a client-streaming pump that still holds the send half;
            // unary RSTs when the boxed future (and its `SendStream`) drops.
            self.cancel.signal_on_drop();
        }
    }
}

impl<T> fmt::Debug for Call<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call")
            .field("cancelled", &self.cancel.is_cancelled())
            .field("terminated", &self.done)
            .finish_non_exhaustive()
    }
}

/// A cloneable cancellation signal from [`Call::handle`].
///
/// A handle can cancel the RPC before headers arrive, while waiting for
/// a reply after the request stream closes, or while a response stream
/// is still live. Dropping the handle leaves the call running.
///
/// To cancel before sending a first message, keep the [`crate::StreamSender`]
/// alive until the call settles. Closing the sender signals a normal end
/// of input and can race with cancellation.
pub struct CallHandle {
    // Only the public signal/query handle crosses an unwind boundary, not
    // waiter registration. Cancellation sets its atomic flag before waking,
    // and the primary waker releases its state before invoking user code.
    // A panicking executor callback therefore leaves this handle cancelled
    // and usable. Keep the assertion local: registering a waker can panic
    // while AtomicWaker holds its internal registration state.
    cancel: std::panic::AssertUnwindSafe<crate::rpc_cancel::RpcCancel>,
}

impl Clone for CallHandle {
    fn clone(&self) -> Self {
        Self {
            cancel: std::panic::AssertUnwindSafe(self.cancel.0.clone()),
        }
    }
}

impl fmt::Debug for CallHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallHandle")
            .field("cancel", &self.cancel.0)
            .finish()
    }
}

impl CallHandle {
    /// Cancel the RPC, as with [`Call::cancel`].
    pub fn cancel(&self) {
        self.cancel.signal();
    }

    /// Whether cancellation has been signalled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

#[cfg(test)]
mod tests {
    use super::{Request, Response, TcpConnectInfo};
    use crate::server::PeerCred;
    use crate::telemetry::DiagnosticConfig;
    use crate::tls::PeerIdentity;
    use std::time::Duration;

    #[test]
    fn transport_context_waits_for_http_scheme() {
        use super::TlsConnectInfo;

        for (scheme, identity) in [
            ("http", None),
            ("https", None),
            ("https", PeerIdentity::from_der_certs([b"peer-leaf"])),
        ] {
            let mut request = Request::from_metadata(
                (),
                crate::metadata::Metadata::new(),
                Some("127.0.0.1:12345".parse().expect("peer")),
                Some("127.0.0.1:443".parse().expect("local")),
                identity.clone(),
            );
            let mut map = http::Extensions::new();
            map.insert(7_u8);
            request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
            assert!(request.extensions.get().get::<TcpConnectInfo>().is_none());
            assert!(request.extensions.get().get::<TlsConnectInfo>().is_none());
            request.set_http(None, Some(super::HttpStr::Borrowed(scheme)), None);
            assert_eq!(request.extensions().get::<u8>(), Some(&7));
            if scheme == "https" {
                assert!(request.extensions().get::<TcpConnectInfo>().is_none());
                let info = request
                    .extensions()
                    .get::<TlsConnectInfo>()
                    .expect("TLS info");
                assert_eq!(info.peer_identity(), identity.as_ref());
                assert_eq!(info.get_ref().remote_addr(), request.remote_addr());
                assert_eq!(info.get_ref().local_addr(), request.local_addr());
            } else {
                assert!(request.extensions().get::<TlsConnectInfo>().is_none());
                let info = request
                    .extensions()
                    .get::<TcpConnectInfo>()
                    .expect("TCP info");
                assert_eq!(info.remote_addr(), request.remote_addr());
                assert_eq!(info.local_addr(), request.local_addr());
            }
        }
    }

    #[test]
    fn mapping_keeps_unobserved_connect_info_lazy() {
        let peer = "127.0.0.1:12345".parse().expect("peer");
        for read_before_split in [false, true] {
            let request = Request::from_metadata(1, crate::Metadata::new(), Some(peer), None, None);
            let mapped = request.map(|number| number.to_string());
            assert!(mapped.extensions.get().is_empty());
            assert_eq!(mapped.get_ref(), "1");
            if read_before_split {
                assert_eq!(
                    mapped
                        .extensions()
                        .get::<TcpConnectInfo>()
                        .and_then(TcpConnectInfo::remote_addr),
                    Some(peer)
                );
            }
            let (_, parts) = mapped.into_message_and_parts();
            assert_eq!(
                parts
                    .extensions
                    .get::<TcpConnectInfo>()
                    .and_then(TcpConnectInfo::remote_addr),
                Some(peer)
            );
        }
    }

    #[test]
    fn completed_unknown_scheme_keeps_tcp_connect_info() {
        let mut map = http::Extensions::new();
        map.insert(7_u8);
        let mut request = Request::from_metadata(
            (),
            crate::metadata::Metadata::new(),
            Some("127.0.0.1:12345".parse().expect("peer")),
            None,
            None,
        );
        request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
        request.set_http(None, None, None);
        assert!(request.extensions().get::<TcpConnectInfo>().is_some());
        let (_, mut parts) = request.into_message_and_parts();
        parts.extensions.remove::<TcpConnectInfo>();
        let rebuilt = Request::<()>::from_message_and_parts((), parts);
        assert_eq!(rebuilt.extensions().get::<u8>(), Some(&7));
        assert!(rebuilt.extensions().get::<TcpConnectInfo>().is_some());
    }

    #[test]
    fn deferred_transport_context_preserves_user_connect_info() {
        use super::TlsConnectInfo;

        let user_tcp = TcpConnectInfo::default();
        let user_identity = PeerIdentity::from_der_certs([b"user-leaf"]);
        let mut map = http::Extensions::new();
        map.insert(user_tcp.clone());
        map.insert(TlsConnectInfo::new(user_tcp.clone(), user_identity.clone()));
        let mut request = Request::from_metadata(
            (),
            crate::metadata::Metadata::new(),
            Some("127.0.0.1:12345".parse().expect("peer")),
            Some("127.0.0.1:443".parse().expect("local")),
            PeerIdentity::from_der_certs([b"transport-leaf"]),
        );
        request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
        request.set_http(None, Some(super::HttpStr::Borrowed("https")), None);
        assert_eq!(
            request.extensions().get::<TcpConnectInfo>(),
            Some(&user_tcp)
        );
        let info = request
            .extensions()
            .get::<TlsConnectInfo>()
            .expect("user TLS info");
        assert_eq!(info.peer_identity(), user_identity.as_ref());
        assert_eq!(info.get_ref(), &user_tcp);
    }

    #[test]
    fn tls_connect_info_preserves_identity_and_user_overrides() {
        use super::TlsConnectInfo;

        for identity in [None, PeerIdentity::from_der_certs([b"peer-leaf"])] {
            let mut request = Request::new(7_u32);
            request.remote_addr = Some("127.0.0.1:12345".parse().expect("peer"));
            request.local_addr = Some("127.0.0.1:443".parse().expect("local"));
            request.peer_identity = identity.clone();
            request.set_http(None, Some(super::HttpStr::Borrowed("https")), None);
            let first = request
                .extensions()
                .get::<TlsConnectInfo>()
                .expect("TLS connect info");
            assert_eq!(first.peer_identity(), identity.as_ref());
            assert_eq!(first.get_ref().remote_addr(), request.remote_addr());
            let first_address = std::ptr::from_ref(first);
            for _ in 0..4 {
                assert_eq!(
                    request
                        .extensions()
                        .get::<TlsConnectInfo>()
                        .map(std::ptr::from_ref),
                    Some(first_address)
                );
            }
            let rebuilt = request.map(|value| value + 1);
            assert_eq!(*rebuilt.get_ref(), 8);
            assert_eq!(
                rebuilt
                    .extensions()
                    .get::<TlsConnectInfo>()
                    .expect("mapped TLS info")
                    .peer_identity(),
                identity.as_ref()
            );
        }

        let user_identity = PeerIdentity::from_der_certs([b"user-leaf"]);
        let mut request = Request::new(());
        request.extensions_mut().insert(TlsConnectInfo::new(
            TcpConnectInfo::default(),
            user_identity.clone(),
        ));
        request.remote_addr = Some("127.0.0.1:12345".parse().expect("peer"));
        request.peer_identity = PeerIdentity::from_der_certs([b"transport-leaf"]);
        request.set_http(None, Some(super::HttpStr::Borrowed("https")), None);
        let info = request
            .extensions()
            .get::<TlsConnectInfo>()
            .expect("user TLS info");
        assert_eq!(info.peer_identity(), user_identity.as_ref());
        assert_eq!(info.get_ref().remote_addr(), None);
    }

    #[test]
    fn publishing_connect_info_does_not_clone_user_extensions() {
        struct Context(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl Clone for Context {
            fn clone(&self) -> Self {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Self(self.0.clone())
            }
        }
        let clones = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut map = http::Extensions::new();
        map.insert(Context(clones.clone()));
        let mut request = Request::new(());
        request.remote_addr = Some("127.0.0.1:12345".parse().expect("peer"));
        request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
        request.set_http(None, Some(super::HttpStr::Borrowed("http")), None);
        assert!(request.extensions().get::<Context>().is_some());
        assert!(request.extensions().get::<TcpConnectInfo>().is_some());
        assert_eq!(clones.load(std::sync::atomic::Ordering::Relaxed), 0);
        let (_, mut parts) = request.into_message_and_parts();
        parts.extensions.remove::<TcpConnectInfo>();
        let rebuilt = Request::<()>::from_message_and_parts((), parts);
        assert!(rebuilt.extensions().get::<TcpConnectInfo>().is_some());
        assert!(rebuilt.extensions().get::<Context>().is_some());
        assert_eq!(clones.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn envelope_survives_a_message_swap() {
        let mut req = Request::new(1u32);
        req.set_timeout(Duration::from_millis(7));
        req.set_wait_for_ready(true);
        req.set_compress(true);
        req.set_compressed(true);
        req.set_user_agent("call-site/1.0").expect("user-agent");
        req.extensions_mut().insert(7u8);
        req.metadata_mut().insert("k", "v").expect("insert");
        req = req.with_http(
            Some("127.0.0.1:9".into()),
            Some("http".into()),
            Some("/helloworld.Greeter/SayHello".into()),
        );
        let at = tokio::time::Instant::now() + Duration::from_millis(50);
        req.set_deadline(at);
        req.set_peer_timeout(Some(Duration::from_secs(5)));
        req.set_rpc_timeout(Some(Duration::from_secs(9)));
        req.set_accepts_gzip(true);
        req.set_compresses_outbound(true);
        req.set_gzip_level(9);
        req.set_accepts_compressed(false);
        req.set_concurrent_rpc_limit(Some(4));
        req.set_send_buffer_size(123_456);
        req.set_encoding(Some("gzip".into()));
        let (message, mut parts) = req.into_message_and_parts();
        assert_eq!(message, 1);
        assert!(parts.wait_for_ready());
        assert!(parts.wait_for_ready_is_set());
        assert!(parts.compress());
        assert!(parts.compressed());
        assert!(parts.user_agent_is_set());
        assert!(
            parts
                .user_agent()
                .expect("override")
                .starts_with("call-site/1.0 "),
            "{:?}",
            parts.user_agent()
        );
        assert_eq!(parts.peer_timeout(), Some(Duration::from_secs(5)));
        assert_eq!(parts.rpc_timeout(), Some(Duration::from_secs(9)));
        assert!(parts.accepts_gzip());
        assert!(parts.compresses_outbound());
        assert_eq!(parts.gzip_level(), 9);
        assert!(!parts.accepts_compressed());
        assert_eq!(parts.concurrent_rpc_limit(), Some(4));
        assert_eq!(parts.send_buffer_size(), 123_456);
        assert_eq!(parts.encoding(), Some("gzip"));
        assert!(parts.peer_cred().is_none());
        assert!(parts.limits().is_none());
        assert_eq!(parts.authority(), Some("127.0.0.1:9"));
        assert_eq!(parts.scheme(), Some("http"));
        assert_eq!(parts.path(), Some("/helloworld.Greeter/SayHello"));
        assert_eq!(parts.service(), Some("helloworld.Greeter"));
        assert_eq!(parts.method(), Some("SayHello"));
        assert_eq!(parts.deadline(), Some(at));
        assert_eq!(parts.extensions().get::<u8>().copied(), Some(7));
        parts.set_timeout(Duration::from_millis(3));
        parts.set_compress(false);
        parts.clear_wait_for_ready();
        parts.set_user_agent("parts/1.0").expect("parts user-agent");
        assert!(!parts.wait_for_ready_is_set());
        let shown_parts = format!("{parts:?}");
        assert!(
            shown_parts.contains("path: Some(\"[REDACTED]\")"),
            "{shown_parts}"
        );
        assert!(
            !shown_parts.contains("/helloworld.Greeter/SayHello"),
            "{shown_parts}"
        );
        assert!(!shown_parts.contains("127.0.0.1:9"), "{shown_parts}");
        assert!(shown_parts.contains("peer_timeout: Some("), "{shown_parts}");
        assert!(shown_parts.contains("rpc_timeout: Some("), "{shown_parts}");
        assert!(shown_parts.contains("accepts_gzip: true"), "{shown_parts}");
        assert!(
            shown_parts.contains("compresses_outbound: true"),
            "{shown_parts}"
        );
        assert!(shown_parts.contains("gzip_level: 9"), "{shown_parts}");
        assert!(
            shown_parts.contains("accepts_compressed: false"),
            "{shown_parts}"
        );
        assert!(
            shown_parts.contains("concurrent_rpc_limit: Some(4)"),
            "{shown_parts}"
        );
        assert!(
            shown_parts.contains("send_buffer_size: 123456"),
            "{shown_parts}"
        );
        assert!(shown_parts.contains("encoding: Some("), "{shown_parts}");
        assert!(shown_parts.contains("user_agent: Some("), "{shown_parts}");
        let rebuilt = Request::<u32>::from_message_and_parts("swapped", parts);
        assert_eq!(rebuilt.timeout(), Some(Duration::from_millis(3)));
        assert_eq!(rebuilt.metadata().get("k"), Some("v"));
        assert!(!rebuilt.wait_for_ready());
        assert!(!rebuilt.compress());
        assert!(rebuilt.compress_is_set());
        assert!(rebuilt.compressed());
        assert!(rebuilt.user_agent_is_set());
        assert!(
            rebuilt
                .user_agent()
                .expect("override")
                .starts_with("parts/1.0 "),
            "{:?}",
            rebuilt.user_agent()
        );
        assert_eq!(rebuilt.peer_timeout(), Some(Duration::from_secs(5)));
        assert_eq!(rebuilt.rpc_timeout(), Some(Duration::from_secs(9)));
        assert!(rebuilt.accepts_gzip());
        assert!(rebuilt.compresses_outbound());
        assert_eq!(rebuilt.gzip_level(), 9);
        assert!(!rebuilt.accepts_compressed());
        assert_eq!(rebuilt.concurrent_rpc_limit(), Some(4));
        assert_eq!(rebuilt.send_buffer_size(), 123_456);
        assert_eq!(rebuilt.encoding(), Some("gzip"));
        assert!(rebuilt.peer_cred().is_none());
        assert!(rebuilt.limits().is_none());
        assert_eq!(rebuilt.authority(), Some("127.0.0.1:9"));
        assert_eq!(rebuilt.scheme(), Some("http"));
        assert_eq!(rebuilt.path(), Some("/helloworld.Greeter/SayHello"));
        assert_eq!(rebuilt.service(), Some("helloworld.Greeter"));
        assert_eq!(rebuilt.method(), Some("SayHello"));
        assert_eq!(rebuilt.deadline(), Some(at));
        assert_eq!(rebuilt.extensions().get::<u8>().copied(), Some(7));
        let shown = format!("{rebuilt:?}");
        assert!(shown.contains("compress: Some(false)"), "{shown}");
        assert!(shown.contains("compressed: true"), "{shown}");
        assert!(shown.contains("deadline: Some("), "{shown}");
        assert!(shown.contains("peer_timeout: Some("), "{shown}");
        assert!(shown.contains("rpc_timeout: Some("), "{shown}");
        assert!(shown.contains("accepts_gzip: true"), "{shown}");
        assert!(shown.contains("compresses_outbound: true"), "{shown}");
        assert!(shown.contains("gzip_level: 9"), "{shown}");
        assert!(shown.contains("accepts_compressed: false"), "{shown}");
        assert!(shown.contains("concurrent_rpc_limit: Some(4)"), "{shown}");
        assert!(shown.contains("send_buffer_size: 123456"), "{shown}");
        assert!(shown.contains("encoding: Some("), "{shown}");
        assert!(shown.contains("user_agent: Some("), "{shown}");
        assert!(shown.contains("path: Some(\"[REDACTED]\")"), "{shown}");
        assert!(!shown.contains("/helloworld.Greeter/SayHello"), "{shown}");
        assert!(!shown.contains("127.0.0.1:9"), "{shown}");
        let cloned = rebuilt.clone();
        assert_eq!(cloned.peer_timeout(), Some(Duration::from_secs(5)));
        assert_eq!(cloned.rpc_timeout(), Some(Duration::from_secs(9)));
        assert_eq!(cloned.encoding(), Some("gzip"));
        assert!(cloned.user_agent_is_set());
        assert_eq!(rebuilt.into_inner(), "swapped");
        assert!(Request::new(0u32).path().is_none());
        assert!(Request::new(0u32).service().is_none());
        assert!(Request::new(0u32).method().is_none());
        assert!(Request::new(0u32).peer_timeout().is_none());
        assert!(Request::new(0u32).rpc_timeout().is_none());
        assert!(!Request::new(0u32).accepts_gzip());
        assert!(!Request::new(0u32).compresses_outbound());
        assert!(Request::new(0u32).concurrent_rpc_limit().is_none());
        assert_eq!(
            Request::new(0u32).send_buffer_size(),
            crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE
        );
        assert!(Request::new(0u32).encoding().is_none());
        assert!(Request::new(0u32).user_agent().is_none());
        assert!(!Request::new(0u32).user_agent_is_set());
        let garbage = Request::new(0u32).with_http(None, None, Some("/nomethod".into()));
        assert_eq!(garbage.path(), Some("/nomethod"));
        assert_eq!(garbage.service(), Some(""));
        assert_eq!(garbage.method(), Some(""));
        let mut cleared = Request::new(0u32);
        cleared.set_timeout(Duration::from_secs(1));
        cleared.clear_timeout();
        assert_eq!(cleared.timeout(), None);
        let mut inherit = Request::new(0u32);
        inherit.set_wait_for_ready(false);
        inherit.clear_wait_for_ready();
        assert!(!inherit.wait_for_ready());
        assert!(!inherit.wait_for_ready_is_set());
        inherit.set_compress(false);
        inherit.clear_compress();
        assert!(!inherit.compress());
        assert!(!inherit.compress_is_set());
        inherit.set_user_agent("call-site/1.0").expect("set");
        inherit.clear_user_agent();
        assert!(inherit.user_agent().is_none());
        assert!(!inherit.user_agent_is_set());
        assert!(!Request::new(0u32).is_cancelled());
        let flag = crate::server::drain::CancelFlag::new();
        let mut flagged = Request::new(0u32);
        flagged.set_cancel(std::sync::Arc::clone(&flag));
        assert!(!flagged.is_cancelled());
        flag.signal();
        assert!(flagged.is_cancelled());
        let shown = format!("{flagged:?}");
        assert!(shown.contains("cancelled: true"), "{shown}");
        let (_, parts) = flagged.into_message_and_parts();
        assert!(parts.is_cancelled());
        let rebuilt = Request::<u32>::from_message_and_parts(1u32, parts);
        assert!(rebuilt.is_cancelled());
    }

    #[test]
    fn request_map_keeps_metadata() {
        let mut req = Request::new(1u32);
        req.set_timeout(Duration::from_millis(7));
        req.set_compress(true);
        req.set_user_agent("call-site/1.0").expect("user-agent");
        req.metadata_mut().insert("k", "v").expect("insert");
        let mapped = req
            .with_http(
                Some("svc".into()),
                Some("https".into()),
                Some("/svc/Ping".into()),
            )
            .map(|n| n + 1);
        assert_eq!(mapped.timeout(), Some(Duration::from_millis(7)));
        assert_eq!(mapped.metadata().get("k"), Some("v"));
        assert!(mapped.compress());
        assert!(mapped.user_agent_is_set());
        assert!(
            mapped
                .user_agent()
                .expect("override")
                .starts_with("call-site/1.0 ")
        );
        assert_eq!(mapped.authority(), Some("svc"));
        assert_eq!(mapped.scheme(), Some("https"));
        assert_eq!(mapped.path(), Some("/svc/Ping"));
        assert_eq!(mapped.service(), Some("svc"));
        assert_eq!(mapped.method(), Some("Ping"));
        assert_eq!(mapped.into_inner(), 2);
    }

    #[test]
    fn response_map_keeps_metadata() {
        let mut resp = Response::new(2u32);
        resp.metadata_mut().insert("h", "v").expect("insert");
        resp.trailers_mut().insert("t", "1").expect("insert");
        resp.set_compress(true);
        resp.extensions_mut().insert(7u8);
        let mapped = resp.map(|n| n * 21);
        assert_eq!(mapped.metadata().get("h"), Some("v"));
        assert_eq!(mapped.trailers().get("t"), Some("1"));
        assert_eq!(mapped.extensions().get::<u8>().copied(), Some(7));
        assert!(mapped.compressed());
        assert!(mapped.compress());
        assert!(mapped.path().is_none());
        assert_eq!(
            mapped.gzip_level(),
            crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL
        );
        assert!(!mapped.compresses_outbound());
        assert!(!mapped.accepts_gzip());
        assert!(!mapped.accepts_compressed());
        assert!(mapped.deadline().is_none());
        assert!(mapped.timeout().is_none());
        assert!(mapped.peer_timeout().is_none());
        assert!(mapped.limits().is_none());
        assert!(mapped.send_buffer_size().is_none());
        let at = tokio::time::Instant::now() + Duration::from_secs(5);
        let stamped = mapped
            .with_path(Some("/helloworld.Greeter/SayHello".into()))
            .with_gzip_level(9)
            .with_compresses_outbound(true)
            .with_accepts_gzip(true)
            .with_accepts_compressed(true)
            .with_deadline(Some(at))
            .with_timeout(Some(Duration::from_secs(5)))
            .with_peer_timeout(Some(Duration::from_secs(30)))
            .with_rpc_timeout(Some(Duration::from_secs(9)))
            .with_limits(Some(crate::MessageLimits::default()))
            .with_send_buffer_size(Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE));
        assert_eq!(stamped.path(), Some("/helloworld.Greeter/SayHello"));
        assert_eq!(stamped.service(), Some("helloworld.Greeter"));
        assert_eq!(stamped.method(), Some("SayHello"));
        assert_eq!(stamped.gzip_level(), 9);
        assert!(stamped.compresses_outbound());
        assert!(stamped.accepts_gzip());
        assert!(stamped.accepts_compressed());
        assert_eq!(stamped.deadline(), Some(at));
        assert_eq!(stamped.timeout(), Some(Duration::from_secs(5)));
        assert_eq!(stamped.peer_timeout(), Some(Duration::from_secs(30)));
        assert_eq!(stamped.rpc_timeout(), Some(Duration::from_secs(9)));
        assert_eq!(stamped.limits(), Some(crate::MessageLimits::default()));
        assert_eq!(
            stamped.send_buffer_size(),
            Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE)
        );
        let (n, mut parts) = stamped.into_message_and_parts();
        assert_eq!(n, 42);
        assert!(parts.compress());
        assert!(parts.encoding().is_none());
        assert_eq!(parts.extensions().get::<u8>().copied(), Some(7));
        assert_eq!(parts.path(), Some("/helloworld.Greeter/SayHello"));
        assert_eq!(parts.service(), Some("helloworld.Greeter"));
        assert_eq!(parts.method(), Some("SayHello"));
        assert_eq!(parts.gzip_level(), 9);
        assert!(parts.compresses_outbound());
        assert!(parts.accepts_gzip());
        assert!(parts.accepts_compressed());
        assert_eq!(parts.deadline(), Some(at));
        assert_eq!(parts.timeout(), Some(Duration::from_secs(5)));
        assert_eq!(parts.peer_timeout(), Some(Duration::from_secs(30)));
        assert_eq!(parts.rpc_timeout(), Some(Duration::from_secs(9)));
        assert_eq!(parts.limits(), Some(crate::MessageLimits::default()));
        assert_eq!(
            parts.send_buffer_size(),
            Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE)
        );
        parts.set_compress(false);
        parts.extensions_mut().insert(9u8);
        assert!(!parts.compress());
        assert!(parts.compress_is_set());
        let mut rebuilt = Response::from_message_and_parts(n, parts);
        assert!(!rebuilt.compressed());
        assert!(!rebuilt.compress());
        assert!(rebuilt.compress_is_set());
        assert!(rebuilt.encoding().is_none());
        assert_eq!(rebuilt.metadata().get("h"), Some("v"));
        assert_eq!(rebuilt.extensions().get::<u8>().copied(), Some(9));
        assert_eq!(rebuilt.path(), Some("/helloworld.Greeter/SayHello"));
        assert_eq!(rebuilt.service(), Some("helloworld.Greeter"));
        assert_eq!(rebuilt.method(), Some("SayHello"));
        assert_eq!(rebuilt.gzip_level(), 9);
        assert!(rebuilt.compresses_outbound());
        assert!(rebuilt.accepts_gzip());
        assert!(rebuilt.accepts_compressed());
        assert_eq!(rebuilt.deadline(), Some(at));
        assert_eq!(rebuilt.timeout(), Some(Duration::from_secs(5)));
        assert_eq!(rebuilt.peer_timeout(), Some(Duration::from_secs(30)));
        assert_eq!(rebuilt.rpc_timeout(), Some(Duration::from_secs(9)));
        assert_eq!(rebuilt.limits(), Some(crate::MessageLimits::default()));
        assert_eq!(
            rebuilt.send_buffer_size(),
            Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE)
        );
        let shown = format!("{rebuilt:?}");
        assert!(shown.contains("path: Some(\"[REDACTED]\")"), "{shown}");
        assert!(!shown.contains("/helloworld.Greeter/SayHello"), "{shown}");
        assert!(shown.contains("gzip_level: 9"), "{shown}");
        assert!(shown.contains("compresses_outbound: true"), "{shown}");
        assert!(shown.contains("accepts_gzip: true"), "{shown}");
        assert!(shown.contains("accepts_compressed: true"), "{shown}");
        assert!(shown.contains("deadline: Some("), "{shown}");
        assert!(shown.contains("timeout: Some("), "{shown}");
        assert!(shown.contains("peer_timeout: Some("), "{shown}");
        assert!(shown.contains("rpc_timeout: Some("), "{shown}");
        assert!(shown.contains("limits: Some("), "{shown}");
        assert!(shown.contains("send_buffer_size: Some("), "{shown}");
        rebuilt.set_diagnostic_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_raw_identity(true),
        );
        assert!(
            format!("{rebuilt:?}").contains("/helloworld.Greeter/SayHello"),
            "explicit consent should allow response path diagnostics"
        );
        assert_eq!(rebuilt.into_inner(), 42);
        let stamped = Response::new(1u32).with_encoding(Some("gzip".into()));
        assert_eq!(stamped.encoding(), Some("gzip"));
        assert!(stamped.extensions().get::<u8>().is_none());
        let shown = format!("{stamped:?}");
        assert!(shown.contains("encoding: Some("), "{shown}");
        assert!(shown.contains("extensions: 0"), "{shown}");
        let (_, parts) = stamped.into_message_and_parts();
        assert_eq!(parts.encoding(), Some("gzip"));
        let rebuilt = Response::from_message_and_parts(1u32, parts);
        assert_eq!(rebuilt.encoding(), Some("gzip"));
        assert!(Response::new(0u32).encoding().is_none());
        assert!(Response::new(0u32).extensions().get::<u8>().is_none());
        assert!(!Response::new(0u32).compresses_outbound());
        assert!(!Response::new(0u32).accepts_gzip());
        assert!(!Response::new(0u32).accepts_compressed());
        assert!(Response::new(0u32).deadline().is_none());
        assert!(Response::new(0u32).timeout().is_none());
        assert!(Response::new(0u32).peer_timeout().is_none());
        assert!(Response::new(0u32).rpc_timeout().is_none());
        assert!(Response::new(0u32).limits().is_none());
        assert!(Response::new(0u32).send_buffer_size().is_none());
    }

    #[test]
    fn envelope_debug_requires_consent_for_unverified_identity() {
        let path = "/tenant-secret.Service/SensitiveMethod";
        let authority = "credential@example.invalid";
        let mut request = Request::new("sensitive-payload").with_http(
            Some(authority.into()),
            Some("https".into()),
            Some(path.into()),
        );
        let default_debug = format!("{request:?}");
        assert!(!default_debug.contains(path));
        assert!(!default_debug.contains(authority));
        assert!(default_debug.contains("path: Some(\"[REDACTED]\")"));
        assert!(default_debug.contains("message: \"[REDACTED]\""));

        request.set_diagnostic_config(DiagnosticConfig::new().with_raw_identity(true));
        assert!(!format!("{request:?}").contains(path));
        request.set_diagnostic_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_raw_identity(true)
                .with_max_value_length(8),
        );
        let permitted = format!("{request:?}");
        assert!(permitted.contains("[TRUNCATED]"));
        assert!(!permitted.contains(path));
        assert!(!permitted.contains(authority));
        assert!(!permitted.contains("sensitive-payload"));

        let (_, parts) = request.into_message_and_parts();
        let parts_debug = format!("{parts:?}");
        assert!(parts_debug.contains("[TRUNCATED]"));
        assert!(!parts_debug.contains(path));

        let encoding = "éééé private-encoding";
        let response = Response::new("sensitive-payload")
            .with_path(Some(path.to_string()))
            .with_encoding(Some(encoding.to_string()));
        let default_response = format!("{response:?}");
        assert!(!default_response.contains(path));
        assert!(!default_response.contains(encoding));
        assert!(default_response.contains("path: Some(\"[REDACTED]\")"));
        assert!(default_response.contains("encoding: Some(\"[REDACTED]\")"));
        assert_eq!(response.encoding(), Some(encoding));
        let (message, mut response_parts) = response.into_message_and_parts();
        let default_parts = format!("{response_parts:?}");
        assert!(!default_parts.contains(path));
        assert!(!default_parts.contains(encoding));
        assert!(default_parts.contains("path: Some(\"[REDACTED]\")"));
        assert!(default_parts.contains("encoding: Some(\"[REDACTED]\")"));
        assert_eq!(response_parts.path(), Some(path));
        assert_eq!(response_parts.encoding(), Some(encoding));
        response_parts.set_diagnostic_config(DiagnosticConfig::new().with_raw_identity(true));
        assert!(!format!("{response_parts:?}").contains(encoding));
        let permitted_response = Response::from_message_and_parts(message, response_parts)
            .with_diagnostic_config(
                DiagnosticConfig::new()
                    .with_consent(true)
                    .with_raw_identity(true)
                    .with_max_value_length(8),
            );
        let permitted_debug = format!("{permitted_response:?}");
        assert!(permitted_debug.contains("[TRUNCATED]"));
        assert!(!permitted_debug.contains(path));
        assert!(!permitted_debug.contains("sensitive-payload"));
        assert!(permitted_debug.contains("encoding: Some(\"éééé... [TRUNCATED]\")"));
        let (_, permitted_parts) = permitted_response.into_message_and_parts();
        let permitted_parts_debug = format!("{permitted_parts:?}");
        assert!(permitted_parts_debug.contains("encoding: Some(\"éééé... [TRUNCATED]\")"));
        assert!(!permitted_parts_debug.contains(path));
        assert_eq!(permitted_parts.encoding(), Some(encoding));
    }

    #[test]
    fn request_and_parts_peer_debug_requires_bounded_consent() {
        let mut request = Request::new("private-payload").with_http(
            Some("credential@example.invalid".into()),
            Some("éééé private-scheme".into()),
            Some("/private.Service/Method".into()),
        );
        request.remote_addr = Some("192.0.2.100:51401".parse().expect("remote"));
        request.local_addr = Some("127.0.0.1:51402".parse().expect("local"));
        request.peer_identity = PeerIdentity::from_der_certs([b"private-cert-leaf"]);
        request.peer_cred = Some(PeerCred::new(914_217, 914_218, Some(914_219)));
        request.set_encoding(Some("éééé private-encoding".into()));
        request
            .set_user_agent("private-user-agent/1")
            .expect("user-agent");
        request.set_timeout(Duration::from_secs(2));
        request
            .metadata_mut()
            .insert("authorization", "private-token")
            .expect("authorization");
        request
            .metadata_mut()
            .insert("x-request-id", "safe-123")
            .expect("request id");

        let (_, default_parts) = request.clone().into_message_and_parts();
        for shown in [format!("{request:?}"), format!("{default_parts:?}")] {
            for field in [
                "remote_addr",
                "local_addr",
                "peer_identity",
                "peer_cred",
                "scheme",
                "encoding",
                "user_agent",
            ] {
                assert!(
                    shown.contains(&format!("{field}: Some(\"[REDACTED]\")")),
                    "{shown}"
                );
            }
            for secret in [
                "192.0.2.100:51401",
                "127.0.0.1:51402",
                "914217",
                "914218",
                "914219",
                "PeerIdentity",
                "éééé",
                "private-user-agent",
                "private-token",
                "credential@example.invalid",
                "/private.Service/Method",
            ] {
                assert!(!shown.contains(secret), "{shown}");
            }
            assert!(shown.contains("timeout: Some(2s)"), "{shown}");
            assert!(
                shown.contains("\"x-request-id\": \"[REDACTED]\""),
                "{shown}"
            );
            assert!(!shown.contains("safe-123"), "{shown}");
            assert!(
                shown.contains("\"authorization\": \"[REDACTED]\""),
                "{shown}"
            );
        }

        for config in [
            DiagnosticConfig::new().with_raw_identity(true),
            DiagnosticConfig::new().with_consent(true),
        ] {
            request.set_diagnostic_config(config);
            let shown = format!("{request:?}");
            assert!(
                shown.contains("remote_addr: Some(\"[REDACTED]\")"),
                "{shown}"
            );
            assert!(shown.contains("scheme: Some(\"[REDACTED]\")"), "{shown}");
        }

        request.set_diagnostic_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_raw_identity(true)
                .with_max_value_length(7),
        );
        let (_, mut parts) = request.clone().into_message_and_parts();
        for shown in [format!("{request:?}"), format!("{parts:?}")] {
            assert!(
                shown.contains("scheme: Some(\"ééé... [TRUNCATED]\")"),
                "{shown}"
            );
            assert!(
                shown.contains("encoding: Some(\"ééé... [TRUNCATED]\")"),
                "{shown}"
            );
            assert!(
                shown.contains("remote_addr: Some(\"192.0.2... [TRUNCATED]\")"),
                "{shown}"
            );
            assert!(
                shown.contains("peer_cred: Some(\"PeerCre... [TRUNCATED]\")"),
                "{shown}"
            );
            assert!(
                shown.contains("user_agent: Some(\"private... [TRUNCATED]\")"),
                "{shown}"
            );
            for secret in [
                "éééé",
                "192.0.2.100:51401",
                "127.0.0.1:51402",
                "914217",
                "private-user-agent",
                "credential@example.invalid",
                "/private.Service/Method",
            ] {
                assert!(!shown.contains(secret), "{shown}");
            }
            assert!(shown.contains("timeout: Some(2s)"), "{shown}");
            assert!(
                shown.contains("\"authorization\": \"[REDACTED]\""),
                "{shown}"
            );
        }

        parts.set_diagnostic_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_raw_identity(true)
                .with_max_value_length(128),
        );
        let shown = format!("{parts:?}");
        assert!(shown.contains("192.0.2.100:51401"), "{shown}");
        assert!(shown.contains("127.0.0.1:51402"), "{shown}");
        assert!(shown.contains("uid: 914217"), "{shown}");
        assert!(shown.contains("gid: 914218"), "{shown}");
        assert!(shown.contains("pid: Some(914219)"), "{shown}");
        assert!(
            shown.contains("PeerIdentity { certificates: 1 }"),
            "{shown}"
        );
        assert!(!shown.contains("private-cert-leaf"), "{shown}");
        assert!(shown.contains("éééé private-encoding"), "{shown}");
        assert!(shown.contains("private-user-agent/1"), "{shown}");
        assert!(
            shown.contains("\"authorization\": \"[REDACTED]\""),
            "{shown}"
        );

        let rebuilt = Request::<&str>::from_message_and_parts("private-payload", parts);
        assert!(format!("{rebuilt:?}").contains("uid: 914217"));
        assert!(!format!("{rebuilt:?}").contains("private-payload"));
    }

    #[test]
    fn outgoing_debug_names_static_path_and_redacts_authority() {
        let mut req = Request::new(());
        req.metadata_mut().insert("x-trace", "abc").expect("insert");
        req.set_timeout(Duration::from_secs(1));
        let shown = {
            let call = req.outgoing(
                "/svc/Method",
                "127.0.0.1:1",
                false,
                "pbrs-grpc/test",
                crate::ChannelConfig::default(),
            );
            assert_eq!(call.service(), "svc");
            assert_eq!(call.method(), "Method");
            assert_eq!(call.authority(), "127.0.0.1:1");
            assert_eq!(call.user_agent().as_ref(), "pbrs-grpc/test");
            assert_eq!(call.limits(), crate::MessageLimits::default());
            assert_eq!(call.timeout(), Some(Duration::from_secs(1)));
            assert!(call.deadline().is_some());
            assert!(!call.wait_for_ready_is_set());
            assert!(call.rpc_timeout().is_none());
            assert!(!call.waits_for_ready());
            assert!(!call.compresses_outbound());
            assert!(call.accepts_compressed());
            assert!(call.concurrent_rpc_limit().is_none());
            assert_eq!(call.stream_buffer_size(), crate::DEFAULT_STREAM_BUFFER);
            assert_eq!(call.send_buffer_size(), crate::DEFAULT_MAX_SEND_BUFFER_SIZE);
            assert!(!call.connected());
            format!("{call:?}")
        };
        assert!(shown.contains("/svc/Method"), "{shown}");
        assert!(shown.contains("svc"), "{shown}");
        assert!(shown.contains("Method"), "{shown}");
        assert!(shown.contains("authority: \"[REDACTED]\""), "{shown}");
        assert!(!shown.contains("127.0.0.1:1"), "{shown}");
        assert!(shown.contains("http"), "{shown}");
        assert!(shown.contains("user_agent: \"[REDACTED]\""), "{shown}");
        assert!(!shown.contains("pbrs-grpc/test"), "{shown}");
        assert!(shown.contains("x-trace"), "{shown}");
        assert!(shown.contains("\"x-trace\": \"[REDACTED]\""), "{shown}");
        assert!(!shown.contains("\"abc\""), "{shown}");
        assert_eq!(req.metadata().get("x-trace"), Some("abc"));
        assert!(shown.contains("max_decoding"), "{shown}");
        assert!(shown.contains("deadline"), "{shown}");
        assert!(shown.contains("connected: false"), "{shown}");
        let live = req
            .outgoing(
                "/svc/Method",
                "127.0.0.1:1",
                false,
                "pbrs-grpc/test",
                crate::ChannelConfig::default(),
            )
            .with_connected(true);
        assert!(live.connected());
        assert!(format!("{live:?}").contains("connected: true"), "{live:?}");
        let https = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            true,
            "pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert!(format!("{https:?}").contains("https"));
    }

    #[test]
    fn outgoing_deadline_and_wait_for_ready_is_set() {
        let mut req = Request::new(());
        {
            let call = req.outgoing(
                "/svc/Method",
                "127.0.0.1:1",
                false,
                "pbrs-grpc/test",
                crate::ChannelConfig::default(),
            );
            assert!(call.timeout().is_none());
            assert!(call.deadline().is_none());
            assert!(!call.wait_for_ready_is_set());
            assert!(!call.wait_for_ready());
            assert!(!call.compress_is_set());
            assert!(!call.compress());
        }
        req.set_timeout(Duration::from_secs(5));
        req.set_wait_for_ready(false);
        {
            let mut call = req.outgoing(
                "/svc/Method",
                "127.0.0.1:1",
                false,
                "pbrs-grpc/test",
                crate::ChannelConfig::default(),
            );
            assert_eq!(call.timeout(), Some(Duration::from_secs(5)));
            let at = call.deadline().expect("instant");
            let left = at.saturating_duration_since(tokio::time::Instant::now());
            assert!(left <= Duration::from_secs(5));
            assert!(call.wait_for_ready_is_set());
            assert!(!call.wait_for_ready());
            call.clear_wait_for_ready();
            assert!(!call.wait_for_ready_is_set());
            call.set_compress(false);
            assert!(call.compress_is_set());
            assert!(!call.compress());
            call.clear_compress();
            assert!(!call.compress_is_set());
            call.set_timeout(Duration::from_millis(40));
            let tightened = call.deadline().expect("instant");
            let left = tightened.saturating_duration_since(tokio::time::Instant::now());
            assert!(left <= Duration::from_millis(40));
        }
    }

    #[test]
    fn outgoing_large_timeout_keeps_relative_budget_without_instant_overflow() {
        let mut req = Request::new(());
        req.set_timeout(Duration::MAX);
        let call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert_eq!(call.timeout(), Some(Duration::MAX));
        assert_eq!(
            call.deadline().is_some(),
            tokio::time::Instant::now()
                .checked_add(Duration::MAX)
                .is_some()
        );
    }

    #[test]
    fn outgoing_channel_overlays_survive_clear() {
        let mut req = Request::new(());
        let config = crate::ChannelConfig::new()
            .timeout(Duration::from_secs(5))
            .wait_for_ready(true)
            .send_compressed(true)
            .accept_compressed(false)
            .max_concurrent_rpcs(4)
            .stream_buffer(32)
            .max_send_buffer_size(123_456);
        let mut call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "pbrs-grpc/test",
            config,
        );
        assert_eq!(call.rpc_timeout(), Some(Duration::from_secs(5)));
        assert!(call.waits_for_ready());
        assert!(call.compresses_outbound());
        assert!(!call.accepts_compressed());
        assert_eq!(call.concurrent_rpc_limit(), Some(4));
        assert_eq!(call.stream_buffer_size(), 32);
        assert_eq!(call.send_buffer_size(), 123_456);
        // Overlays are not copied onto the per-RPC fields until prepare_outbound.
        assert!(call.timeout().is_none());
        assert!(!call.wait_for_ready_is_set());
        assert!(!call.compress_is_set());
        call.set_timeout(Duration::from_secs(5));
        call.set_wait_for_ready(true);
        call.set_compress(true);
        call.clear_timeout();
        call.clear_wait_for_ready();
        call.clear_compress();
        assert!(call.timeout().is_none());
        assert!(!call.wait_for_ready_is_set());
        assert!(!call.compress_is_set());
        assert_eq!(call.rpc_timeout(), Some(Duration::from_secs(5)));
        assert!(call.waits_for_ready());
        assert!(call.compresses_outbound());
        let shown = format!("{call:?}");
        assert!(shown.contains("rpc_timeout"), "{shown}");
        assert!(shown.contains("waits_for_ready: true"), "{shown}");
        assert!(shown.contains("compresses_outbound: true"), "{shown}");
        assert!(shown.contains("concurrent_rpc_limit: Some(4)"), "{shown}");
        assert!(shown.contains("stream_buffer_size: 32"), "{shown}");
        assert!(shown.contains("send_buffer_size: 123456"), "{shown}");
    }

    #[test]
    fn outgoing_set_user_agent_prefixes_this_rpc() {
        let mut req = Request::new(());
        let mut call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "inventory/2.1 pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert_eq!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
        assert!(!call.user_agent_is_set());
        call.set_user_agent("override/1.0").expect("set");
        assert!(call.user_agent().starts_with("override/1.0 "));
        assert!(call.user_agent().contains("pbrs-grpc/"));
        assert!(call.user_agent_is_set());
        let ua = call.user_agent();
        call.metadata_mut().set("x-ua", ua).expect("stamp");
        let stamped = call.metadata().get("x-ua").expect("x-ua");
        assert!(stamped.starts_with("override/1.0 "), "{stamped}");
        let shown = format!("{call:?}");
        assert!(!shown.contains("override/1.0 "), "{shown}");
        assert!(shown.contains("\"x-ua\": \"[REDACTED]\""), "{shown}");
        call.clear_user_agent();
        assert!(!call.user_agent_is_set());
        assert_eq!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
        let err = call.set_user_agent("bad\nagent").expect_err("http");
        assert_eq!(err.code(), crate::status::Code::InvalidArgument);
    }

    #[test]
    fn request_set_user_agent_prefixes_this_rpc() {
        let mut req = Request::new(());
        assert!(req.user_agent().is_none());
        assert!(!req.user_agent_is_set());
        req.set_user_agent("call-site/1.0").expect("set");
        let override_ua = req.user_agent().expect("override");
        assert!(override_ua.starts_with("call-site/1.0 "), "{override_ua}");
        assert!(override_ua.contains("pbrs-grpc/"), "{override_ua}");
        assert!(req.user_agent_is_set());
        {
            let mut call = req.outgoing(
                "/svc/Method",
                "127.0.0.1:1",
                false,
                "inventory/2.1 pbrs-grpc/test",
                crate::ChannelConfig::default(),
            );
            assert!(call.user_agent_is_set());
            assert!(call.user_agent().starts_with("call-site/1.0 "));
            assert_ne!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
            call.set_user_agent("override/1.0").expect("interceptor");
            assert!(call.user_agent().starts_with("override/1.0 "));
            call.clear_user_agent();
            assert!(!call.user_agent_is_set());
            assert_eq!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
        }
        assert!(!req.user_agent_is_set());
        assert!(req.user_agent().is_none());
        req.set_user_agent("").expect("empty");
        assert!(req.user_agent_is_set());
        assert!(req.user_agent().expect("kernel").starts_with("pbrs-grpc/"));
        req.clear_user_agent();
        let err = req.set_user_agent("bad\nagent").expect_err("http");
        assert_eq!(err.code(), crate::status::Code::InvalidArgument);
    }

    #[test]
    fn call_handle_observes_cancel() {
        let tx = crate::rpc_cancel::RpcCancel::new();
        let call = super::Call::<u32>::new(tx, Box::pin(std::future::pending()));
        let handle = call.handle();
        assert!(!handle.is_cancelled());
        assert!(!call.is_cancelled());
        handle.cancel();
        assert!(handle.is_cancelled());
        assert!(call.is_cancelled());
    }

    #[test]
    fn call_is_fused_after_ready() {
        use futures_core::future::FusedFuture;
        use std::future::Future;
        use std::pin::Pin;
        use std::task::{Context, Poll};

        let tx = crate::rpc_cancel::RpcCancel::new();
        let mut call = super::Call::new(tx, Box::pin(async { Ok::<u32, crate::Status>(1) }));
        assert!(!call.is_terminated());
        let shown = format!("{call:?}");
        assert!(shown.contains("terminated: false"), "{shown}");
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(matches!(
            Pin::new(&mut call).poll(&mut cx),
            Poll::Ready(Ok(1))
        ));
        assert!(call.is_terminated());
        assert!(!call.is_cancelled());
        let shown = format!("{call:?}");
        assert!(shown.contains("terminated: true"), "{shown}");
    }
}

#[cfg(test)]
mod call_drop_signal_tests {
    #![allow(
        clippy::expect_used,
        clippy::panic,
        reason = "controlled call lifecycle regressions"
    )]

    use super::Call;
    use crate::Status;
    use crate::binlog::{BinaryLogFilter, BinaryLogger, CallLogger, EventType, Logger, VecSink};
    use crate::rpc_cancel::{RpcCancel, UnaryCancelLog};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll};

    struct RegisterThenPanic {
        cancel: RpcCancel,
        logger: CallLogger,
        guard: Option<UnaryCancelLog>,
    }

    impl Future for RegisterThenPanic {
        type Output = Result<(), Status>;

        fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
            let guard = self.cancel.observe_unary_cancel(&self.logger);
            self.guard = Some(guard);
            panic!("intentional first-poll panic");
        }
    }

    #[test]
    fn first_poll_panic_keeps_logging_aware_drop() {
        let sink = Arc::new(VecSink::new());
        let logger = BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone())
            .start_call("/test.Service/Method", Logger::Client)
            .expect("enabled");
        let cancel = RpcCancel::new_unary(true);
        let future = RegisterThenPanic {
            cancel: cancel.clone(),
            logger,
            guard: None,
        };
        let mut call = Call::new(cancel, Box::pin(future));
        let handle = call.handle();
        let mut cx = Context::from_waker(std::task::Waker::noop());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _poll = Pin::new(&mut call).poll(&mut cx);
        }));
        assert!(result.is_err(), "future should panic on its first poll");
        drop(call);
        assert!(handle.is_cancelled());
        let events: Vec<_> = sink.records().iter().map(|r| r.entry.event).collect();
        assert_eq!(
            events,
            [EventType::Cancel],
            "first-poll panic must log cancel"
        );
    }
}
