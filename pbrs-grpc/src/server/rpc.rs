//! One inbound RPC before its call shape is chosen: [`Rpc`].

#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use super::accept::Incoming;
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use super::accept::Server;
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use super::accept::{IncomingAccept, PeerCred};
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use super::dispatch::Service;
use super::drain::{
    CancelOnDrop, Prepared, hold_cancel, notify_deadline, run_handler, send_stream_response,
    send_unary_response,
};
#[cfg(feature = "grpc-web")]
use super::drain::{send_web_stream_response, send_web_unary_response};
use super::http_name::HttpStr;
use super::router::split_path;
use crate::codec::CodecMessage;
use crate::compression::CompressionAlgorithm;
use crate::config::ServerConfig;
use crate::limits::{ByteBudgetTracker, MessageLimits};
use crate::metadata::Metadata;
use crate::request::{Request, Response};
use crate::status::{Code, Status};
use crate::stream::Streaming;
use crate::telemetry::{
    CallLabels, CallRole, CancellationEvent, CancellationReason, DiagnosticConfig,
    LifecycleObserver, OwnedCallLabels, RejectionEvent, RejectionReason, diagnostic_debug_value,
    diagnostic_identity,
};
use crate::tls::PeerIdentity;
use crate::transport::h2::{RecvStream, SendResponse};
use crate::wire::{WireStream, read_one_message, send_trailers_only};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

#[cfg(not(feature = "tonic"))]
pub(crate) struct NativeRequest {
    uri: http::Uri,
    recv: RecvStream,
}

#[cfg(not(feature = "tonic"))]
impl NativeRequest {
    pub(crate) fn from_http(request: http::Request<RecvStream>) -> Self {
        let (parts, recv) = request.into_parts();
        Self {
            uri: parts.uri,
            recv,
        }
    }

    fn uri(&self) -> &http::Uri {
        &self.uri
    }

    fn into_body(self) -> RecvStream {
        self.recv
    }
}

/// One inbound RPC, before its call shape has been chosen.
///
/// Consume it with exactly one of [`Self::unary`],
/// [`Self::client_streaming`], [`Self::server_streaming`],
/// [`Self::bidi_streaming`], or [`Self::unimplemented`]. Each one owns the
/// full response: headers, message frames, and `grpc-status` trailers.
///
/// An [`crate::Interceptor`] may mutate [`Self::metadata_mut`], cap the
/// deadline with [`Self::set_timeout`], inspect the server overlay with
/// [`Self::rpc_timeout`], attach typed state on
/// [`Self::extensions_mut`], or turn the RPC away with [`Self::reject`].
pub struct Rpc {
    pub(crate) accepted_at: tokio::time::Instant,
    pub(crate) accepted_peer_timeout: Option<Duration>,
    pub(crate) call_cancel: Arc<super::drain::CancelFlag>,
    #[cfg(feature = "tonic")]
    pub(crate) request: http::Request<RecvStream>,
    #[cfg(not(feature = "tonic"))]
    pub(crate) request: NativeRequest,
    pub(crate) respond: SendResponse,
    pub(crate) config: Arc<ServerConfig>,
    pub(crate) remote_addr: Option<SocketAddr>,
    pub(crate) local_addr: Option<SocketAddr>,
    pub(crate) peer_identity: Option<PeerIdentity>,
    pub(crate) peer_cred: Option<PeerCred>,
    pub(crate) transport_scheme: Option<&'static str>,
    #[cfg(feature = "grpc-web")]
    pub(crate) web: Option<crate::web::WebContext>,
    pub(crate) extensions: crate::lazy_ext::LazyExt,
    pub(crate) metadata: Metadata,
    // The map itself can be replaced with an unmodified clone of another
    // request. Its own mutation flag cannot tell us whether that happened.
    pub(super) metadata_borrowed_mut: bool,
    pub(crate) diagnostic_config: Option<DiagnosticConfig>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) response_interceptor: Option<crate::interceptor::ResponseHook>,
    pub(crate) byte_budget: ByteBudgetTracker,
    pub(crate) observer: Option<Arc<dyn LifecycleObserver>>,
    pub(crate) binlog: Option<crate::binlog::CallLogger>,
    /// Channelz server owning this RPC, for call counters.
    pub(crate) channelz_server: Option<crate::channelz::ServerId>,
    /// Channelz socket serving this RPC, for stream/message counters.
    pub(crate) channelz_socket: Option<crate::channelz::SocketId>,
    /// Accept-loop classification of the request headers. When `classified`,
    /// dispatch does not walk the block again.
    pub(crate) stock_facts: crate::wire::headers::StockFacts,
}

impl std::fmt::Debug for Rpc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let config = self.diagnostic_config.as_ref();
        f.debug_struct("Rpc")
            .field(
                "authority",
                &self
                    .authority()
                    .map(|value| diagnostic_identity(value, config)),
            )
            .field("path", &diagnostic_identity(self.path(), config))
            .field("service", &diagnostic_identity(self.service(), config))
            .field("method", &diagnostic_identity(self.method(), config))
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
            .field(
                "scheme",
                &self
                    .scheme()
                    .map(|value| diagnostic_identity(value, config)),
            )
            .field("metadata", &self.metadata)
            .field("timeout", &self.timeout)
            .field("rpc_timeout", &self.rpc_timeout())
            .field("peer_timeout", &self.peer_timeout())
            .field("observer", &self.observer.is_some())
            .field("effective_timeout", &self.effective_timeout())
            .field("deadline", &self.deadline())
            .field("limits", &self.limits())
            .field("accepts_gzip", &self.accepts_gzip())
            .field("compresses_outbound", &self.compresses_outbound())
            .field("gzip_level", &self.gzip_level())
            .field("accepts_compressed", &self.accepts_compressed())
            .field("concurrent_rpc_limit", &self.concurrent_rpc_limit())
            .field("send_buffer_size", &self.send_buffer_size())
            .field("byte_budget_allocated", &self.byte_budget.allocated())
            .field(
                "encoding",
                &self
                    .encoding()
                    .map(|value| diagnostic_identity(value, config)),
            )
            .field("extensions", &self.extensions.len())
            .finish_non_exhaustive()
    }
}

impl Rpc {
    /// Full request path, e.g. `/helloworld.Greeter/SayHello`.
    ///
    /// Generated handlers see the same value on [`Request::path`]. Bind it
    /// before [`Self::metadata_mut`]: `let path = rpc.path();`. Visible on
    /// every call shape.
    #[must_use]
    pub fn path(&self) -> &str {
        self.request.uri().path()
    }

    /// Service half of the path, e.g. `helloworld.Greeter`.
    ///
    /// Generated handlers see the same value on [`Request::service`].
    /// Applies to every call shape.
    #[must_use]
    pub fn service(&self) -> &str {
        split_path(self.path()).0
    }

    /// Method half of the path, e.g. `SayHello`.
    ///
    /// Generated handlers see the same value on [`Request::method`].
    /// Applies to every call shape.
    #[must_use]
    pub fn method(&self) -> &str {
        split_path(self.path()).1
    }

    /// HTTP/2 `:authority` the peer sent, e.g. `127.0.0.1:50051` or
    /// `localhost` on a Unix socket.
    ///
    /// TLS uses the client's [`crate::Target`], not SNI, unless
    /// [`crate::Channel::origin`] overrode `:authority` on that clone.
    /// Applies to every call shape.
    #[must_use]
    pub fn authority(&self) -> Option<&str> {
        self.request
            .uri()
            .authority()
            .map(http::uri::Authority::as_str)
    }

    /// HTTP/2 `:scheme` for this RPC (`http` on h2c, `https` on TLS).
    ///
    /// On TCP and Unix this is the transport, not whatever the peer wrote:
    /// a cleartext connection reports `http` even if the preface claimed
    /// `https`. The default [`Incoming`] and [`Server::serve_connection`] keep
    /// the peer's `:scheme`. [`Incoming::peer`] can set a transport scheme.
    /// Applies to every call shape.
    #[must_use]
    pub fn scheme(&self) -> Option<&str> {
        self.transport_scheme
            .or_else(|| self.request.uri().scheme_str())
    }

