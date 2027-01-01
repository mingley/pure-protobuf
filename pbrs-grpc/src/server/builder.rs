//! Builders and listener entry points shared by [`Server`] and [`Router`].

use super::accept::{
    Incoming, Server, accept_incoming, accept_loop, bind, bind_reuseport_shards, rpc_slots,
    serve_per_core_shards,
};
#[cfg(unix)]
use super::accept::{accept_unix_loop, bind_unix, bind_unix_unlink};
use super::connection::serve_one;
use super::dispatch::Service;
use super::router::Router;
use crate::compression::{Codec, CompressionAlgorithm};
use crate::config::ServerConfig;
use crate::limits::{ByteBudgetTracker, MessageLimits};
use crate::status::Status;
use crate::telemetry::{LifecycleObserver, ObserverChain};
use crate::tls::ServerTls;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::UnixListener;

// Each type supplies into_dispatch(). A single service keeps its concrete
// dispatch type at every entry point, including per-core listeners.
macro_rules! server_methods {
    ($($method:item)*) => {
        impl<S: Service> Server<S> { $($method)* }
        impl Router { $($method)* }
    };
}

// The canonical defaults, validation and documentation live on ServerConfig.
macro_rules! config_setters {
    ($( $(#[$doc:meta])* $name:ident($arg:ident: $ty:ty); )*) => {
        server_methods! {
            $(
                $(#[$doc])*
                #[doc = concat!(" See [`ServerConfig::", stringify!($name), "`].")]
                #[must_use]
                pub fn $name(mut self, $arg: $ty) -> Self {
                    self.config = self.config.$name($arg);
                    self
                }
            )*
        }
    };
}

config_setters! {
    /// Limit each incoming message after decompression.
    max_decoding_message_size(limit: usize);
    /// Limit each outgoing message before compression.
    max_encoding_message_size(limit: usize);
    /// Replace both per-message limits.
    message_limits(limits: MessageLimits);
    /// Limit RPCs across all connections and listener shards.
    max_concurrent_rpcs(n: usize);
    /// Limit open connections across listener shards.
    max_concurrent_connections(n: usize);
    /// Limit simultaneous peer streams on one HTTP/2 connection.
    max_concurrent_streams(streams: u32);
    /// Set the initial receive window per HTTP/2 stream.
    initial_stream_window_size(bytes: u32);
    /// Set the initial receive window for an entire connection.
    initial_connection_window_size(bytes: u32);
    /// Set the largest HTTP/2 frame payload the peer may send.
    max_frame_size(bytes: u32);
    /// Limit uncompressed HTTP/2 header lists.
    max_header_list_size(bytes: u32);
    /// Set the HPACK dynamic table size advertised to the peer.
    header_table_size(bytes: u32);
    /// Set the budget for framing small HTTP/2 DATA writes.
    data_frame_budget(bytes: usize);
    /// Set the HTTP/2 send-buffer threshold per stream.
    max_send_buffer_size(bytes: usize);
    /// Limit resets waiting in the accept queue.
    max_pending_accept_reset_streams(n: usize);
    /// Bound resets caused by local protocol errors.
    max_local_error_reset_streams(n: usize);
    /// Bound the number of recently reset streams tracked per connection.
    max_concurrent_reset_streams(n: usize);
    /// Set how long to remember locally reset streams.
    reset_stream_duration(dur: Duration);
    /// Cap each RPC, preserving earlier client deadlines.
    timeout(timeout: Duration);
    /// Choose the compression effort for gzip responses.
    gzip_compression_level(level: u32);
    /// Control whether compressed requests are accepted.
    accept_compressed(accept: bool);
    /// Choose the codec for compressed responses.
    compression_codec(codec: Codec);
    /// Choose any compression algorithm for responses, including deflate.
    compression_algorithm(algorithm: CompressionAlgorithm);
    /// Size receive windows from the measured bandwidth-delay product.
    adaptive_window(enable: bool);
    /// Set the first window that adaptive sizing advertises.
    adaptive_window_initial_size(bytes: u32);
    /// Limit how far adaptive sizing can grow a window.
    adaptive_window_max_size(bytes: u32);
    /// Set the interval between HTTP/2 keepalive PINGs.
    keep_alive_interval(interval: Duration);
    /// Set the wait for a keepalive acknowledgement.
    keep_alive_timeout(timeout: Duration);
    /// Set the shortest interval at which clients may send PINGs.
    permit_keep_alive_time(interval: Duration);
    /// Permit client PINGs at that interval without an active RPC.
    permit_keep_alive_without_calls(permit: bool);
    /// Set `TCP_NODELAY` on accepted TCP sockets.
    tcp_nodelay(enabled: bool);
    /// Configure idle time before the first TCP keepalive probe.
    tcp_keepalive(time: Duration);
    /// Set the interval between TCP keepalive probes.
    tcp_keepalive_interval(interval: Duration);
    /// Set the number of unanswered TCP probes before disconnecting.
    tcp_keepalive_retries(retries: u32);
    /// Start draining a connection when it reaches its age limit.
    max_connection_age(age: Duration);
    /// Start draining an idle connection.
    max_connection_idle(idle: Duration);
    /// Limit how long active RPCs have to finish during a drain.
    max_connection_age_grace(grace: Duration);
    /// Limit time spent waiting for TLS and the HTTP/2 preface.
    handshake_timeout(timeout: Duration);
}

#[cfg(feature = "grpc-web")]
server_methods! {
    /// Let browser pages from any origin call this server over gRPC-Web.
    /// See [`ServerConfig::grpc_web_allow_any_origin`].
    #[must_use]
    pub fn grpc_web_allow_any_origin(mut self) -> Self {
        self.config = self.config.grpc_web_allow_any_origin();
        self
    }

    /// Let browser pages from `origin` call this server over gRPC-Web.
    /// See [`ServerConfig::grpc_web_allow_origin`].
    #[must_use]
    pub fn grpc_web_allow_origin(mut self, origin: &'static str) -> Self {
        self.config = self.config.grpc_web_allow_origin(origin);
        self
    }
}

server_methods! {
    /// Replace the transport, message and admission settings as a unit.
    #[must_use]
    pub fn config(mut self, config: ServerConfig) -> Self {
        self.config = config;
        self
    }

    /// The effective transport, message and admission settings.
    #[must_use]
    pub fn server_config(&self) -> ServerConfig {
        self.effective_config()
    }

    /// Current per-message limits. See [`Self::message_limits`].
    #[must_use]
    pub fn limits(&self) -> MessageLimits {
        self.effective_config().limits()
    }

    /// The cap set by [`Self::max_concurrent_rpcs`], or `None` if unlimited.
    #[must_use]
    pub fn concurrent_rpc_limit(&self) -> Option<usize> {
        self.effective_config().concurrent_rpc_limit()
    }

    /// The threshold set by [`Self::max_send_buffer_size`].
    #[must_use]
    pub fn send_buffer_size(&self) -> usize {
        self.effective_config().send_buffer_size()
    }

    /// Enable compression by default when the client accepts it.
    /// See [`ServerConfig::send_compressed`] and [`crate::Response::set_compress`].
    #[must_use]
    pub fn send_compressed(mut self) -> Self {
        self.config = self.config.send_compressed(true);
        self
    }

    /// The configured RPC timeout before applying an earlier client deadline.
    #[must_use]
    pub fn rpc_timeout(&self) -> Option<Duration> {
        self.effective_config().rpc_timeout()
    }

    /// Whether the server compresses responses by default.
    #[must_use]
    pub fn compresses_outbound(&self) -> bool {
        self.effective_config().compresses_outbound()
    }

    /// Compression level for outgoing gzip messages.
    #[must_use]
    pub fn gzip_level(&self) -> u32 {
        self.effective_config().gzip_level()
    }

    /// Whether the server accepts compressed requests.
    #[must_use]
    pub fn accepts_compressed(&self) -> bool {
        self.effective_config().accepts_compressed()
    }

    /// Schedule accepted connection drivers on a custom [`crate::Executor`].
    ///
    /// The executor controls placement even when using separate listener shards.
    /// [`Self::serve_connection`] remains caller-driven.
    #[must_use]
    pub fn executor(mut self, executor: impl crate::Executor) -> Self {
        self.hooks.executor = crate::executor::TaskExecutor::new(executor);
        self
    }

    /// Replace the byte tracker with one capped at `limit` charged bytes.
    /// [`ByteBudgetTracker`] lists which allocations count toward this limit.
    #[must_use]
    pub fn byte_budget(mut self, limit: usize) -> Self {
        self.hooks.byte_budget = ByteBudgetTracker::with_limit(limit);
        self
    }

    /// Share an existing [`ByteBudgetTracker`] across servers.
    #[must_use]
    pub fn with_byte_budget_tracker(mut self, tracker: ByteBudgetTracker) -> Self {
        self.hooks.byte_budget = tracker;
        self
    }

    /// The active byte budget tracker.
    #[must_use]
    pub fn byte_budget_tracker(&self) -> &ByteBudgetTracker {
        &self.hooks.byte_budget
    }

    /// Bytes currently charged to this tracker.
    #[must_use]
    pub fn byte_budget_allocated(&self) -> usize {
        self.hooks.byte_budget.allocated()
    }

    /// The byte budget, or `None` if unlimited.
    #[must_use]
    pub fn byte_budget_limit(&self) -> Option<usize> {
        self.hooks.byte_budget.limit()
    }

    /// Whether all byte reservations have been released.
    #[must_use]
    pub fn is_byte_budget_quiescent(&self) -> bool {
        self.hooks.byte_budget.is_quiescent()
    }

    /// Inspect or modify incoming RPCs before reading the body.
    ///
    /// Interceptors run in registration order. Return an error to reject the
    /// call before the handler runs. Use [`crate::Rpc::extensions_mut`] to
    /// pass typed state to a handler or [`crate::Intercepted`] to wrap one service.
    ///
    /// ```
    /// use pbrs_grpc::{Router, Rpc, Status};
    ///
    /// let router = Router::new().intercept(|rpc: &mut Rpc| {
    ///     if rpc.metadata().get("authorization").is_none() {
    ///         return Err(Status::unauthenticated("missing credentials"));
    ///     }
    ///     Ok(())
    /// });
    /// ```
    #[must_use]
    pub fn intercept<I: crate::Interceptor>(mut self, interceptor: I) -> Self {
        self.hooks.interceptor = Some(match self.hooks.interceptor {
            None => Arc::new(interceptor),
            Some(prev) => Arc::new(crate::interceptor::Then::new(prev, interceptor)),
        });
        self
    }

    /// Add a gRFC A43 authorization check to the interceptor chain.
    /// Denied calls return [`crate::Code::PermissionDenied`] before dispatch.
    #[must_use]
    pub fn authorization_policy(self, provider: impl Into<crate::authz::Provider>) -> Self {
        self.intercept(crate::authz::AuthzInterceptor::new(provider))
    }

    /// Run a [`crate::ResponseInterceptor`] after a successful handler.
    ///
    /// Hooks run in registration order. Returning an error replaces the response
    /// with a trailers-only status. A handler error skips the hooks.
    /// Use [`crate::ResponseParts::metadata_mut`] to add a response header.
    /// Response extensions stay local.
    #[must_use]
    pub fn on_response<I: crate::ResponseInterceptor>(mut self, interceptor: I) -> Self {
        self.hooks.response_interceptor = Some(match self.hooks.response_interceptor {
            None => Arc::new(interceptor),
            Some(prev) => Arc::new(crate::interceptor::ResponseThen::new(prev, interceptor)),
        });
        self
    }

    /// Observe queueing, payload sizes, completion and cancellation in
    /// registration order. Paths and authorities come from the peer. Use
    /// [`crate::telemetry::BoundedMetricObserver`] to limit metric cardinality.
    #[must_use]
    pub fn observer<O: LifecycleObserver>(mut self, observer: O) -> Self {
        self.hooks.observer = Some(match self.hooks.observer {
            None => Arc::new(observer),
            Some(prev) => Arc::new(ObserverChain::new(prev, Arc::new(observer))),
        });
        self
    }

    /// Log selected RPCs with [`crate::binlog::BinaryLogger`].
    /// Credential headers are omitted and sensitive metadata values are masked.
    #[must_use]
    pub fn binary_logger(mut self, logger: crate::binlog::BinaryLogger) -> Self {
        self.hooks.binlog = Some(Arc::new(logger));
        self
    }

    /// Bind `addr` and serve until the listener fails.
    pub async fn serve(self, addr: SocketAddr) -> Result<(), Status> {
        self.serve_listener(bind(addr).await?).await
    }

    /// Serve on an existing listener until the listener itself fails.
    pub async fn serve_listener(self, listener: TcpListener) -> Result<(), Status> {
        self.serve_with_shutdown(listener, std::future::pending())
            .await
    }

    /// Serve on a bound listener until `shutdown` resolves. Stop accepting
    /// connections, interrupt pending handshakes and send HTTP/2 GOAWAY on
    /// each established connection. TLS and Unix listeners drain the same way.
    ///
    /// In-flight RPCs have [`ServerConfig::max_connection_age_grace`] to
    /// finish (10 s by default). When grace expires the server closes the
    /// connection and cancels unfinished calls. A connection already draining
    /// keeps its original deadline. Allow additional time for scheduling and
    /// application cleanup before terminating the process.
    ///
    /// Use [`Self::serve_until_shutdown`] to bind an address before serving.
    /// [`crate::health::HealthReporter::shutdown`] changes readiness only.
    pub async fn serve_with_shutdown(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        let (dispatch, config) = self.into_dispatch()?;
        accept_loop(Arc::new(dispatch), listener, config, shutdown, None).await
    }

    /// Bind `addr` and serve until `shutdown` resolves, then drain.
    ///
    /// This is the address form of [`Self::serve_with_shutdown`].
    pub async fn serve_until_shutdown(
        self,
        addr: SocketAddr,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        self.serve_with_shutdown(bind(addr).await?, shutdown).await
    }

    /// Bind `path` and serve h2c over a Unix domain socket until the listener
    /// fails.
    ///
    /// `path` must not already be bound. This does not unlink a leftover
    /// socket file; use [`Self::serve_unix_unlink`] after a crash. TLS over a
    /// Unix socket is not supported; use [`Self::serve_tls`] on TCP.
    /// Each RPC carries [`crate::Rpc::peer_cred`] from `SO_PEERCRED` / `LOCAL_PEERCRED`.
    /// To bind and then drain on a signal, use [`Self::serve_unix_until_shutdown`].
    #[cfg(unix)]
    pub async fn serve_unix(self, path: impl AsRef<std::path::Path>) -> Result<(), Status> {
        self.serve_unix_listener(bind_unix(path)?).await
    }

    /// [`Self::serve_unix`], after unlinking a crash leftover.
    ///
    /// A crash leaves a socket inode that is not accepting. This unlinks that
    /// leftover and binds. If another process is actually listening on `path`,
    /// the file is left alone and this returns [`crate::Code::Unavailable`].
    /// To unlink, bind, and then drain on a signal, use
    /// [`Self::serve_unix_unlink_until_shutdown`].
    #[cfg(unix)]
    pub async fn serve_unix_unlink(self, path: impl AsRef<std::path::Path>) -> Result<(), Status> {
        self.serve_unix_listener(bind_unix_unlink(path).await?)
            .await
    }

    /// Serve h2c on an existing Unix listener until the listener itself fails.
    #[cfg(unix)]
    pub async fn serve_unix_listener(self, listener: UnixListener) -> Result<(), Status> {
        self.serve_unix_with_shutdown(listener, std::future::pending())
            .await
    }

    /// Drain the Unix listener on shutdown. See [`Self::serve_with_shutdown`].
    #[cfg(unix)]
    pub async fn serve_unix_with_shutdown(
        self,
        listener: UnixListener,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        let (dispatch, config) = self.into_dispatch()?;
        accept_unix_loop(Arc::new(dispatch), listener, config, shutdown).await
    }

    /// Bind `path` and serve h2c until `shutdown` resolves, then drain.
    ///
    /// This is the path form of [`Self::serve_unix_with_shutdown`].
    #[cfg(unix)]
    pub async fn serve_unix_until_shutdown(
        self,
        path: impl AsRef<std::path::Path>,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        self.serve_unix_with_shutdown(bind_unix(path)?, shutdown)
            .await
    }

    /// [`Self::serve_unix_until_shutdown`], after unlinking a crash leftover.
    /// A live listener is left alone. See
    /// [`Self::serve_unix_unlink`].
    #[cfg(unix)]
    pub async fn serve_unix_unlink_until_shutdown(
        self,
        path: impl AsRef<std::path::Path>,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        self.serve_unix_with_shutdown(bind_unix_unlink(path).await?, shutdown)
            .await
    }

    /// Serve on `listener` as an xDS control plane directs (A36) until
    /// `shutdown` resolves, then drain. See [`crate::xds::XdsServerConfig`].
    ///
    /// The control plane supplies TLS settings and access rules, and can
    /// change them at any time. Connections are closed until it has sent a
    /// usable listener. This fails at once only for a bootstrap document or
    /// address that can never work.
    #[cfg(feature = "xds")]
    pub async fn serve_xds(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send,
        xds: crate::xds::XdsServerConfig,
    ) -> Result<(), Status> {
        let (dispatch, config) = self.into_dispatch()?;
        crate::xds::serve(Arc::new(dispatch), listener, config, shutdown, xds).await
    }

    /// Bind `addr` and serve over TLS until the listener fails.
    ///
    /// To bind and then drain on a signal, use [`Self::serve_tls_until_shutdown`].
    /// `:scheme` is `https` on every call shape. mTLS fills
    /// [`crate::Rpc::peer_identity`] on every call shape.
    pub async fn serve_tls(self, addr: SocketAddr, tls: ServerTls) -> Result<(), Status> {
        self.serve_tls_with_shutdown(bind(addr).await?, std::future::pending(), tls)
            .await
    }

    /// Drain the TLS or mTLS listener on shutdown. See [`Self::serve_with_shutdown`].
    pub async fn serve_tls_with_shutdown(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send,
        tls: ServerTls,
    ) -> Result<(), Status> {
        let (dispatch, config) = self.into_dispatch()?;
        accept_loop(Arc::new(dispatch), listener, config, shutdown, Some(tls)).await
    }

    /// Bind `addr` and serve over TLS until `shutdown` resolves, then drain.
    ///
    /// This is the address form of [`Self::serve_tls_with_shutdown`].
    pub async fn serve_tls_until_shutdown(
        self,
        addr: SocketAddr,
        shutdown: impl Future<Output = ()> + Send,
        tls: ServerTls,
    ) -> Result<(), Status> {
        self.serve_tls_with_shutdown(bind(addr).await?, shutdown, tls)
            .await
    }

    /// Serve `cores` shards of this service on `addr` until `shutdown`
    /// resolves, then drain.
    ///
    /// Each shard has a `SO_REUSEPORT` listener and a current-thread Tokio
    /// runtime pinned to its core on Linux. A custom [`Self::executor`]
    /// can place connection tasks on other threads.
    /// RPC admission only takes a shared permit when a cap is configured.
    ///
    /// Each shard follows [`Self::serve_with_shutdown`]. This waits for
    /// every shard to drain. If an accept loop fails, it stops the others.
    /// All shards share the configured connection and RPC limits. A busy
    /// shard can use all available permits even when the cap is smaller
    /// than the number of shards.
    ///
    /// Returns `invalid_argument` when `cores` is zero. Pass a shard count
    /// near the machine's CPU count; oversubscribing only adds threads.
    /// Unix sockets have no `SO_REUSEPORT` equivalent; this mode is TCP
    /// only. Pair [`Self::bind_per_core`] with [`Self::serve_per_core_on`]
    /// when the bound address is needed up front (port `0`).
    pub async fn serve_per_core(
        self,
        addr: SocketAddr,
        cores: usize,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        let (_, listeners) = self.bind_per_core(addr, cores)?;
        self.serve_per_core_on(listeners, shutdown).await
    }

    /// [`Self::serve_per_core`] over TLS. Applies to every call shape,
    /// including mTLS.
    pub async fn serve_tls_per_core(
        self,
        addr: SocketAddr,
        cores: usize,
        shutdown: impl Future<Output = ()> + Send,
        tls: ServerTls,
    ) -> Result<(), Status> {
        let (_, listeners) = self.bind_per_core(addr, cores)?;
        self.serve_tls_per_core_on(listeners, shutdown, tls).await
    }

    /// Bind `cores` `SO_REUSEPORT` shards on `addr`, resolving port `0` to
    /// the address the kernel chose. Serve them with
    /// [`Self::serve_per_core_on`].
    ///
    /// The shards are std listeners on purpose: each shard converts its
    /// own to Tokio on its own thread, so readiness never depends on the
    /// reactor that called this. Returns `invalid_argument` when `cores`
    /// is zero. A bad address fails here, before any thread starts.
    pub fn bind_per_core(
        &self,
        addr: SocketAddr,
        cores: usize,
    ) -> Result<(SocketAddr, Vec<std::net::TcpListener>), Status> {
        bind_reuseport_shards(addr, cores)
    }

    /// [`Self::serve_per_core`] on pre-bound shards from
    /// [`Self::bind_per_core`]. The shard count is the listener count.
    pub async fn serve_per_core_on(
        self,
        listeners: Vec<std::net::TcpListener>,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        self.serve_per_core_inner(listeners, shutdown, None).await
    }

    /// [`Self::serve_per_core_on`] over TLS. Applies to every call shape,
    /// including mTLS.
    pub async fn serve_tls_per_core_on(
        self,
        listeners: Vec<std::net::TcpListener>,
        shutdown: impl Future<Output = ()> + Send,
        tls: ServerTls,
    ) -> Result<(), Status> {
        self.serve_per_core_inner(listeners, shutdown, Some(tls))
            .await
    }

    async fn serve_per_core_inner(
        self,
        listeners: Vec<std::net::TcpListener>,
        shutdown: impl Future<Output = ()> + Send,
        tls: Option<ServerTls>,
    ) -> Result<(), Status> {
        let config = self.server_config();
        let mut dispatches = Vec::with_capacity(listeners.len());
        for _ in 0..listeners.len() {
            let (dispatch, _) = self.clone().into_dispatch()?;
            dispatches.push(Arc::new(dispatch));
        }
        serve_per_core_shards(dispatches, config, listeners, shutdown, tls).await
    }

    /// Serve a single already-accepted byte stream until it closes.
    ///
    /// No accept loop, no TLS, no TCP options. Pair with [`crate::Channel::from_io`].
    /// Each call gets a separate RPC budget. Use [`Self::serve_with_incoming`]
    /// to share a cap across several already-accepted connections.
    /// [`crate::Rpc::remote_addr`], [`crate::Rpc::local_addr`], [`crate::Rpc::peer_identity`],
    /// and [`crate::Rpc::peer_cred`] are `None`. Generated handlers see the same
    /// empty facts on [`crate::Request`] and [`crate::Parts`]. [`crate::Rpc::scheme`] is the peer's
    /// `:scheme`. Use [`Self::serve_with_incoming`] and [`crate::Incoming::peer`]
    /// when a custom acceptor already knows those facts.
    ///
    /// ```no_run
    /// # async fn run(
    /// #     io: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    /// # ) -> Result<(), pbrs_grpc::Status> {
    /// # use pbrs_grpc::{Rpc, Server, Service};
    /// # struct Echo;
    /// # impl Service for Echo {
    /// #     const NAME: &'static str = "demo.Echo";
    /// #     async fn call(&self, rpc: Rpc) { rpc.unimplemented() }
    /// # }
    /// Server::new(Echo).serve_connection(io).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn serve_connection<IO>(self, io: IO) -> Result<(), Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        let slots = rpc_slots(self.effective_config());
        self.serve_connection_with_slots(io, slots).await
    }

    pub(crate) async fn serve_connection_with_slots<IO: crate::rt::Io>(
        self,
        io: IO,
        slots: Option<Arc<tokio::sync::Semaphore>>,
    ) -> Result<(), Status> {
        let (dispatch, config) = self.into_dispatch()?;
        serve_one(Arc::new(dispatch), io, None, config, slots).await
    }

    /// Serve connections from `incoming` until it is exhausted or the
    /// listener-side work fails.
    /// Pass a stream of accepted connections, such as
    /// `tokio_stream::wrappers::TcpListenerStream`, or your own [`Incoming`].
    ///
    /// ```no_run
    /// # async fn run(greeter: impl pbrs_grpc::Service) -> Result<(), pbrs_grpc::Status> {
    /// use tokio_stream::wrappers::TcpListenerStream;
    ///
    /// let listener = tokio::net::TcpListener::bind("127.0.0.1:50051").await?;
    /// pbrs_grpc::Server::new(greeter)
    ///     .serve_with_incoming(TcpListenerStream::new(listener))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Override [`crate::Incoming::peer`] to fill [`crate::Rpc::local_addr`],
    /// [`crate::Rpc::peer_identity`], [`crate::Rpc::peer_cred`], or a transport
    /// [`crate::Rpc::scheme`] without changing [`crate::IncomingAccept`].
    pub async fn serve_with_incoming<I: Incoming>(self, incoming: I) -> Result<(), Status> {
        self.serve_with_incoming_shutdown(incoming, std::future::pending())
            .await
    }

    /// Accept until `shutdown` resolves or `incoming` ends, then drain
    /// existing connections as in [`Self::serve_with_shutdown`].
    pub async fn serve_with_incoming_shutdown<I: Incoming>(
        self,
        incoming: I,
        shutdown: impl Future<Output = ()> + Send,
    ) -> Result<(), Status> {
        let (dispatch, config) = self.into_dispatch()?;
        accept_incoming(Arc::new(dispatch), incoming, config, shutdown).await
    }
}
