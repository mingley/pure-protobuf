//! RPC messages, call settings and cancellable [`Call`] futures.

use crate::limits::MessageLimits;
use crate::metadata::Metadata;
use crate::server::http_name::HttpStr;
use crate::server::{PeerCred, split_path};
use crate::status::Status;
use crate::telemetry::{diagnostic_debug_value, diagnostic_identity};
use crate::tls::PeerIdentity;
use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

mod call;
mod response;

pub use call::{Call, CallHandle};
pub(crate) use response::ResponsePolicy;
#[cfg(test)]
pub(crate) use response::response_policy_fixture;
pub use response::{Response, ResponseParts};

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

// Shared by Request and Parts. Only Request has the payload and lazily
// publishes transport extensions before a lookup or a split.
#[derive(Clone)]
pub(crate) struct RequestHead {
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
    /// Call-site [`Request::set_user_agent`] / interceptor
    /// [`Outgoing::set_user_agent`] override. `None` uses the channel value.
    pub(crate) user_agent: Option<http::HeaderValue>,
    diagnostic_config: Option<crate::telemetry::DiagnosticConfig>,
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
    pub(crate) head: RequestHead,
    extensions: crate::lazy_ext::LazyExt,
    diagnostic_payload: bool,
}

impl<T> Request<T> {
    /// Wrap a message with empty metadata and no per-call overrides.
    #[must_use]
    pub fn new(message: T) -> Self {
        Self::from_metadata(message, Metadata::new(), None, None, None)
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
        (
            self.message,
            Parts {
                head: self.head,
                extensions: self.extensions.into_inner(),
            },
        )
    }

    /// Wrap a message in previously saved [`Parts`].
    #[must_use]
    pub fn from_message_and_parts<U>(message: U, parts: Parts) -> Request<U> {
        let mut request = Request {
            message,
            head: parts.head,
            extensions: crate::lazy_ext::LazyExt::from_extensions(parts.extensions),
            diagnostic_payload: false,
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
        &self.head.metadata
    }

    /// Edit the initial request metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.head.metadata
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

    /// Build a server telemetry context from the request metadata and
    /// labels. Sensitive headers and payloads are redacted by default.
    #[must_use]
    pub fn telemetry_context(&self) -> crate::telemetry::TelemetryContext<'_> {
        let path = self.path().unwrap_or("");
        let authority = self.authority();
        let labels =
            crate::telemetry::CallLabels::new(path, authority, crate::telemetry::CallRole::Server);
        let mut ctx =
            crate::telemetry::TelemetryContext::new(labels).with_metadata(&self.head.metadata);
        if let Some(config) = &self.head.diagnostic_config {
            ctx = ctx.with_config(config.clone());
        }
        ctx
    }