    /// Peer address, when the transport exposed one.
    ///
    /// TCP fills this from accept. [`Incoming`] copies the `SocketAddr` from
    /// [`IncomingAccept`] unless [`Incoming::peer`] replaces it. Unix and
    /// [`Server::serve_connection`] yield `None`. Applies to every call shape.
    #[must_use]
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote_addr
    }

    /// Local address of this connection, when the transport exposed one.
    ///
    /// On TCP this is `TcpStream::local_addr` (the interface the peer hit),
    /// not the listener bind address if that was `0.0.0.0`. Unix and
    /// [`Server::serve_connection`] yield `None`. The default [`Incoming`]
    /// leaves it unset; [`Incoming::peer`] can fill it. Applies to every call
    /// shape.
    #[must_use]
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    /// Client certificate chain from mTLS, when the peer presented one.
    ///
    /// Leaf first, DER-encoded. TLS without client authentication, h2c,
    /// Unix, the default [`Incoming`], and [`Server::serve_connection`] yield
    /// `None`. [`Incoming::peer`] can supply a chain the acceptor already
    /// verified ([`PeerIdentity::from_der_certs`]). The kernel does not parse
    /// X.509. Applies to every call shape.
    #[must_use]
    pub fn peer_identity(&self) -> Option<&PeerIdentity> {
        self.peer_identity.as_ref()
    }

    /// Unix-socket peer credentials (`SO_PEERCRED`), when the accept loop
    /// filled them.
    ///
    /// Same-process tests see this process's uid/gid/`pid`. TCP, TLS, the
    /// default [`Incoming`], and [`Server::serve_connection`] yield `None`.
    /// [`Incoming::peer`] can supply credentials the acceptor already probed.
    /// Applies to every call shape.
    #[must_use]
    pub fn peer_cred(&self) -> Option<PeerCred> {
        self.peer_cred
    }

    /// Request metadata the handler will see.
    ///
    /// Same map as [`Request::metadata`] after an interceptor returns `Ok`.
    /// Bind it if you need more than one lookup: `let md = rpc.metadata()`.
    #[must_use]
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Mutate inbound metadata the handler will see.
    ///
    /// Insert, or strip with [`Metadata::remove`] / [`Metadata::remove_bin`].
    /// Individual reserved keys such as `grpc-timeout` cannot be inserted or
    /// removed here. Replacing the entire map with a clone from another
    /// request can tighten the deadline. It never changes [`Self::peer_timeout`].
    pub fn metadata_mut(&mut self) -> &mut Metadata {
        self.metadata_borrowed_mut = true;
        &mut self.metadata
    }

    /// Attach diagnostic configuration to this RPC and its handler request.
    ///
    /// Debug still masks identity unless both consent and raw identity are
    /// enabled; opted-in identity values obey the configured byte limit.
    pub fn set_diagnostic_config(&mut self, config: DiagnosticConfig) -> &mut Self {
        self.diagnostic_config = Some(config);
        self
    }

    /// Cap this RPC's deadline. Combined with the client's `grpc-timeout` and
    /// [`ServerConfig::timeout`] as the soonest of the three; an interceptor
    /// can only tighten, not extend. Calling this twice keeps the sooner
    /// value. Values below 1 ms are raised to 1 ms. This is the handler's
    /// deadline on every call shape.
    /// The duration is measured from header acceptance, so a cap introduced
    /// later also consumes time already spent waiting in the service.
    ///
    pub fn set_timeout(&mut self, timeout: Duration) {
        let timeout = timeout.max(Duration::from_millis(1));
        self.timeout = Some(match self.timeout {
            Some(prev) => prev.min(timeout),
            None => timeout,
        });
        let _deadline = self.deadline();
    }

    /// Deadline cap an interceptor set with [`Self::set_timeout`], if any.
    ///
    /// This is not the effective deadline: that also includes the client's
    /// `grpc-timeout` and [`ServerConfig::timeout`]. See
    /// [`Self::effective_timeout`]. The server overlay itself is
    /// [`Self::rpc_timeout`].
    #[must_use]
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// Server [`ServerConfig::timeout`] overlay.
    ///
    /// Distinct from [`Self::timeout`] (an interceptor cap),
    /// [`Self::peer_timeout`] (the client's `grpc-timeout`), and
    /// [`Self::effective_timeout`] (the soonest of the three). This is the
    /// server policy even after [`Self::set_timeout`]. Same value as
    /// [`crate::Server::rpc_timeout`]. Generated handlers see it on
    /// [`Request::rpc_timeout`].
    /// Response interceptors see the same duration on [`crate::Response::rpc_timeout`].
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.config.rpc_timeout()
    }

    /// The client's `grpc-timeout`, if it sent one.
    ///
    /// Independent of [`Self::timeout`], which is only an interceptor cap,
    /// and of [`Self::rpc_timeout`], which is the server overlay.
    /// [`Self::effective_timeout`] is the soonest of this, the server cap,
    /// and the interceptor cap. Generated handlers see the same value on
    /// [`Request::peer_timeout`].
    /// Response interceptors see the same duration on [`crate::Response::peer_timeout`].
    #[must_use]
    pub fn peer_timeout(&self) -> Option<Duration> {
        self.accepted_peer_timeout
    }

    /// Deadline the handler will run under: the soonest of the client's
    /// `grpc-timeout`, [`ServerConfig::timeout`], and [`Self::set_timeout`].
    /// Response interceptors see the same duration on [`crate::Response::timeout`].
    #[must_use]
    pub fn effective_timeout(&self) -> Option<Duration> {
        // Admission already parsed the original timeout. After mutable
        // access, also check the current map and retain the original cap.
        debug_assert!(self.metadata_borrowed_mut || !self.metadata.is_mutated());
        let base = if !self.metadata_borrowed_mut {
            crate::wire::soonest(self.config.rpc_timeout(), self.accepted_peer_timeout)
        } else {
            crate::wire::soonest(
                crate::wire::effective_timeout(
                    self.metadata.all_headers(),
                    self.config.rpc_timeout(),
                ),
                self.accepted_peer_timeout,
            )
        };
        crate::wire::soonest(
            base,
            crate::wire::soonest(
                self.timeout,
                self.call_cancel
                    .deadline
                    .at()
                    .map(|at| at.saturating_duration_since(self.accepted_at)),
            ),
        )
    }

    /// Absolute Instant matching [`Self::effective_timeout`].
    ///
    /// Measured from local acceptance of the request headers. Waiting before
    /// selecting a call shape consumes the same budget. Interceptors can only
    /// tighten this Instant; metadata edits and repeated getters cannot renew it.
    /// An overflowing duration imposes no representable additional cap. Visible
    /// on every call shape.
    /// Response interceptors see the same Instant as [`Request::deadline`] on [`crate::Response::deadline`].
    #[must_use]
    pub fn deadline(&self) -> Option<tokio::time::Instant> {
        self.deadline_for_timeout(self.effective_timeout())
    }

    fn deadline_for_timeout(&self, timeout: Option<Duration>) -> Option<tokio::time::Instant> {
        self.call_cancel
            .deadline
            .tighten(timeout.and_then(|d| self.accepted_at.checked_add(d)))
    }

    /// Effective message caps for this RPC.
    ///
    /// Same value as [`ServerConfig::limits`]: the inbound decode cap and the
    /// outbound encode cap the kernel enforces when it reads and writes
    /// frames. Default is 4 MiB inbound ([`crate::DEFAULT_MAX_DECODING_MESSAGE_SIZE`])
    /// and unlimited outbound. An interceptor cannot raise them; it can only
    /// inspect, or reject before the body is read. Generated handlers see the
    /// same caps on [`Request::limits`].
    /// Same overlay as [`crate::Server::limits`].
    /// Response interceptors see the same caps on [`crate::Response::limits`].
    #[must_use]
    pub fn limits(&self) -> MessageLimits {
        self.config.limits()
    }

    /// Whether the peer advertised gzip in `grpc-accept-encoding`.
    ///
    /// Same value as [`Request::accepts_gzip`] after dispatch. A handler that
    /// calls [`crate::Response::set_compress`] still only gzips when this is
    /// true: the kernel will not compress a peer that did not ask.
    /// Response interceptors see the same value on [`crate::Response::accepts_gzip`].
    #[must_use]
    pub fn accepts_gzip(&self) -> bool {
        crate::wire::accepts_gzip(self.metadata.all_headers())
    }

    /// Whether this server gzips responses when the peer advertised gzip.
    ///
    /// Same overlay as [`crate::Server::compresses_outbound`]. A handler
    /// [`crate::Response::set_compress`]`(false)` opts out; unset follows
    /// this default. Generated handlers see the same value on
    /// [`Request::compresses_outbound`].
    /// Response interceptors see the same value on [`crate::Response::compresses_outbound`].
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.config.compresses_outbound()
    }

    /// Configured outbound gzip deflate level.
    ///
    /// Same overlay as [`crate::Server::gzip_level`].
    /// Generated handlers see the same value on [`Request::gzip_level`].
    /// Distinct from [`crate::Outgoing::gzip_level`]: that is a client interceptor overlay.
    /// Response interceptors see the same value on [`crate::Response::gzip_level`].
    /// An interceptor cannot change this; the kernel applies it when encoding.
    /// Applies to every call shape.
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.config.gzip_level()
    }

    /// Whether this server inflates inbound gzip. Default `true`.
    ///
    /// Same overlay as [`crate::Server::accepts_compressed`].
    /// Generated handlers see the same value on [`Request::accepts_compressed`].
    /// Distinct from [`crate::Outgoing::accepts_compressed`]: that is a client interceptor overlay.
    /// Response interceptors see the same value on [`crate::Response::accepts_compressed`].
    /// An interceptor cannot change this; the kernel applies it when decoding.
    /// Applies to every call shape.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.config.accepts_compressed()
    }

    /// Configured process-wide RPC cap, if any.
    ///
    /// Same overlay as [`crate::Server::concurrent_rpc_limit`].
    /// Generated handlers see the same value on [`Request::concurrent_rpc_limit`].
    /// Distinct from [`crate::Outgoing::concurrent_rpc_limit`]: that is a client interceptor overlay.
    /// Distinct from HTTP/2 `SETTINGS_MAX_CONCURRENT_STREAMS`, which waits.
    /// `None` when the server omitted a cap. An interceptor cannot change this; extras are [`Code::ResourceExhausted`] before the handler runs.
    /// Applies to every call shape.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.config.concurrent_rpc_limit()
    }

    /// Configured write-time HTTP/2 send buffer.
    ///
    /// Same overlay as [`crate::Server::send_buffer_size`].
    /// Generated handlers see the same value on [`Request::send_buffer_size`].
    /// Distinct from [`crate::Outgoing::send_buffer_size`]: that is a client interceptor overlay.
    /// Distinct from HTTP/2 `SETTINGS_MAX_FRAME_SIZE` and stream/connection windows: those are handshake SETTINGS, not this write-time threshold.
    /// Response interceptors see the same value on [`crate::Response::send_buffer_size`].
    /// An interceptor cannot change this; the kernel applies it when sending DATA.
    /// Applies to every call shape.
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.config.send_buffer_size()
    }

    /// The byte budget tracker in effect for this RPC.
    #[must_use]
    pub fn byte_budget(&self) -> &ByteBudgetTracker {
        &self.byte_budget
    }

    /// Bytes currently charged to this RPC's shared byte budget tracker.
    #[must_use]
    pub fn byte_budget_allocated(&self) -> usize {
        self.byte_budget.allocated()
    }

    /// The peer's `grpc-encoding` token, if it sent a non-identity coding.
    ///
    /// Missing, empty, or an explicit `identity` token is `None` — the spec
    /// treats those as the same coding. `"GZIP"` stays `"GZIP"`. Generated
    /// handlers see the same value on [`Request::encoding`]. `grpc-*` keys
    /// are not in [`Self::metadata`]. Bind it before [`Self::metadata_mut`]:
    /// `let enc = rpc.encoding();`.
    #[must_use]
    pub fn encoding(&self) -> Option<&str> {
        crate::wire::grpc_encoding(self.metadata.all_headers())
    }

    fn publish_connect_info(&self) {
        let scheme = (self.scheme() == Some("https")).then_some("https");
        let remote_addr = self.remote_addr;
        let local_addr = self.local_addr;
        let peer_identity = self.peer_identity.as_ref();
        self.extensions.publish(|map| {
            crate::request::insert_connect_info(
                map,
                scheme,
                remote_addr,
                local_addr,
                peer_identity,
            );
        });
    }

    /// Typed values an interceptor may attach for the handler.
    ///
    /// Starts with tonic-style transport connect info when the server has it,
    /// then any [`crate::Interceptor`] (or wrapping [`Service`]) may insert
    /// more values through [`Self::extensions_mut`]. Survives onto the
    /// [`Request`] the handler receives.
    #[must_use]
    pub fn extensions(&self) -> &http::Extensions {
        self.publish_connect_info();
        self.extensions.get()
    }

    /// Insert typed values the handler will see on [`Request::extensions`].
    ///
    pub fn extensions_mut(&mut self) -> &mut http::Extensions {
        self.publish_connect_info();
        self.extensions.get_mut()
    }

    /// Stack `hook` after any [`crate::Server::on_response`] already on this RPC.
    pub(crate) fn push_response_hook(&mut self, hook: crate::interceptor::ResponseHook) {
        self.response_interceptor = Some(match self.response_interceptor.take() {
            None => hook,
            Some(prev) => Arc::new(crate::interceptor::ResponseThen::new(prev, hook)),
        });
    }

    /// Answer with `UNIMPLEMENTED`, naming the path.
    ///
    /// This is the correct default arm of a method `match`: a peer asking for
    /// a method you do not have is a peer error, not a server error.
    pub fn unimplemented(self) {
        let status = Status::unimplemented(self.request.uri().path().to_string());
        self.reject_with_reason(status, RejectionReason::Unimplemented);
    }

    /// Answer with `status` without reading the request body.
    ///
    /// This is how an [`crate::Interceptor`] or a wrapping [`Service`] turns
    /// away an RPC it will not delegate, for example on failed authentication.
    /// Trailing metadata on `status` and `grpc-status-details-bin` (see
    /// [`Status::with_error_details`]) both ship.
    ///
    /// ```
    /// use pbrs_grpc::{Rpc, Service, Status};
    /// use std::sync::Arc;
    ///
    /// /// Requires a bearer token before delegating to `inner`.
    /// struct RequireAuth<S> {
    ///     inner: Arc<S>,
    ///     token: String,
    /// }
    ///
    /// impl<S: Service> Service for RequireAuth<S> {
    ///     const NAME: &'static str = S::NAME;
    ///     const ALIASES: &'static [&'static str] = S::ALIASES;
    ///
    ///     async fn call(&self, mut rpc: Rpc) {
    ///         if rpc.metadata().get("authorization") != Some(self.token.as_str()) {
    ///             return rpc.reject(Status::unauthenticated("bad or missing token"));
    ///         }
    ///         rpc.metadata_mut().remove("authorization");
    ///         self.inner.call(rpc).await;
    ///     }
    /// }
    /// ```
    pub fn reject(self, status: Status) {
        self.reject_with_reason(status, RejectionReason::ServerInterceptor);
    }

    fn reject_with_reason(mut self, status: Status, reason: RejectionReason) {
        let _deadline = self.deadline();
        let uri = self.request.uri().clone();
        let labels = CallLabels::new(
            uri.path(),
            uri.authority().map(http::uri::Authority::as_str),
            CallRole::Server,
        );
        start_call(
            &self.call_cancel,
            self.observer.as_deref(),
            Some(&labels),
            self.channelz_server,
            self.channelz_socket,
        );
        let status = if self.call_cancel.deadline.expired() {
            Status::deadline_exceeded()
        } else {
            status
        };
        #[cfg(feature = "grpc-web")]
        if let Some(web) = self.web {
            crate::web::send_trailers_only(
                &mut self.respond,
                web,
                status.clone(),
                &Metadata::new(),
            );
        } else {
            send_trailers_only(&mut self.respond, status.clone(), &Metadata::new());
        }
        #[cfg(not(feature = "grpc-web"))]
        send_trailers_only(&mut self.respond, status.clone(), &Metadata::new());
        if let Some(obs) = &self.observer {
            obs.on_rejection(&RejectionEvent {
                call: labels,
                reason,
                code: status.code(),
            });
        }
        if let Some(tap) = &self.binlog {
            tap.log_trailer(&Metadata::new(), &status);
        }
        end_call(
            &self.call_cancel,
            self.observer.as_deref(),
            Some(&labels),
            self.channelz_server,
            self.channelz_socket,
            &status,
            || self.accepted_at.elapsed(),
        );
    }

    /// Serve a unary method: one request message, one response message.
    ///
    /// Interceptor extensions inserted on this [`Rpc`] are visible on the
    /// handler [`Request`].
    ///
    /// ```
    /// # use pbrs_grpc::{HelloReply, HelloRequest, Request, Response, Rpc, Status};
    /// # async fn dispatch(rpc: Rpc) {
    /// rpc.unary(|req: Request<HelloRequest>| async move {
    ///     let mut reply = HelloReply::new();
    ///     reply.set_message(req.get_ref().name());
    ///     Ok::<_, Status>(Response::new(reply))
    /// })
    /// .await;
    /// # }
    /// ```
    pub async fn unary<Req, Resp, F, Fut>(self, handler: F)
    where
        Req: CodecMessage,
        Resp: CodecMessage,
        F: FnOnce(Request<Req>) -> Fut,
        Fut: Future<Output = Result<Response<Resp>, Status>>,
    {
        let hook = self.response_interceptor.clone();
        let Some(Prepared {
            mut respond,
            wire,
            outcome,
            prefer_gzip,
            peer_accepts_gzip,
            peer_accepts_deflate,
            #[cfg(feature = "zstd")]
            peer_accepts_zstd,
            cancel,
            path,
            gzip_level,
            deadline,
            timeout,
            peer_timeout,
            rpc_timeout,
            budget,
            observer,
            call_start,
            binlog,
            channelz_server,
            channelz_socket,
            #[cfg(feature = "grpc-web")]
            web,
        }) = self.run_unary_request(handler).await
        else {
            return;
        };
        let call_cancel = Arc::clone(cancel.flag());
        hold_cancel(cancel, async move {
            let path_for_labels = observer.as_ref().and_then(|_| path.clone());
            let call_labels = match &path_for_labels {
                Some(path) => CallLabels::new(path.as_str(), None, CallRole::Server),
                None => CallLabels::UNLABELED_SERVER,
            };
            match outcome
                .and_then(|mut response| {
                    let Some(hook) = hook.as_deref() else {
                        return Ok(response);
                    };
                    response.apply_outbound(
                        path,
                        gzip_level,
                        prefer_gzip,
                        peer_accepts_gzip,
                        wire.accept_gzip,
                        deadline,
                        timeout,
                        peer_timeout,
                        rpc_timeout,
                        Some(wire.limits),
                        Some(wire.send_buffer),
                    );
                    crate::interceptor::intercept_response(response, Some(hook))
                })
                .and_then(|response| {
                    if call_cancel.deadline.expired() {
                        Err(Status::deadline_exceeded())
                    } else {
                        Ok(response)
                    }
                }) {
                Err(status) => {
                    super::deadline::before_commit(&call_cancel).await;

                    #[cfg(feature = "grpc-web")]
                    if let Some(web) = web {
                        crate::web::send_trailers_only(
                            &mut respond,
                            web,
                            status.clone(),
                            &Metadata::new(),
                        );
                    } else {
                        send_trailers_only(&mut respond, status.clone(), &Metadata::new());
                    }
                    #[cfg(not(feature = "grpc-web"))]
                    send_trailers_only(&mut respond, status.clone(), &Metadata::new());
                    if let Some(tap) = &binlog {
                        tap.log_trailer(&Metadata::new(), &status);
                    }
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &status,
                        || call_start.elapsed(),
                    );
                }
                Ok(response) => {
                    #[cfg(feature = "grpc-web")]
                    let final_status = if let Some(web) = web {
                        send_web_unary_response(
                            response,
                            respond,
                            web,
                            wire,
                            prefer_gzip,
                            peer_accepts_gzip,
                            peer_accepts_deflate,
                            #[cfg(feature = "zstd")]
                            peer_accepts_zstd,
                            &budget,
                            observer.as_deref(),
                            &call_labels,
                            binlog.as_ref(),
                            channelz_socket,
                            &call_cancel,
                        )
                        .await
                    } else {
                        send_unary_response(
                            response,
                            respond,
                            wire,
                            prefer_gzip,
                            peer_accepts_gzip,
                            peer_accepts_deflate,
                            #[cfg(feature = "zstd")]
                            peer_accepts_zstd,
                            &budget,
                            observer.as_deref(),
                            &call_labels,
                            binlog.as_ref(),
                            channelz_socket,
                            &call_cancel,
                        )
                        .await
                    };
                    #[cfg(not(feature = "grpc-web"))]
                    let final_status = send_unary_response(
                        response,
                        respond,
                        wire,
                        prefer_gzip,
                        peer_accepts_gzip,
                        peer_accepts_deflate,
                        #[cfg(feature = "zstd")]
                        peer_accepts_zstd,
                        &budget,
                        observer.as_deref(),
                        &call_labels,
                        binlog.as_ref(),
                        channelz_socket,
                        &call_cancel,
                    )
                    .await;
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &final_status,
                        || call_start.elapsed(),
                    );
                }
            }
        })
        .await;
    }

    /// Serve a client-streaming method: many request messages, one response.
    ///
    /// Interceptor extensions inserted on this [`Rpc`] are visible on the
    /// handler [`Request`].
    ///
    /// ```
    /// # use pbrs_grpc::{HelloReply, HelloRequest, Request, Response, Rpc, Status, Streaming};
    /// # async fn dispatch(rpc: Rpc) {
    /// rpc.client_streaming(|req: Request<Streaming<HelloRequest>>| async move {
    ///     let mut inbound = req.into_inner();
    ///     while inbound.message().await?.is_some() {}
    ///     Ok::<_, Status>(Response::new(HelloReply::new()))
    /// })
    /// .await;
    /// # }
    /// ```
    pub async fn client_streaming<Req, Resp, F, Fut>(self, handler: F)
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage,
        F: FnOnce(Request<Streaming<Req>>) -> Fut,
        Fut: Future<Output = Result<Response<Resp>, Status>>,
    {
        #[cfg(feature = "grpc-web")]
        if self.web.is_some() {
            self.reject(Status::unimplemented(
                "gRPC-Web supports unary and server-streaming methods",
            ));
            return;
        }
        let hook = self.response_interceptor.clone();
        let prepared = self.run_streaming_request(handler).await;
        let Prepared {
            mut respond,
            wire,
            outcome,
            prefer_gzip,
            peer_accepts_gzip,
            peer_accepts_deflate,
            #[cfg(feature = "zstd")]
            peer_accepts_zstd,
            cancel,
            path,
            gzip_level,
            deadline,
            timeout,
            peer_timeout,
            rpc_timeout,
            budget,
            observer,
            call_start,
            binlog,
            channelz_server,
            channelz_socket,
            #[cfg(feature = "grpc-web")]
                web: _,
        } = prepared;
        let call_cancel = Arc::clone(cancel.flag());
        hold_cancel(cancel, async move {
            let path_for_labels = observer.as_ref().and_then(|_| path.clone());
            let call_labels = match &path_for_labels {
                Some(path) => CallLabels::new(path.as_str(), None, CallRole::Server),
                None => CallLabels::UNLABELED_SERVER,
            };
            match outcome
                .and_then(|mut response| {
                    let Some(hook) = hook.as_deref() else {
                        return Ok(response);
                    };
                    response.apply_outbound(
                        path,
                        gzip_level,
                        prefer_gzip,
                        peer_accepts_gzip,
                        wire.accept_gzip,
                        deadline,
                        timeout,
                        peer_timeout,
                        rpc_timeout,
                        Some(wire.limits),
                        Some(wire.send_buffer),
                    );
                    crate::interceptor::intercept_response(response, Some(hook))
                })
                .and_then(|response| {
                    if call_cancel.deadline.expired() {
                        Err(Status::deadline_exceeded())
                    } else {
                        Ok(response)
                    }
                }) {
                Err(status) => {
                    super::deadline::before_commit(&call_cancel).await;

                    send_trailers_only(&mut respond, status.clone(), &Metadata::new());
                    if let Some(tap) = &binlog {
                        tap.log_trailer(&Metadata::new(), &status);
                    }
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &status,
                        || call_start.elapsed(),
                    );
                }
                Ok(response) => {
                    let final_status = send_unary_response(
                        response,
                        respond,
                        wire,
                        prefer_gzip,
                        peer_accepts_gzip,
                        peer_accepts_deflate,
                        #[cfg(feature = "zstd")]
                        peer_accepts_zstd,
                        &budget,
                        observer.as_deref(),
                        &call_labels,
                        binlog.as_ref(),
                        channelz_socket,
                        &call_cancel,
                    )
                    .await;
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &final_status,
                        || call_start.elapsed(),
                    );
                }
            }
        })
        .await;
    }

    /// Serve a server-streaming method: one request message, many responses.
    ///
    /// Interceptor extensions inserted on this [`Rpc`] are visible on the
    /// handler [`Request`].
    ///
    /// Spawn the producer before returning the stream. A client RST while
    /// drain waits for the next message aborts the drain so
    /// [`Request::cancelled`] and [`crate::StreamSender::closed`] resolve
    /// without another send.
    ///
    /// ```
    /// # use pbrs_grpc::{HelloReply, HelloRequest, Request, Response, Rpc, Status, Streaming};
    /// # async fn dispatch(rpc: Rpc) {
    /// rpc.server_streaming(|req: Request<HelloRequest>| async move {
    ///     let (tx, stream) = Streaming::channel(8);
    ///     let mut reply = HelloReply::new();
    ///     reply.set_message(req.get_ref().name());
    ///     tx.send(reply).await.ok();
    ///     Ok::<_, Status>(Response::new(stream))
    /// })
    /// .await;
    /// # }
    /// ```
    pub async fn server_streaming<Req, Resp, F, Fut>(self, handler: F)
    where
        Req: CodecMessage,
        Resp: CodecMessage + Send,
        F: FnOnce(Request<Req>) -> Fut,
        Fut: Future<Output = Result<Response<Streaming<Resp>>, Status>>,
    {
        let hook = self.response_interceptor.clone();
        let Some(Prepared {
            mut respond,
            wire,
            deadline,
            outcome,
            prefer_gzip,
            peer_accepts_gzip,
            peer_accepts_deflate,
            #[cfg(feature = "zstd")]
            peer_accepts_zstd,
            cancel,
            path,
            gzip_level,
            timeout,
            peer_timeout,
            rpc_timeout,
            budget,
            observer,
            call_start,
            binlog,
            channelz_server,
            channelz_socket,
            #[cfg(feature = "grpc-web")]
            web,
        }) = self.run_unary_request(handler).await
        else {
            return;
        };
        let call_cancel = Arc::clone(cancel.flag());
        hold_cancel(cancel, async move {
            let path_for_labels = observer.as_ref().and_then(|_| path.clone());
            let call_labels = match &path_for_labels {
                Some(path) => CallLabels::new(path.as_str(), None, CallRole::Server),
                None => CallLabels::UNLABELED_SERVER,
            };
            match outcome
                .and_then(|mut response| {
                    let Some(hook) = hook.as_deref() else {
                        return Ok(response);
                    };
                    response.apply_outbound(
                        path,
                        gzip_level,
                        prefer_gzip,
                        peer_accepts_gzip,
                        wire.accept_gzip,
                        deadline,
                        timeout,
                        peer_timeout,
                        rpc_timeout,
                        Some(wire.limits),
                        Some(wire.send_buffer),
                    );
                    crate::interceptor::intercept_response(response, Some(hook))
                })
                .and_then(|response| {
                    if call_cancel.deadline.expired() {
                        Err(Status::deadline_exceeded())
                    } else {
                        Ok(response)
                    }
                }) {
                Err(status) => {
                    super::deadline::before_commit(&call_cancel).await;

                    #[cfg(feature = "grpc-web")]
                    if let Some(web) = web {
                        crate::web::send_trailers_only(
                            &mut respond,
                            web,
                            status.clone(),
                            &Metadata::new(),
                        );
                    } else {
                        send_trailers_only(&mut respond, status.clone(), &Metadata::new());
                    }
                    #[cfg(not(feature = "grpc-web"))]
                    send_trailers_only(&mut respond, status.clone(), &Metadata::new());
                    if let Some(tap) = &binlog {
                        tap.log_trailer(&Metadata::new(), &status);
                    }
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &status,
                        || call_start.elapsed(),
                    );
                }
                Ok(response) => {
                    #[cfg(feature = "grpc-web")]
                    let final_status = if let Some(web) = web {
                        send_web_stream_response(
                            response,
                            respond,
                            web,
                            wire,
                            deadline,
                            prefer_gzip,
                            peer_accepts_gzip,
                            peer_accepts_deflate,
                            #[cfg(feature = "zstd")]
                            peer_accepts_zstd,
                            &budget,
                            observer.as_deref(),
                            &call_labels,
                            binlog.as_ref(),
                            channelz_socket,
                            &call_cancel,
                        )
                        .await
                    } else {
                        send_stream_response(
                            response,
                            respond,
                            wire,
                            deadline,
                            prefer_gzip,
                            peer_accepts_gzip,
                            peer_accepts_deflate,
                            #[cfg(feature = "zstd")]
                            peer_accepts_zstd,
                            &budget,
                            observer.as_deref(),
                            &call_labels,
                            binlog.as_ref(),
                            channelz_socket,
                            &call_cancel,
                        )
                        .await
                    };
                    #[cfg(not(feature = "grpc-web"))]
                    let final_status = send_stream_response(
                        response,
                        respond,
                        wire,
                        deadline,
                        prefer_gzip,
                        peer_accepts_gzip,
                        peer_accepts_deflate,
                        #[cfg(feature = "zstd")]
                        peer_accepts_zstd,
                        &budget,
                        observer.as_deref(),
                        &call_labels,
                        binlog.as_ref(),
                        channelz_socket,
                        &call_cancel,
                    )
                    .await;
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &final_status,
                        || call_start.elapsed(),
                    );
                }
            }
        })
        .await;
    }

    /// Serve a bidirectional-streaming method.
    ///
    /// Interceptor extensions inserted on this [`Rpc`] are visible on the
    /// handler [`Request`].
    ///
    /// ```
    /// # use pbrs_grpc::{HelloReply, HelloRequest, Request, Response, Rpc, Status, Streaming};
    /// # async fn dispatch(rpc: Rpc) {
    /// rpc.bidi_streaming(|req: Request<Streaming<HelloRequest>>| async move {
    ///     let (tx, outbound) = Streaming::channel(8);
    ///     let mut inbound = req.into_inner();
    ///     while let Some(msg) = inbound.message().await? {
    ///         let mut reply = HelloReply::new();
    ///         reply.set_message(msg.name());
    ///         if tx.send(reply).await.is_err() {
    ///             break;
    ///         }
    ///     }
    ///     Ok::<_, Status>(Response::new(outbound))
    /// })
    /// .await;
    /// # }
    /// ```
    pub fn bidi_streaming<Req, Resp, F, Fut>(self, handler: F) -> impl Future<Output = ()>
    where
        Req: CodecMessage + Send + 'static,
        Resp: CodecMessage + Send,
        F: FnOnce(Request<Streaming<Req>>) -> Fut,
        Fut: Future<Output = Result<Response<Streaming<Resp>>, Status>>,
    {
        // `Rpc` is 960 bytes. Keeping it in this generator made every resume
        // copy it. The read future is built only after `self` has moved.
        #[cfg(feature = "grpc-web")]
        {
            if self.web.is_some() {
                self.reject(Status::unimplemented(
                    "gRPC-Web supports unary and server-streaming methods",
                ));
                return BidiDrive::Done;
            }
            let hook = self.response_interceptor.clone();
            let read = self.run_streaming_request(handler);
            BidiDrive::Run {
                fut: async move {
                    Self::write_bidi_response(read.await, hook).await;
                },
            }
        }
        #[cfg(not(feature = "grpc-web"))]
        {
            let hook = self.response_interceptor.clone();
            let read = self.run_streaming_request(handler);
            async move {
                Self::write_bidi_response(read.await, hook).await;
            }
        }
    }

    // Construct the response future at the await site. Returning it across
    // a call boundary copies the entire writer into the polling frame.
    #[inline(always)]
    fn write_bidi_response<Resp>(
        prepared: Prepared<Response<Streaming<Resp>>>,
        hook: Option<crate::interceptor::ResponseHook>,
    ) -> impl Future<Output = ()>
    where
        Resp: CodecMessage + Send,
    {
        let Prepared {
            mut respond,
            wire,
            deadline,
            outcome,
            prefer_gzip,
            peer_accepts_gzip,
            peer_accepts_deflate,
            #[cfg(feature = "zstd")]
            peer_accepts_zstd,
            cancel,
            path,
            gzip_level,
            timeout,
            peer_timeout,
            rpc_timeout,
            budget,
            observer,
            call_start,
            binlog,
            channelz_server,
            channelz_socket,
            #[cfg(feature = "grpc-web")]
                web: _,
        } = prepared;
        let call_cancel = Arc::clone(cancel.flag());
        hold_cancel(cancel, async move {
            let path_for_labels = observer.as_ref().and_then(|_| path.clone());
            let call_labels = match &path_for_labels {
                Some(path) => CallLabels::new(path.as_str(), None, CallRole::Server),
                None => CallLabels::UNLABELED_SERVER,
            };
            match outcome
                .and_then(|mut response| {
                    let Some(hook) = hook.as_deref() else {
                        return Ok(response);
                    };
                    response.apply_outbound(
                        path,
                        gzip_level,
                        prefer_gzip,
                        peer_accepts_gzip,
                        wire.accept_gzip,
                        deadline,
                        timeout,
                        peer_timeout,
                        rpc_timeout,
                        Some(wire.limits),
                        Some(wire.send_buffer),
                    );
                    crate::interceptor::intercept_response(response, Some(hook))
                })
                .and_then(|response| {
                    if call_cancel.deadline.expired() {
                        Err(Status::deadline_exceeded())
                    } else {
                        Ok(response)
                    }
                }) {
                Err(status) => {
                    super::deadline::before_commit(&call_cancel).await;

                    send_trailers_only(&mut respond, status.clone(), &Metadata::new());
                    if let Some(tap) = &binlog {
                        tap.log_trailer(&Metadata::new(), &status);
                    }
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &status,
                        || call_start.elapsed(),
                    );
                }
                Ok(response) => {
                    let final_status = send_stream_response(
                        response,
                        respond,
                        wire,
                        deadline,
                        prefer_gzip,
                        peer_accepts_gzip,
                        peer_accepts_deflate,
                        #[cfg(feature = "zstd")]
                        peer_accepts_zstd,
                        &budget,
                        observer.as_deref(),
                        &call_labels,
                        binlog.as_ref(),
                        channelz_socket,
                        &call_cancel,
                    )
                    .await;
                    end_call(
                        &call_cancel,
                        observer.as_deref(),
                        Some(&call_labels),
                        channelz_server,
                        channelz_socket,
                        &final_status,
                        || call_start.elapsed(),
                    );
                }
            }
        })
    }

    /// Read the single request message, then run `handler` under the deadline.
    ///
    /// `None` means the request was rejected and already answered.
    fn run_unary_request<Req, T, F, Fut>(
        self,
        handler: F,
    ) -> impl Future<Output = Option<Prepared<T>>>
    where
        Req: CodecMessage,
        F: FnOnce(Request<Req>) -> Fut,
        Fut: Future<Output = Result<T, Status>>,
    {
        // Move the request record before constructing the read future. An
        // async fn would retain another Rpc-sized argument slot until its
        // first poll even though the live state already belongs on the heap.
        let retain_path = self.observer.is_some() || self.response_interceptor.is_some();
        let mut inbound = InboundRpc::from_rpc(self);
        async move {
            // Box the read here, in a synchronous helper, so this future stores
            // a pointer instead of the read state machine.
            let outcome = read_unary_fut(&mut inbound, handler, retain_path).await;
            Some(inbound.into_prepared(outcome))
        }
    }

    /// Hand the request stream to `handler`, under the deadline.
    fn run_streaming_request<Req, T, F, Fut>(self, handler: F) -> impl Future<Output = Prepared<T>>
    where
        Req: CodecMessage + Send + 'static,
        F: FnOnce(Request<Streaming<Req>>) -> Fut,
        Fut: Future<Output = Result<T, Status>>,
    {
        // `Rpc` is 960 bytes. An `async fn` keeps that argument in the
        // generator and the connection task copies it on every resume.
        // Move it into the heap before the future is built.
        let retain_path = self.observer.is_some() || self.response_interceptor.is_some();
        let mut inbound = InboundRpc::from_rpc(self);
        async move {
            let outcome = read_streaming_fut(&mut inbound, handler, retain_path).await;
            // The writer consumes the result immediately. Keep the read future
            // boxed but avoid allocating another box for the handoff.
            inbound.into_prepared(outcome)
        }
    }
}