    /// Set the client's relative timeout for this call (`grpc-timeout`).
    ///
    /// In a server handler, changing this field leaves the enforced
    /// [deadline](Self::deadline) in place.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.head.timeout = Some(timeout);
    }

    /// Remove the relative timeout. A channel or service default can still
    /// supply one when the client dispatches this request.
    pub fn clear_timeout(&mut self) {
        self.head.timeout = None;
    }

    /// The relative timeout, if set.
    ///
    /// On the server this starts at the effective duration chosen at dispatch
    /// from the client, server and interceptor limits. It does not count down.
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.head.timeout
    }

    /// The absolute deadline enforced by the server, if any.
    ///
    /// To forward the remaining budget, set the downstream timeout to
    /// `deadline.saturating_duration_since(tokio::time::Instant::now())`.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.head.deadline
    }

    /// Choose whether to wait for the channel to connect.
    ///
    /// `false` overrides [`crate::Channel::wait_for_ready`] and lets the call
    /// fail with [`crate::Code::Unavailable`]. When enabling this on a lazy
    /// channel, set a [timeout](Self::set_timeout) so an unreachable peer
    /// cannot leave the call waiting indefinitely.
    pub fn set_wait_for_ready(&mut self, wait: bool) {
        self.head.wait_for_ready = Some(wait);
    }

    /// Remove the wait-for-ready override so channel defaults can apply.
    pub fn clear_wait_for_ready(&mut self) {
        self.head.wait_for_ready = None;
    }

    /// The wait-for-ready setting, or `false` when unset.
    #[must_use]
    pub fn wait_for_ready(&self) -> bool {
        self.head.wait_for_ready.unwrap_or(false)
    }

    /// Whether wait-for-ready was set, including an explicit `false`.
    #[must_use]
    pub fn wait_for_ready_is_set(&self) -> bool {
        self.head.wait_for_ready.is_some()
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
        self.head.compress = Some(compress);
    }

    /// Remove the compression override so channel defaults can apply.
    pub fn clear_compress(&mut self) {
        self.head.compress = None;
    }

    /// The outbound compression setting, or `false` when unset.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.head.compress.unwrap_or(false)
    }

    /// Whether compression was set, including an explicit `false`.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.head.compress.is_some()
    }

    /// The full per-call `user-agent` override, if set and visible as text.
    ///
    /// To inspect the effective value in a client interceptor, use
    /// [`Outgoing::user_agent`].
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.head
            .user_agent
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
        self.head.user_agent = Some(crate::wire::user_agent_value(prefix.as_ref())?);
        Ok(())
    }

    /// Whether the request overrides the channel's `user-agent`.
    #[must_use]
    pub fn user_agent_is_set(&self) -> bool {
        self.head.user_agent.is_some()
    }

    /// Restore the channel's `user-agent`.
    pub fn clear_user_agent(&mut self) {
        self.head.user_agent = None;
    }

    /// Whether the received request message was compressed.
    ///
    /// Returns `false` for locally built requests and for streaming inputs.
    /// For client or bidirectional streams, inspect each [`crate::Framed`] item.
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.head.compressed
    }

    /// The remote socket address, if available on the server.
    #[must_use]
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.head.remote_addr
    }

    /// The server's local socket address, if supplied by the transport.
    ///
    /// TCP reports the accepted socket's address. Custom transports can
    /// provide one through [`crate::Incoming::peer`].
    #[must_use]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.head.local_addr
    }

    /// The client certificate chain on a mutual TLS connection.
    ///
    /// Anonymous TLS and cleartext connections have no chain. A custom
    /// transport can supply an identity through [`crate::Incoming::peer`].
    #[must_use]
    pub fn peer_identity(&self) -> Option<&PeerIdentity> {
        self.head.peer_identity.as_ref()
    }

    /// Unix peer credentials, if the server obtained them from the socket
    /// or from [`crate::Incoming::peer`].
    #[must_use]
    pub fn peer_cred(&self) -> Option<PeerCred> {
        self.head.peer_cred
    }

    /// The client's original `grpc-timeout` before server and interceptor
    /// limits, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.head.peer_timeout
    }

    /// The server's [configured timeout](crate::Server::timeout), if any.
    ///
    /// See [`Self::timeout`] for the duration after client and interceptor
    /// limits apply.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.head.rpc_timeout
    }

    /// Whether the client advertised gzip in `grpc-accept-encoding`.
    ///
    /// This governs support for gzip responses even when the request itself
    /// was uncompressed. Locally built requests return `false`.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.head.accepts_gzip
    }

    /// Whether the server enables response compression by default.
    ///
    /// The selected encoding still needs peer support.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.head.compresses_outbound
    }

    /// The server's gzip compression level. New requests use
    /// [`crate::DEFAULT_GZIP_COMPRESSION_LEVEL`].
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.head.gzip_level
    }

    /// Whether the server accepts compressed requests. Defaults to `true`.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.head.accepts_compressed
    }

    /// The server's [concurrent RPC limit](crate::Server::max_concurrent_rpcs),
    /// if configured. Excess calls fail with [`crate::Code::ResourceExhausted`]
    /// before reaching the handler.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.head.concurrent_rpc_limit
    }

    /// The server's HTTP/2 send buffer threshold in bytes.
    ///
    /// This threshold is independent of frame sizes and flow-control windows.
    /// New requests use [`crate::DEFAULT_MAX_SEND_BUFFER_SIZE`].
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.head.send_buffer_size
    }

    /// The incoming `grpc-encoding` for the call, or `None` for identity
    /// or a locally built request. See [`Self::compressed`] for the flag on
    /// the individual message.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.head.encoding.as_deref()
    }

    /// Whether this server RPC was cancelled or finished.
    ///
    /// Locally built requests return `false`. Use [`Self::cancelled`] to wait.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.head
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.is_cancelled())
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
        crate::server::drain::wait_cancel(self.head.cancel.clone())
    }

    pub(crate) fn set_cancel(&mut self, flag: Arc<crate::server::drain::CancelFlag>) {
        self.head.cancel = Some(flag);
    }

    /// The incoming HTTP/2 `:authority`, such as `example.org:443`.
    ///
    /// This is a client-supplied routing value and can differ from TLS SNI.
    #[must_use]
    pub fn authority(&self) -> Option<&str> {
        self.head.authority.as_deref()
    }

    /// The incoming scheme, usually `http` or `https`.
    ///
    /// Built-in TCP and Unix transports report the transport scheme.
    /// [`crate::Server::serve_connection`] and custom connections without a
    /// scheme from [`crate::Incoming::peer`] can expose a peer-supplied value.
    /// Do not use it as proof of TLS.
    #[must_use]
    pub fn scheme(&self) -> Option<&str> {
        self.head.scheme.as_deref()
    }

    /// The incoming gRPC path, such as `/helloworld.Greeter/SayHello`.
    ///
    /// New requests have no path. The generated client supplies it at dispatch.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.head.path.as_deref()
    }

    /// The service in [`Self::path`], such as `helloworld.Greeter`.
    ///
    /// Returns `None` for an absent path and `Some("")` if it cannot be split.
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method in [`Self::path`], such as `SayHello`.
    ///
    /// Returns `None` for an absent path and `Some("")` if it cannot be split.
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).1)
    }

    /// The server's message limits for this call. Locally built requests
    /// return `None` even when the channel has limits.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.head.limits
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
            head: RequestHead {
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
                user_agent: None,
                diagnostic_config: None,
            },
            extensions: crate::lazy_ext::LazyExt::new(),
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
        self.head.authority = authority;
        self.head.scheme = scheme;
        self.head.path = path;
        self.publish_existing_connect_info();
    }

    pub(crate) fn set_deadline(&mut self, at: tokio::time::Instant) {
        self.head.deadline = Some(at);
    }

    pub(crate) fn set_peer_cred(&mut self, cred: Option<PeerCred>) {
        self.head.peer_cred = cred;
    }

    pub(crate) fn set_limits(&mut self, limits: MessageLimits) {
        self.head.limits = Some(limits);
    }

    pub(crate) fn set_compressed(&mut self, compressed: bool) {
        self.head.compressed = compressed;
    }

    pub(crate) fn set_peer_timeout(&mut self, timeout: Option<Duration>) {
        self.head.peer_timeout = timeout;
    }

    pub(crate) fn set_rpc_timeout(&mut self, timeout: Option<Duration>) {
        self.head.rpc_timeout = timeout;
    }

    pub(crate) fn set_accepts_gzip(&mut self, accepts: bool) {
        self.head.accepts_gzip = accepts;
    }

    pub(crate) fn set_compresses_outbound(&mut self, gzip: bool) {
        self.head.compresses_outbound = gzip;
    }

    pub(crate) fn set_gzip_level(&mut self, level: u32) {
        self.head.gzip_level = level;
    }

    pub(crate) fn set_accepts_compressed(&mut self, accept: bool) {
        self.head.accepts_compressed = accept;
    }

    pub(crate) fn set_concurrent_rpc_limit(&mut self, n: Option<usize>) {
        self.head.concurrent_rpc_limit = n;
    }

    pub(crate) fn set_send_buffer_size(&mut self, bytes: usize) {
        self.head.send_buffer_size = bytes;
    }

    pub(crate) fn set_encoding(&mut self, encoding: Option<String>) {
        self.head.encoding = encoding;
    }

    pub(crate) fn set_lazy_extensions(&mut self, extensions: crate::lazy_ext::LazyExt) {
        self.extensions = extensions;
        // Context can arrive before set_http installs the transport scheme.
        // Let set_http classify it once, without inventing cleartext TLS info.
        if self.head.scheme.is_some() {
            self.publish_existing_connect_info();
        }
    }

    // Nonempty user context is moved into its final map. Add transport facts
    // while exclusive, so the first shared lookup never clones user values.
    fn publish_existing_connect_info(&mut self) {
        if let Some(map) = self.extensions.initialized_mut() {
            insert_connect_info(
                map,
                self.head.scheme.as_deref(),
                self.head.remote_addr,
                self.head.local_addr,
                self.head.peer_identity.as_ref(),
            );
        }
    }

    /// TCP and TLS connect info are derived from the address fields. Handlers
    /// that never read the map do not hash it.
    fn publish_connect_info(&self) {
        let remote_addr = self.head.remote_addr;
        let local_addr = self.head.local_addr;
        if remote_addr.is_none() && local_addr.is_none() {
            return;
        }
        let https = self.head.scheme.as_deref() == Some("https");
        let identity = self.head.peer_identity.as_ref();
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

    /// The label for an observed call. Costs one check without extensions.
    pub(crate) fn take_telemetry_label(&mut self) -> Option<crate::telemetry::TelemetryLabel> {
        self.extensions.initialized_mut()?.remove()
    }

    /// Hooks from [`Outgoing::on_end`]. Costs one check without extensions.
    pub(crate) fn take_end_hooks(&mut self) -> Option<crate::interceptor::CallHooks> {
        self.extensions.initialized_mut()?.remove()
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
            user_agent: &mut self.head.user_agent,
            limits: config.limits(),
            rpc_timeout: config.rpc_timeout(),
            waits_for_ready: config.waits_for_ready(),
            compresses_outbound: config.compresses_outbound(),
            accepts_compressed: config.accepts_compressed(),
            gzip_level: config.gzip_level(),
            concurrent_rpc_limit: config.concurrent_rpc_limit(),
            stream_buffer_size: config.stream_buffer_size(),
            send_buffer_size: config.send_buffer_size(),
            metadata: &mut self.head.metadata,
            timeout: &mut self.head.timeout,
            wait_for_ready: &mut self.head.wait_for_ready,
            compress: &mut self.head.compress,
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

    /// Run `hook` once with the final status of this call.
    ///
    /// A call with a response stream ends when the stream ends or is dropped.
    /// Retries share one end. Hooks run in reverse order. The hook is dropped
    /// without running if the call is never polled, or if it carries a Tonic
    /// body through [`crate::Channel`]'s Tower service. Keep it short, because
    /// it runs on the task that finished the call.
    pub fn on_end(&mut self, hook: impl FnOnce(&Status) + Send + 'static) {
        self.extensions
            .get_or_insert_default::<crate::interceptor::CallHooks>()
            .push(hook);
    }

    /// Run `hook` before each attempt of this call.
    #[cfg(feature = "otel")]
    pub(crate) fn on_attempt<E: FnOnce(&Status) + Send + Sync + 'static>(
        &mut self,
        hook: impl Fn(&crate::interceptor::AttemptStart, &mut Metadata) -> E + Send + Sync + 'static,
    ) {
        self.extensions
            .get_or_insert_default::<crate::interceptor::CallHooks>()
            .push_attempt(hook);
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

/// A request with empty metadata, as from [`Request::new`].
impl<T> From<T> for Request<T> {
    fn from(message: T) -> Self {
        Self::new(message)
    }
}

impl<T: fmt::Debug> fmt::Debug for Request<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message_display: &dyn fmt::Debug = if self.is_diagnostic_payload_allowed() {
            &self.message
        } else {
            &"[REDACTED]"
        };
        let config = self.head.diagnostic_config.as_ref();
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
            .field("metadata", &self.head.metadata)
            .field("timeout", &self.head.timeout)
            .field("deadline", &self.head.deadline)
            .field("compress", &self.head.compress)
            .field("compressed", &self.head.compressed)
            .field(
                "remote_addr",
                &self
                    .head
                    .remote_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "local_addr",
                &self
                    .head
                    .local_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_identity",
                &self
                    .head
                    .peer_identity
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_cred",
                &self
                    .head
                    .peer_cred
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field("authority", &authority)
            .field("scheme", &scheme)
            .field("path", &path)
            .field("service", &service)
            .field("method", &method)
            .field("wait_for_ready", &self.head.wait_for_ready)
            .field("limits", &self.head.limits)
            .field("peer_timeout", &self.head.peer_timeout)
            .field("rpc_timeout", &self.head.rpc_timeout)
            .field("accepts_gzip", &self.head.accepts_gzip)
            .field("compresses_outbound", &self.head.compresses_outbound)
            .field("gzip_level", &self.head.gzip_level)
            .field("accepts_compressed", &self.head.accepts_compressed)
            .field("concurrent_rpc_limit", &self.head.concurrent_rpc_limit)
            .field("send_buffer_size", &self.head.send_buffer_size)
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
    head: RequestHead,
    extensions: http::Extensions,
}

impl Parts {
    /// Initial request metadata.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.head.metadata
    }

    /// Edit the initial request metadata.
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        &mut self.head.metadata
    }

    /// Set the diagnostic policy for these parts and any rebuilt request.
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

    /// Build a server telemetry context from the request metadata and labels.
    #[must_use]
    pub fn telemetry_context(&self) -> crate::telemetry::TelemetryContext<'_> {
        let path = self.path().unwrap_or("");
        let authority = self.authority();
        let labels =
            crate::telemetry::CallLabels::new(path, authority, crate::telemetry::CallRole::Server);
        let mut ctx =
            crate::telemetry::TelemetryContext::new(labels).with_metadata(&self.head.metadata);
        if let Some(config) = &self.head.diagnostic_config {
            ctx = ctx.with_config(config.clone());
        }
        ctx
    }

    /// The relative timeout. See [`Request::timeout`].
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.head.timeout
    }

    /// Set a relative timeout without changing the server's deadline.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.head.timeout = Some(timeout);
    }

    /// Clear the relative timeout. Client defaults can still apply.
    pub fn clear_timeout(&mut self) {
        self.head.timeout = None;
    }

    /// The absolute deadline enforced by the server, if any.
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.head.deadline
    }

    /// The outbound compression setting, or `false` when unset.
    #[must_use]
    pub fn compress(&self) -> bool {
        self.head.compress.unwrap_or(false)
    }

    /// Whether the request includes a compression setting.
    #[must_use]
    pub fn compress_is_set(&self) -> bool {
        self.head.compress.is_some()
    }

    /// Enable or disable compression of outgoing request messages.
    pub fn set_compress(&mut self, compress: bool) {
        self.head.compress = Some(compress);
    }

    /// Remove the request's compression override.
    pub fn clear_compress(&mut self) {
        self.head.compress = None;
    }

    /// Whether the received request message was compressed.
    /// See [`Request::compressed`] for streaming inputs.
    #[must_use]
    pub fn compressed(&self) -> bool {
        self.head.compressed
    }

    /// The wait-for-ready setting, or `false` when unset.
    #[must_use]
    pub fn wait_for_ready(&self) -> bool {
        self.head.wait_for_ready.unwrap_or(false)
    }

    /// Whether the request includes a wait-for-ready setting.
    #[must_use]
    pub fn wait_for_ready_is_set(&self) -> bool {
        self.head.wait_for_ready.is_some()
    }

    /// Choose whether to wait for a connection. See [`Request::set_wait_for_ready`].
    pub fn set_wait_for_ready(&mut self, wait: bool) {
        self.head.wait_for_ready = Some(wait);
    }

    /// Remove the wait-for-ready override.
    pub fn clear_wait_for_ready(&mut self) {
        self.head.wait_for_ready = None;
    }

    /// The full per-call `user-agent` override, if set and visible as text.
    #[must_use]
    pub fn user_agent(&self) -> Option<&str> {
        self.head
            .user_agent
            .as_ref()
            .and_then(|value| value.to_str().ok())
    }

    /// Set a `user-agent` prefix. See [`Request::set_user_agent`] for validation.
    pub fn set_user_agent(&mut self, prefix: impl AsRef<str>) -> Result<(), Status> {
        self.head.user_agent = Some(crate::wire::user_agent_value(prefix.as_ref())?);
        Ok(())
    }

    /// Whether the request overrides the channel's `user-agent`.
    #[must_use]
    pub fn user_agent_is_set(&self) -> bool {
        self.head.user_agent.is_some()
    }

    /// Restore the channel's `user-agent`.
    pub fn clear_user_agent(&mut self) {
        self.head.user_agent = None;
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
        self.head.remote_addr
    }

    /// The server's local socket address, if available.
    #[must_use]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.head.local_addr
    }

    /// The client certificate chain, if supplied by the transport.
    #[must_use]
    pub fn peer_identity(&self) -> Option<&PeerIdentity> {
        self.head.peer_identity.as_ref()
    }

    /// Unix peer credentials, if available.
    #[must_use]
    pub fn peer_cred(&self) -> Option<PeerCred> {
        self.head.peer_cred
    }

    /// The client's original `grpc-timeout`, if supplied.
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.head.peer_timeout
    }

    /// The configured server timeout, if any.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.head.rpc_timeout
    }

    /// Whether the client advertised support for gzip responses.
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        self.head.accepts_gzip
    }

    /// Whether the server enables response compression by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.head.compresses_outbound
    }

    /// The server's gzip compression level.
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.head.gzip_level
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.head.accepts_compressed
    }

    /// The server's concurrent RPC limit, if configured.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.head.concurrent_rpc_limit
    }

    /// The server's HTTP/2 send buffer threshold in bytes.
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.head.send_buffer_size
    }

    /// The incoming `grpc-encoding`, or `None` for identity or a local request.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        self.head.encoding.as_deref()
    }

    /// Whether the server RPC was cancelled or finished.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.head
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.is_cancelled())
    }

    /// Wait for the RPC to end. See [`Request::cancelled`] for timing.
    #[must_use = "cancelled does nothing unless awaited"]
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        crate::server::drain::wait_cancel(self.head.cancel.clone())
    }

    /// The incoming HTTP/2 `:authority`, if supplied.
    #[must_use]
    pub fn authority(&self) -> Option<&str> {
        self.head.authority.as_deref()
    }

    /// The incoming scheme. See [`Request::scheme`] before trusting this value.
    #[must_use]
    pub fn scheme(&self) -> Option<&str> {
        self.head.scheme.as_deref()
    }

    /// The incoming gRPC method path, if present.
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.head.path.as_deref()
    }

    /// The service name from [`Request::service`].
    #[must_use]
    pub fn service(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).0)
    }

    /// The method name from [`Request::method`].
    #[must_use]
    pub fn method(&self) -> Option<&str> {
        self.head.path.as_deref().map(|p| split_path(p).1)
    }

    /// The server's message limits for the call, if available.
    #[must_use]
    pub fn limits(&self) -> Option<MessageLimits> {
        self.head.limits
    }
}