/// Request fields that used to live in the RPC future across every await.
///
/// Keeping them behind a pointer is what makes dispatch futures small enough
/// to poll on the connection task without copying a multi-kilobyte state
/// machine onto the heap for each call.
struct InboundRpc {
    respond: SendResponse,
    config: Arc<ServerConfig>,
    recv: Option<RecvStream>,
    remote_addr: Option<SocketAddr>,
    local_addr: Option<SocketAddr>,
    peer_identity: Option<PeerIdentity>,
    peer_cred: Option<super::accept::PeerCred>,
    extensions: crate::lazy_ext::LazyExt,
    metadata: Metadata,
    diagnostic_config: Option<DiagnosticConfig>,
    byte_budget: ByteBudgetTracker,
    binlog: Option<crate::binlog::CallLogger>,
    authority: Option<HttpStr>,
    scheme: Option<HttpStr>,
    path: Option<HttpStr>,
    timeout: Option<Duration>,
    peer_timeout: Option<Duration>,
    rpc_timeout: Option<Duration>,
    peer_accepts_gzip: bool,
    peer_accepts_deflate: bool,
    #[cfg(feature = "zstd")]
    peer_accepts_zstd: bool,
    request_codec: Option<CompressionAlgorithm>,
    encoding: Option<String>,
    observer: Option<Arc<dyn LifecycleObserver>>,
    channelz_server: Option<crate::channelz::ServerId>,
    channelz_socket: Option<crate::channelz::SocketId>,
    #[cfg(feature = "grpc-web")]
    web: Option<crate::web::WebContext>,
    call_start: tokio::time::Instant,
    owned_labels: Option<OwnedCallLabels>,
    deadline: Option<tokio::time::Instant>,
    prefer_gzip: bool,
    limits: MessageLimits,
    // Own cancellation before the first handler poll, including when the
    // connection abandons this record before a Prepared response exists.
    cancel_tx: CancelOnDrop,
}

impl InboundRpc {
    fn from_rpc(rpc: Rpc) -> Box<Self> {
        // Each request header is read once. Timeout, accept-encoding, and
        // grpc-encoding feed the deadline and the compression decision.
        let (peer_accepts_gzip, peer_accepts_deflate, enc_token, _) = if rpc.stock_facts.classified
        {
            (rpc.stock_facts.gzip, rpc.stock_facts.deflate, None, None)
        } else {
            crate::wire::headers::request_facts(rpc.metadata.all_headers())
        };
        let peer_timeout = rpc.peer_timeout();
        let rpc_timeout = rpc.rpc_timeout();
        let timeout = rpc.effective_timeout();
        let deadline = rpc.deadline_for_timeout(timeout);
        let authority = rpc
            .authority()
            .map(|value| HttpStr::adopt(value, crate::h2_backend::server::leaked_authority(value)));
        let scheme = rpc.scheme().map(HttpStr::from_scheme);
        let path_text = rpc.path();
        let path = Some(HttpStr::adopt(
            path_text,
            crate::h2_backend::server::leaked_path(path_text),
        ));
        #[cfg(feature = "zstd")]
        let peer_accepts_zstd = if rpc.stock_facts.classified {
            rpc.stock_facts.zstd
        } else {
            crate::wire::headers::accepts_codec(
                rpc.metadata.all_headers(),
                CompressionAlgorithm::Zstd,
            )
        };
        let request_codec = crate::wire::inbound_codec_from_token(enc_token);
        let encoding = enc_token.map(str::to_owned);
        let observer = rpc.observer.clone();
        let channelz_server = rpc.channelz_server;
        let channelz_socket = rpc.channelz_socket;
        #[cfg(feature = "grpc-web")]
        let web = rpc.web;
        let call_start = if observer.is_some() {
            rpc.accepted_at
        } else {
            call_start_instant(false)
        };
        let owned_labels = observer.as_ref().map(|_| {
            CallLabels::new(
                path.as_deref().unwrap_or(""),
                authority.as_deref(),
                CallRole::Server,
            )
            .to_owned()
        });
        start_call(
            &rpc.call_cancel,
            observer.as_deref(),
            owned_labels
                .as_ref()
                .map(|labels| labels.as_borrowed())
                .as_ref(),
            channelz_server,
            channelz_socket,
        );
        let Rpc {
            accepted_at: _,
            accepted_peer_timeout: _,
            call_cancel,
            request,
            respond,
            config,
            remote_addr,
            local_addr,
            peer_identity,
            peer_cred,
            transport_scheme: _,
            #[cfg(feature = "grpc-web")]
                web: _,
            extensions,
            metadata,
            metadata_borrowed_mut: _,
            diagnostic_config,
            timeout: _,
            response_interceptor: _,
            byte_budget,
            observer: _,
            binlog,
            channelz_server: _,
            channelz_socket: _,
            stock_facts: _,
        } = rpc;
        // Take the body before the inbound struct is built. Leaving the
        // request inside that literal copied all 248 bytes into the
        // aggregate and then again into the box.
        let recv = Some(request.into_body());
        let limits = config.limits();
        let prefer_gzip = config.compresses_outbound();
        let cancel_tx = CancelOnDrop::new(call_cancel);
        // The record is 624 bytes. `Box::new` built it on the stack and
        // copied it. Each field is written into the allocation instead.
        #[allow(unsafe_code, reason = "initialize the call record in its allocation")]
        let boxed = {
            let mut boxed = Box::<Self>::new_uninit();
            let ptr = std::mem::MaybeUninit::as_mut_ptr(&mut *boxed);
            // SAFETY: every field is written before `assume_init`. The
            // writes move initialized values; none of them panics.
            unsafe {
                std::ptr::addr_of_mut!((*ptr).respond).write(respond);
                std::ptr::addr_of_mut!((*ptr).config).write(config);
                std::ptr::addr_of_mut!((*ptr).recv).write(recv);
                std::ptr::addr_of_mut!((*ptr).remote_addr).write(remote_addr);
                std::ptr::addr_of_mut!((*ptr).local_addr).write(local_addr);
                std::ptr::addr_of_mut!((*ptr).peer_identity).write(peer_identity);
                std::ptr::addr_of_mut!((*ptr).peer_cred).write(peer_cred);
                std::ptr::addr_of_mut!((*ptr).extensions).write(extensions);
                std::ptr::addr_of_mut!((*ptr).metadata).write(metadata);
                std::ptr::addr_of_mut!((*ptr).diagnostic_config).write(diagnostic_config);
                std::ptr::addr_of_mut!((*ptr).byte_budget).write(byte_budget);
                std::ptr::addr_of_mut!((*ptr).binlog).write(binlog);
                std::ptr::addr_of_mut!((*ptr).authority).write(authority);
                std::ptr::addr_of_mut!((*ptr).scheme).write(scheme);
                std::ptr::addr_of_mut!((*ptr).path).write(path);
                std::ptr::addr_of_mut!((*ptr).timeout).write(timeout);
                std::ptr::addr_of_mut!((*ptr).peer_timeout).write(peer_timeout);
                std::ptr::addr_of_mut!((*ptr).rpc_timeout).write(rpc_timeout);
                std::ptr::addr_of_mut!((*ptr).peer_accepts_gzip).write(peer_accepts_gzip);
                std::ptr::addr_of_mut!((*ptr).peer_accepts_deflate).write(peer_accepts_deflate);
                #[cfg(feature = "zstd")]
                std::ptr::addr_of_mut!((*ptr).peer_accepts_zstd).write(peer_accepts_zstd);
                std::ptr::addr_of_mut!((*ptr).request_codec).write(request_codec);
                std::ptr::addr_of_mut!((*ptr).encoding).write(encoding);
                std::ptr::addr_of_mut!((*ptr).observer).write(observer);
                std::ptr::addr_of_mut!((*ptr).channelz_server).write(channelz_server);
                std::ptr::addr_of_mut!((*ptr).channelz_socket).write(channelz_socket);
                #[cfg(feature = "grpc-web")]
                std::ptr::addr_of_mut!((*ptr).web).write(web);
                std::ptr::addr_of_mut!((*ptr).call_start).write(call_start);
                std::ptr::addr_of_mut!((*ptr).owned_labels).write(owned_labels);
                std::ptr::addr_of_mut!((*ptr).deadline).write(deadline);
                std::ptr::addr_of_mut!((*ptr).prefer_gzip).write(prefer_gzip);
                std::ptr::addr_of_mut!((*ptr).limits).write(limits);
                std::ptr::addr_of_mut!((*ptr).cancel_tx).write(cancel_tx);
                boxed.assume_init()
            }
        };
        boxed
    }