impl fmt::Debug for Parts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let config = self.head.diagnostic_config.as_ref();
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
            .field("metadata", &self.head.metadata)
            .field("timeout", &self.head.timeout)
            .field("deadline", &self.head.deadline)
            .field("compress", &self.head.compress)
            .field("compressed", &self.head.compressed)
            .field(
                "remote_addr",
                &self
                    .head
                    .remote_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "local_addr",
                &self
                    .head
                    .local_addr
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_identity",
                &self
                    .head
                    .peer_identity
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field(
                "peer_cred",
                &self
                    .head
                    .peer_cred
                    .as_ref()
                    .map(|value| diagnostic_debug_value(value, config)),
            )
            .field("authority", &authority)
            .field("scheme", &scheme)
            .field("path", &path)
            .field("service", &service)
            .field("method", &method)
            .field("wait_for_ready", &self.head.wait_for_ready)
            .field("limits", &self.head.limits)
            .field("peer_timeout", &self.head.peer_timeout)
            .field("rpc_timeout", &self.head.rpc_timeout)
            .field("accepts_gzip", &self.head.accepts_gzip)
            .field("compresses_outbound", &self.head.compresses_outbound)
            .field("gzip_level", &self.head.gzip_level)
            .field("accepts_compressed", &self.head.accepts_compressed)
            .field("concurrent_rpc_limit", &self.head.concurrent_rpc_limit)
            .field("send_buffer_size", &self.head.send_buffer_size)
            .field("encoding", &encoding)
            .field("cancelled", &self.is_cancelled())
            .field("extensions", &self.extensions.len())
            .field("user_agent", &user_agent)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod call_drop_signal_tests;