    // Take the existing box so the writer can move out the response fields
    // without first copying the entire inbound record onto the poll stack.
    #[inline(always)]
    fn into_prepared<T>(self: Box<Self>, outcome: Result<T, Status>) -> Prepared<T> {
        notify_deadline(&outcome, self.cancel_tx.flag());
        if matches!(&outcome, Err(status) if status.code() == Code::DeadlineExceeded)
            && self.cancel_tx.flag().deadline.record_cancellation()
        {
            if let (Some(obs), Some(labels)) = (&self.observer, &self.owned_labels) {
                obs.on_cancellation(&CancellationEvent {
                    call: labels.as_borrowed(),
                    reason: CancellationReason::DeadlineExceeded,
                });
            }
        } else if matches!(&outcome, Err(status) if status.code() == Code::Cancelled)
            && self.cancel_tx.flag().deadline.record_cancellation()
        {
            if let (Some(obs), Some(labels)) = (&self.observer, &self.owned_labels) {
                obs.on_cancellation(&CancellationEvent {
                    call: labels.as_borrowed(),
                    reason: CancellationReason::PeerReset,
                });
            }
        }
        Prepared {
            respond: self.respond,
            wire: self.config.wire(),
            deadline: self.deadline,
            outcome,
            prefer_gzip: self.prefer_gzip,
            peer_accepts_gzip: self.peer_accepts_gzip,
            peer_accepts_deflate: self.peer_accepts_deflate,
            #[cfg(feature = "zstd")]
            peer_accepts_zstd: self.peer_accepts_zstd,
            cancel: self.cancel_tx,
            path: self.path,
            gzip_level: self.config.gzip_level(),
            timeout: self.timeout,
            peer_timeout: self.peer_timeout,
            rpc_timeout: self.rpc_timeout,
            budget: self.byte_budget,
            observer: self.observer,
            call_start: self.call_start,
            binlog: self.binlog,
            channelz_server: self.channelz_server,
            channelz_socket: self.channelz_socket,
            #[cfg(feature = "grpc-web")]
            web: self.web,
        }
    }

    fn base_request<T>(&mut self, message: T, retain_path: bool) -> Request<T> {
        // The outbound writer needs the path only for observer labels or a
        // response interceptor. Otherwise the handler takes the sole copy.
        let path = if retain_path {
            self.path.clone()
        } else {
            self.path.take()
        };
        let mut req = Request::from_metadata(
            message,
            std::mem::take(&mut self.metadata),
            self.remote_addr,
            self.local_addr,
            self.peer_identity.take(),
        );
        // Filling the target in place avoids moving the request twice.
        req.set_lazy_extensions(std::mem::take(&mut self.extensions));
        req.set_http(self.authority.take(), self.scheme.take(), path);
        if let Some(config) = self.diagnostic_config.take() {
            req.set_diagnostic_config(config);
        }
        req.set_peer_cred(self.peer_cred.take());
        req.set_limits(self.limits);
        req.set_peer_timeout(self.peer_timeout);
        req.set_rpc_timeout(self.rpc_timeout);
        req.set_accepts_gzip(self.peer_accepts_gzip);
        req.set_compresses_outbound(self.prefer_gzip);
        req.set_gzip_level(self.config.gzip_level());
        req.set_accepts_compressed(self.config.accepts_compressed());
        req.set_concurrent_rpc_limit(self.config.concurrent_rpc_limit());
        req.set_send_buffer_size(self.config.send_buffer_size());
        req.set_encoding(self.encoding.take());
        if let Some(timeout) = self.timeout {
            req.set_timeout(timeout);
        }
        if let Some(deadline) = self.deadline {
            req.set_deadline(deadline);
        }
        req
    }

    async fn read_unary<Req, T, F, Fut>(
        &mut self,
        handler: F,
        retain_path: bool,
    ) -> Result<T, Status>
    where
        Req: CodecMessage,
        F: FnOnce(Request<Req>) -> Fut,
        Fut: Future<Output = Result<T, Status>>,
    {
        let framed = self.read_unary_frame::<Req>().await?;
        if let Some(socket) = self.channelz_socket {
            crate::channelz::Registry::global().note_messages(socket, false, 1);
        }
        if let (Some(obs), Some(labels)) = (&self.observer, &self.owned_labels) {
            obs.on_bytes_received(&labels.as_borrowed(), 0);
        }
        let mut req = self.base_request(framed.message, retain_path);
        req.set_compressed(framed.compressed);
        req.set_cancel(Arc::clone(self.cancel_tx.flag()));
        let on_reset = Arc::clone(self.cancel_tx.flag());
        if self.cancel_tx.flag().deadline.expired() {
            return Err(Status::deadline_exceeded());
        }
        let handler = handler(req);
        if self.cancel_tx.flag().deadline.expired() {
            return Err(Status::deadline_exceeded());
        }
        let tap = self.binlog.as_ref();
        let result = run_handler(&mut self.respond, on_reset, handler, tap).await;
        if self.cancel_tx.flag().deadline.expired() {
            Err(Status::deadline_exceeded())
        } else {
            result
        }
    }

    async fn read_unary_frame<Req: CodecMessage>(
        &mut self,
    ) -> Result<crate::stream::Framed<Req>, Status> {
        let limits = self.limits;
        let accept = self.config.accepts_compressed();
        let codec = self.request_codec;
        #[cfg(feature = "grpc-web")]
        let text = self.web.is_some_and(|web| web.mode.is_text());
        let recv = self
            .recv
            .as_mut()
            .ok_or_else(|| Status::internal("request body already consumed"))?;
        #[cfg(feature = "grpc-web")]
        if text {
            return Box::pin(crate::web::read_one_text_message::<Req>(
                recv,
                limits,
                accept,
                codec,
                self.binlog.as_ref(),
            ))
            .await;
        }
        read_one_message::<Req>(recv, limits, accept, codec, self.binlog.as_ref(), None)
            .await?
            .ok_or_else(|| Status::internal("Missing request message."))
    }

    async fn read_streaming<Req, T, F, Fut>(
        &mut self,
        handler: F,
        retain_path: bool,
    ) -> Result<T, Status>
    where
        Req: CodecMessage + Send + 'static,
        F: FnOnce(Request<Streaming<Req>>) -> Fut,
        Fut: Future<Output = Result<T, Status>>,
    {
        let recv = self
            .recv
            .take()
            .ok_or_else(|| Status::internal("request body already consumed"))?;
        let stream = Streaming::from_wire(WireStream::<Req>::new(
            recv,
            self.limits,
            self.deadline,
            self.config.accepts_compressed(),
            self.request_codec,
            self.binlog.clone(),
        ))
        .bind_channelz_socket_count_only(self.channelz_socket);
        let mut req = self.base_request(stream, retain_path);
        req.set_cancel(Arc::clone(self.cancel_tx.flag()));
        let on_reset = Arc::clone(self.cancel_tx.flag());
        if self.cancel_tx.flag().deadline.expired() {
            return Err(Status::deadline_exceeded());
        }
        let handler = handler(req);
        if self.cancel_tx.flag().deadline.expired() {
            return Err(Status::deadline_exceeded());
        }
        let tap = self.binlog.as_ref();
        let result = run_handler(&mut self.respond, on_reset, handler, tap).await;
        if self.cancel_tx.flag().deadline.expired() {
            Err(Status::deadline_exceeded())
        } else {
            result
        }
    }
}

fn read_unary_fut<'a, Req, T: 'a, F, Fut>(
    inbound: &'a mut InboundRpc,
    handler: F,
    retain_path: bool,
) -> std::pin::Pin<Box<impl Future<Output = Result<T, Status>> + 'a>>
where
    Req: CodecMessage + 'a,
    F: FnOnce(Request<Req>) -> Fut + 'a,
    Fut: Future<Output = Result<T, Status>> + 'a,
{
    Box::pin(inbound.read_unary(handler, retain_path))
}

#[cfg(feature = "grpc-web")]
pin_project_lite::pin_project! {
    /// Lets a gRPC-Web rejection and a real bidi call share one future type.
    #[project = BidiDriveProj]
    enum BidiDrive<F> {
        Done,
        Run {
            #[pin]
            fut: F,
        },
    }
}

#[cfg(feature = "grpc-web")]
impl<F: Future<Output = ()>> Future for BidiDrive<F> {
    type Output = ();

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        match self.project() {
            BidiDriveProj::Done => std::task::Poll::Ready(()),
            BidiDriveProj::Run { fut } => fut.poll(cx),
        }
    }
}

fn read_streaming_fut<'a, Req, T: 'a, F, Fut>(
    inbound: &'a mut InboundRpc,
    handler: F,
    retain_path: bool,
) -> std::pin::Pin<Box<impl Future<Output = Result<T, Status>> + 'a>>
where
    Req: CodecMessage + Send + 'static,
    F: FnOnce(Request<Streaming<Req>>) -> Fut + 'a,
    Fut: Future<Output = Result<T, Status>> + 'a,
{
    Box::pin(inbound.read_streaming(handler, retain_path))
}

/// `call_start` is only read when an observer records elapsed time.
/// Without one, reuse a single instant instead of reading the clock.
fn call_start_instant(observed: bool) -> tokio::time::Instant {
    if observed {
        return tokio::time::Instant::now();
    }
    static CACHED: std::sync::OnceLock<tokio::time::Instant> = std::sync::OnceLock::new();
    if let Some(cached) = CACHED.get() {
        return *cached;
    }
    *CACHED.get_or_init(tokio::time::Instant::now)
}

/// Channelz: a dispatched RPC started. The socket stream is
/// remote-initiated (`local: false`).
#[inline]
pub(crate) fn channelz_start(
    server: Option<crate::channelz::ServerId>,
    socket: Option<crate::channelz::SocketId>,
) {
    // The steady server has no channelz ids. The registry lookup stays off
    // that path.
    if server.is_none() && socket.is_none() {
        return;
    }
    let global = crate::channelz::Registry::global();
    // An accepted socket carries its server entry, so the stream note updates
    // the server counters without a second map lock.
    if let Some(socket) = socket {
        global.note_stream_started(socket, false);
    } else if let Some(server) = server {
        global.note_server_call_started(server);
    }
}

/// Channelz: a dispatched RPC ended with `ok`.
#[inline]
pub(crate) fn channelz_end(
    server: Option<crate::channelz::ServerId>,
    socket: Option<crate::channelz::SocketId>,
    ok: bool,
) {
    if server.is_none() && socket.is_none() {
        return;
    }
    let global = crate::channelz::Registry::global();
    if let Some(socket) = socket {
        global.note_stream_end(socket, ok);
    } else if let Some(server) = server {
        global.note_server_call_end(server, ok);
    }
}

pub(crate) fn start_call(
    flag: &super::drain::CancelFlag,
    observer: Option<&dyn LifecycleObserver>,
    labels: Option<&CallLabels<'_>>,
    server: Option<crate::channelz::ServerId>,
    socket: Option<crate::channelz::SocketId>,
) {
    if flag.deadline.start() {
        channelz_start(server, socket);
        if let Some(observer) = observer {
            observer.on_server_call_start(labels.unwrap_or(&CallLabels::UNLABELED_SERVER));
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "one shared terminal accounting transition"
)]
pub(crate) fn end_call(
    flag: &super::drain::CancelFlag,
    observer: Option<&dyn LifecycleObserver>,
    labels: Option<&CallLabels<'_>>,
    server: Option<crate::channelz::ServerId>,
    socket: Option<crate::channelz::SocketId>,
    status: &Status,
    elapsed: impl FnOnce() -> Duration,
) {
    if flag.deadline.end() {
        // Reading the clock is useful only for the first observed end. Sample
        // before accounting and observer callbacks add their own work.
        let elapsed = observer.map(|_| elapsed());
        channelz_end(server, socket, status.is_ok());
        if let Some(observer) = observer {
            if status.code() == Code::DeadlineExceeded && flag.deadline.record_cancellation() {
                observer.on_cancellation(&CancellationEvent {
                    call: *labels.unwrap_or(&CallLabels::UNLABELED_SERVER),
                    reason: CancellationReason::DeadlineExceeded,
                });
            }
            observer.on_server_call_end(
                labels.unwrap_or(&CallLabels::UNLABELED_SERVER),
                status,
                elapsed.unwrap_or_default(),
            );
        }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn future_size<A, F>(_: impl FnOnce(A) -> F) -> usize {
        std::mem::size_of::<F>()
    }

    #[test]
    fn unary_read_future_does_not_embed_the_rpc_record() {
        let bytes = future_size(|rpc: Rpc| {
            rpc.run_unary_request(|_: Request<crate::HelloRequest>| async { Ok::<(), Status>(()) })
        });
        let rpc = std::mem::size_of::<Rpc>();
        println!("unary read layout: future={bytes}, Rpc={rpc}");
        assert!(
            bytes < rpc / 2,
            "the already heap-owned request record must not be copied into the read future"
        );
    }

    #[test]
    fn terminal_elapsed_is_sampled_once_only_for_an_observed_end() {
        use std::cell::Cell;
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

        #[derive(Default)]
        struct Observer {
            ends: AtomicUsize,
            elapsed_nanos: AtomicU64,
        }

        impl LifecycleObserver for Observer {
            fn on_server_call_end(&self, _: &CallLabels<'_>, status: &Status, elapsed: Duration) {
                assert!(status.is_ok());
                self.ends.fetch_add(1, Ordering::Relaxed);
                self.elapsed_nanos.store(
                    elapsed.as_nanos().try_into().unwrap_or(0),
                    Ordering::Relaxed,
                );
            }
        }

        let reads = Cell::new(0);
        let elapsed = || {
            reads.set(reads.get() + 1);
            Duration::from_millis(7)
        };
        let unobserved = super::super::drain::CancelFlag::new();
        end_call(&unobserved, None, None, None, None, &Status::ok(), elapsed);
        assert_eq!(reads.get(), 0, "unobserved ends do not read the clock");

        let observer = Observer::default();
        let observed = super::super::drain::CancelFlag::new();
        for _ in 0..2 {
            end_call(
                &observed,
                Some(&observer),
                None,
                None,
                None,
                &Status::ok(),
                elapsed,
            );
        }
        assert_eq!(reads.get(), 1, "duplicate ends do not read the clock");
        assert_eq!(observer.ends.load(Ordering::Relaxed), 1);
        assert_eq!(observer.elapsed_nanos.load(Ordering::Relaxed), 7_000_000);
    }
}
