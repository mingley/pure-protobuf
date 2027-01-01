//! Service ownership, listener setup and accept loops.

use super::connection::{ConnectionInfo, serve_io, wait_for_drain};
use super::dispatch::{Dispatch, Hooks, Service, Single, check_mounted};
use super::router::Router;
use super::rpc::Rpc;
use crate::config::ServerConfig;
use crate::status::Status;
use crate::tls::ServerTls;
use std::any::Any;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, mpsc, watch};

/// One [`Incoming::accept`] result: a connection, an error, or `None` if exhausted.
///
/// The `SocketAddr` is the remote peer when the transport has one. Other
/// connection facts go on [`Incoming::peer`], not this tuple.
#[allow(
    clippy::type_complexity,
    reason = "Option<Result<(Io, peer), Status>> is the accept contract"
)]
pub type IncomingAccept<Io> = Option<Result<(Io, Option<SocketAddr>), Status>>;

/// A source of already-accepted byte streams.
///
/// [`TcpListener`] and Unix listeners are served by [`Server::serve_listener`]
/// / [`Server::serve_unix_listener`] so TCP_NODELAY, TCP keepalive, and TLS
/// stay applied. Implement this for a custom acceptor (in-process duplex,
/// vsock, a TLS stack you drove yourself).
///
/// Every [`Stream`](futures_core::Stream) of `Result<Io, E>` is an `Incoming`
/// already, so `tokio_stream::wrappers::TcpListenerStream` can be served as it
/// is. When its items are a Tokio TCP or Unix stream, or a Tokio Rustls stream
/// over TCP, handlers see the same addresses, credentials and certificates as
/// with the built-in listeners. As with those, an I/O error that concerns one
/// connection, such as a reset or a failed TLS handshake, is skipped, and a
/// shortage of file descriptors is waited out. Any other error item stops the
/// server and is returned.
///
/// [`IncomingAccept`] stays `(Io, Option<SocketAddr>)`. Override [`Self::peer`]
/// to return a [`ConnectionInfo`] with a local address, mTLS identity, Unix
/// credentials, or a transport `:scheme`. The default copies the accept
/// address and does not probe `Io`.
///
/// Returning `None` means the source is exhausted: the server stops accepting,
/// sends `GOAWAY`, and drains. After the last connection, pending forever is
/// usually what you want, so the live stream is not torn down.
///
/// ```
/// use std::future::Future;
/// use std::net::SocketAddr;
/// use pbrs_grpc::{ConnectionInfo, Incoming, IncomingAccept, PeerCred, PeerIdentity};
///
/// struct One(Option<tokio::net::TcpStream>);
///
/// impl Incoming for One {
///     type Io = tokio::net::TcpStream;
///     fn accept(&mut self) -> impl Future<Output = IncomingAccept<Self::Io>> + Send {
///         let io = self.0.take();
///         async move { io.map(|io| Ok((io, None))) }
///     }
///     fn peer(&self, io: &Self::Io, remote: Option<SocketAddr>) -> ConnectionInfo {
///         let _ = (self, io, remote);
///         ConnectionInfo::new()
///             .with_remote_addr("192.0.2.1:8".parse().expect("remote"))
///             .with_local_addr("127.0.0.1:9".parse().expect("local"))
///             .with_peer_identity(PeerIdentity::from_der_certs([b"leaf"]).expect("leaf"))
///             .with_peer_cred(PeerCred::new(42, 43, Some(44)))
///             .with_scheme("https")
///     }
/// }
/// ```
pub trait Incoming: Send {
    /// Accepted byte stream. Must be an HTTP/2 prior-knowledge transport;
    /// this crate does not speak HTTP/1.1 or grpc-web.
    type Io: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static;

    /// Next connection, or `None` when the source is exhausted.
    ///
    /// `SocketAddr` is what [`crate::Rpc::remote_addr`] reports unless
    /// [`Self::peer`] replaces it; use `None` when the transport has no TCP
    /// peer (Unix, in-process). Override [`Self::peer`] to fill
    /// [`crate::Rpc::local_addr`], [`crate::Rpc::peer_identity`], [`crate::Rpc::peer_cred`], or a
    /// transport [`crate::Rpc::scheme`]. The default leaves those unset: only the
    /// TCP accept loop fills the local address, only an mTLS handshake fills
    /// the client certificate, and only the Unix accept loop fills
    /// credentials.
    fn accept(&mut self) -> impl Future<Output = IncomingAccept<Self::Io>> + Send;

    /// Facts copied onto every RPC on this connection.
    ///
    /// The default keeps the `SocketAddr` from [`Self::accept`] and does not
    /// probe `Io`. [`IncomingAccept`] is unchanged. Override this when you
    /// already know a local address, mTLS identity, Unix credentials, or a
    /// transport `:scheme` (a vsock, a TLS stack you drove, a Unix socket
    /// you accepted yourself). Applies to every call shape on that
    /// connection.
    fn peer(&self, io: &Self::Io, remote: Option<SocketAddr>) -> ConnectionInfo {
        let _ = (self, io);
        ConnectionInfo::from_accept(remote)
    }
}

impl<S, IO, E> Incoming for S
where
    S: futures_core::Stream<Item = Result<IO, E>> + Send + Unpin,
    IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Io = IO;

    async fn accept(&mut self) -> IncomingAccept<IO> {
        let mut reported = false;
        loop {
            tokio::task::consume_budget().await;
            let next = std::future::poll_fn(|cx| {
                Pin::new(&mut *self)
                    .poll_next(cx)
                    // `E` need not be `Send`, so it cannot outlive this poll.
                    .map(|next| next.map(|item| item.map_err(Into::into)))
            });
            let error: Box<dyn std::error::Error + Send + Sync> = match next.await? {
                Ok(io) => return Some(Ok((io, None))),
                Err(error) => error,
            };
            let failure = match error.downcast_ref::<std::io::Error>() {
                Some(error) if is_handshake_failure(error) => AcceptFailure::Connection,
                Some(error) => accept_failure(error),
                None => AcceptFailure::Listener,
            };
            match failure {
                AcceptFailure::Connection => {}
                AcceptFailure::Shortage => {
                    if !reported {
                        tracing::warn!(%error, "cannot accept connections, retrying");
                        reported = true;
                    }
                    tokio::time::sleep(ACCEPT_PAUSE).await;
                }
                AcceptFailure::Listener => return Some(Err(Status::from_error(error))),
            }
        }
    }

    fn peer(&self, io: &IO, _: Option<SocketAddr>) -> ConnectionInfo {
        let _ = self;
        transport_info(io)
    }
}

/// What a known Tokio transport says about its peer.
fn transport_info(io: &dyn Any) -> ConnectionInfo {
    if let Some(tcp) = io.downcast_ref::<TcpStream>() {
        if let Ok(remote) = tcp.peer_addr() {
            return ConnectionInfo::tcp(remote, tcp.local_addr().ok());
        }
    }
    if let Some(tls) = io.downcast_ref::<tokio_rustls::server::TlsStream<TcpStream>>() {
        let tcp = tls.get_ref().0;
        if let Ok(remote) = tcp.peer_addr() {
            let identity = crate::tls::peer_identity_of(tls);
            let info = ConnectionInfo::tls(remote, tcp.local_addr().ok(), identity);
            #[cfg(feature = "tonic")]
            let info = info.with_tonic_tls(tonic::transport::server::Connected::connect_info(tls));
            return info;
        }
    }
    #[cfg(unix)]
    if let Some(unix) = io.downcast_ref::<UnixStream>() {
        let info = ConnectionInfo::unix(peer_cred_of(unix), unix.peer_addr().ok());
        #[cfg(feature = "tonic")]
        let info = info.with_tonic_uds(tonic::transport::server::Connected::connect_info(unix));
        return info;
    }
    ConnectionInfo::new()
}

/// Unix-domain peer credentials from `SO_PEERCRED` (Linux) or
/// `LOCAL_PEERCRED` (macOS / *BSD).
///
/// Present on [`crate::Rpc::peer_cred`] / [`crate::Request::peer_cred`] after
/// [`Server::serve_unix`] / [`Server::serve_unix_until_shutdown`] (and the
/// `*_unlink` / `serve_unix_listener` forms), or when [`Incoming::peer`]
/// supplies them. TCP, TLS, and [`Server::serve_connection`] yield `None`
/// even when the byte stream is a Unix socket — those entry points do not
/// probe `Io`.
///
/// The kernel does not interpret uid/gid against `/etc/passwd`; an
/// interceptor that authorizes by user does that itself. `pid` is `None` on
/// platforms that only report uid/gid.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct PeerCred {
    uid: u32,
    gid: u32,
    pid: Option<u32>,
}

impl PeerCred {
    /// Construct credentials. The Unix accept loop fills these from the
    /// socket; an [`Incoming`] implementor that already probed `Io` uses this.
    #[must_use]
    pub const fn new(uid: u32, gid: u32, pid: Option<u32>) -> Self {
        Self { uid, gid, pid }
    }

    /// Effective user id of the connecting process.
    #[must_use]
    pub const fn uid(self) -> u32 {
        self.uid
    }

    /// Effective group id of the connecting process.
    #[must_use]
    pub const fn gid(self) -> u32 {
        self.gid
    }

    /// Process id of the connecting process, when the platform reports one.
    ///
    /// Linux, macOS, and *BSD typically set this. Treat `None` as "unknown",
    /// not "pid 0".
    #[must_use]
    pub const fn pid(self) -> Option<u32> {
        self.pid
    }
}

#[cfg(unix)]
pub(crate) fn peer_cred_of(io: &UnixStream) -> Option<PeerCred> {
    let cred = io.peer_cred().ok()?;
    Some(PeerCred {
        uid: cred.uid(),
        gid: cred.gid(),
        pid: cred.pid().and_then(|pid| u32::try_from(pid).ok()),
    })
}

/// Serve a single [`Service`] without a routing table.
///
/// The service selects a method with [`Service::call_boxed`]. To route by
/// service name, mount a second service with [`Self::add_service`] or use
/// [`Self::into_router`]. Both preserve the server configuration and hooks.
///
/// ```no_run
/// use pbrs_grpc::Server;
/// # use pbrs_grpc::{Rpc, Service};
/// # struct Echo;
/// # impl Service for Echo {
/// #     const NAME: &'static str = "demo.Echo";
/// #     async fn call(&self, rpc: Rpc) { rpc.unimplemented() }
/// # }
/// # async fn run() -> Result<(), pbrs_grpc::Status> {
/// Server::new(Echo)
///     .max_concurrent_streams(1024)
///     .serve("127.0.0.1:50051".parse().expect("addr"))
///     .await
/// # }
/// ```
pub struct Server<S> {
    service: Arc<S>,
    pub(super) config: ServerConfig,
    pub(super) hooks: Hooks,
}

impl<S> Clone for Server<S> {
    fn clone(&self) -> Self {
        Self {
            service: Arc::clone(&self.service),
            config: self.config,
            hooks: self.hooks.clone(),
        }
    }
}

impl<S: Service> std::fmt::Debug for Server<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("service", &S::NAME)
            .field("config", &self.config)
            .field("interceptors", &self.hooks.interceptor.is_some())
            .field(
                "response_interceptors",
                &self.hooks.response_interceptor.is_some(),
            )
            .field("observer", &self.hooks.observer.is_some())
            .field("binary_logger", &self.hooks.binlog.is_some())
            .finish()
    }
}

impl<S: Service> Server<S> {
    /// Serve `service` with the default configuration and the settings of
    /// `service` itself. A setting made here wins over the same one there.
    #[must_use]
    pub fn new(service: S) -> Self {
        Self::from_arc(Arc::new(service))
    }

    /// Wrap an existing shared service.
    #[must_use]
    pub fn from_arc(service: Arc<S>) -> Self {
        Self {
            service,
            config: ServerConfig::default(),
            hooks: Hooks::default(),
        }
    }

    /// Take the inner service back.
    #[must_use]
    pub fn into_inner(self) -> Arc<S> {
        self.service
    }

    /// Run every RPC inside the [`tracing::Span`] that `trace` returns.
    /// See [`crate::ServiceExt::trace_fn`].
    #[must_use]
    pub fn trace_fn<F>(self, trace: F) -> Server<crate::Traced<S, F>>
    where
        F: Fn(&Rpc) -> tracing::Span + Send + Sync + 'static,
    {
        Server {
            service: Arc::new(crate::Traced::from_arc(self.service, trace)),
            config: self.config,
            hooks: self.hooks,
        }
    }

    /// The settings of this server, then those of the service it wraps.
    pub(super) fn effective_config(&self) -> ServerConfig {
        match self.service.mount_config() {
            Some(inner) => self.config.over(inner.over(self.config)),
            None => self.config,
        }
    }

    pub(super) fn into_dispatch(self) -> Result<(Single<S>, ServerConfig), Status> {
        let config = self.effective_config();
        if let Some(inner) = self.service.mount_config() {
            // Every setting of the service applies or gives way to one of
            // this server. An executor or byte budget cannot be moved here.
            check_mounted(S::NAME, &inner, &inner)?;
        }
        self.service.check_members(&config)?;
        let channelz = crate::channelz::Registry::global_shared().register_server(S::NAME);
        let dispatch = Single {
            service: self.service,
            hooks: self.hooks,
            channelz: Some(channelz),
        };
        Ok((dispatch, config))
    }

    /// Mount a second service and route by service name.
    #[must_use]
    pub fn add_service<T: Service>(self, service: T) -> Router {
        self.into_router().add_service(service)
    }

    /// Convert to a router, mounting a second service when present.
    #[must_use]
    pub fn add_optional_service<T: Service>(self, service: Option<T>) -> Router {
        self.into_router().add_optional_service(service)
    }

    /// Mount this service in a [`Router`] with the same configuration and hooks.
    #[must_use]
    pub fn into_router(self) -> Router {
        let effective = self.effective_config();
        let mut router = Router::new()
            .config(effective.transport_over(self.config))
            .add_arc(self.service);
        router.rescope(effective.without_transport());
        router.hooks = self.hooks;
        router
    }
}

/// Mounting a server in a [`Router`] keeps its interceptors, response hooks,
/// observers, logger and per-RPC settings for that service. The router owns
/// the connections. Serving fails if this server has other transport settings,
/// an executor or a byte budget, because they could not apply.
impl<S: Service> Service for Server<S> {
    const NAME: &'static str = S::NAME;
    const ALIASES: &'static [&'static str] = S::ALIASES;

    async fn call(&self, mut rpc: Rpc) {
        match self.hooks.prepare_mounted(&mut rpc) {
            Ok(()) => self.service.call(rpc).await,
            Err(status) => rpc.reject(status),
        }
    }

    fn call_boxed(&self, mut rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        match self.hooks.prepare_mounted(&mut rpc) {
            Ok(()) => self.service.call_boxed(rpc),
            Err(status) => {
                rpc.reject(status);
                Box::pin(std::future::ready(()))
            }
        }
    }

    fn mount_config(&self) -> Option<ServerConfig> {
        Some(self.effective_config().with_server_parts(
            self.hooks.executor.is_custom(),
            self.hooks.byte_budget.limit().is_some(),
        ))
    }

    fn check_members(&self, server: &ServerConfig) -> Result<(), Status> {
        self.service.check_members(server)
    }
}

pub(crate) async fn bind(addr: SocketAddr) -> Result<TcpListener, Status> {
    TcpListener::bind(addr)
        .await
        .map_err(|e| Status::unavailable(e.to_string()))
}

#[cfg(unix)]
pub(crate) fn bind_unix(path: impl AsRef<std::path::Path>) -> Result<UnixListener, Status> {
    UnixListener::bind(path.as_ref()).map_err(|e| Status::unavailable(e.to_string()))
}

/// Bind `path`, unlinking a crash leftover. A live listener is left alone.
#[cfg(unix)]
pub(crate) async fn bind_unix_unlink(
    path: impl AsRef<std::path::Path>,
) -> Result<UnixListener, Status> {
    let path = path.as_ref();
    match UnixListener::bind(path) {
        Ok(listener) => Ok(listener),
        Err(e)
            if e.kind() == std::io::ErrorKind::AddrInUse
                || e.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            if unix_path_has_listener(path).await {
                return Err(Status::unavailable(format!(
                    "unix socket {} is already in use",
                    path.display()
                )));
            }
            std::fs::remove_file(path).map_err(|e| Status::unavailable(e.to_string()))?;
            UnixListener::bind(path).map_err(|e| Status::unavailable(e.to_string()))
        }
        Err(e) => Err(Status::unavailable(e.to_string())),
    }
}

/// `true` if some process owns this inode. A crash leftover fails connect
/// with `ConnectionRefused`. A live listener accepts, a full backlog returns
/// `WouldBlock`, and a stuck accept loop times out — all of those are live,
/// so we do not steal.
#[cfg(unix)]
pub(crate) async fn unix_path_has_listener(path: &std::path::Path) -> bool {
    match tokio::time::timeout(
        std::time::Duration::from_millis(50),
        UnixStream::connect(path),
    )
    .await
    {
        Ok(Ok(_stream)) => true,
        Ok(Err(e)) => !unix_connect_means_stale(&e),
        Err(_elapsed) => true,
    }
}

#[cfg(unix)]
pub(crate) fn unix_connect_means_stale(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::NotFound
            | std::io::ErrorKind::AddrNotAvailable
    )
}

pub(crate) fn connection_slots(config: ServerConfig) -> Option<Arc<Semaphore>> {
    config
        .connection_limit()
        .map(|n| Arc::new(Semaphore::new(n)))
}

/// Bind `cores` `SO_REUSEPORT` shards on `addr`, resolving port `0` to the
/// address the kernel chose. Shared by [`Server::bind_per_core`] and
/// [`Router::bind_per_core`].
pub(super) fn bind_reuseport_shards(
    addr: SocketAddr,
    cores: usize,
) -> Result<(SocketAddr, Vec<std::net::TcpListener>), Status> {
    if cores == 0 {
        return Err(Status::invalid_argument(
            "per-core serve needs at least one core",
        ));
    }
    let first = crate::rt::per_core::reuseport_listener(addr)
        .map_err(|e| Status::unavailable(e.to_string()))?;
    let bound = first
        .local_addr()
        .map_err(|e| Status::unavailable(e.to_string()))?;
    let mut listeners = Vec::with_capacity(cores);
    listeners.push(first);
    for _ in 1..cores {
        let shard = crate::rt::per_core::reuseport_listener(bound)
            .map_err(|e| Status::unavailable(e.to_string()))?;
        listeners.push(shard);
    }
    Ok((bound, listeners))
}

/// Supervise one pinned current-thread shard per listener, each running
/// [`accept_loop_with_slots`] on its own dispatch. Shared by
/// [`Server`] and [`Router`] per-core serve; the only difference is how
/// each builds its per-shard dispatch. `dispatches` must pair one to one
/// with `listeners`.
pub(super) async fn serve_per_core_shards<D: Dispatch>(
    dispatches: Vec<Arc<D>>,
    config: ServerConfig,
    listeners: Vec<std::net::TcpListener>,
    shutdown: impl Future<Output = ()> + Send,
    tls: Option<ServerTls>,
) -> Result<(), Status> {
    let cores = listeners.len();
    if cores == 0 || dispatches.len() != cores {
        return Err(Status::invalid_argument(
            "per-core serve needs at least one core",
        ));
    }
    let conn_slots = connection_slots(config);
    let rpc_slots = rpc_slots(config);
    // Stateful broadcast: a shard that boots after shutdown still sees
    // it, which a `Notify` would miss.
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (done_tx, mut done_rx) = mpsc::channel::<Result<(), Status>>(cores);
    let mut joins = Vec::with_capacity(cores);
    for ((core, listener), dispatch) in listeners.into_iter().enumerate().zip(dispatches) {
        let stopped = shutdown_rx.clone();
        let finished = done_tx.clone();
        let tls = tls.clone();
        let conn_slots = conn_slots.clone();
        let rpc_slots = rpc_slots.clone();
        let worker = std::thread::Builder::new()
            .name(format!("pbrs-per-core-{core}"))
            .spawn(move || {
                // A refused pin only costs placement; the shard still
                // serves correctly, just unpinned.
                crate::rt::per_core::pin_current_thread_to(core);
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                let outcome = match runtime {
                    Ok(runtime) => runtime.block_on(async move {
                        // Convert on the shard thread: `from_std`
                        // registers with the ambient reactor, which must
                        // be this shard's, not the caller's.
                        let listener = match TcpListener::from_std(listener) {
                            Ok(listener) => listener,
                            Err(e) => {
                                return Err(Status::unavailable(e.to_string()));
                            }
                        };
                        accept_loop_with_slots(
                            dispatch,
                            listener,
                            config,
                            async move {
                                let mut stopped = stopped;
                                stopped.wait_for(|stop| *stop).await.ok();
                            },
                            tls,
                            conn_slots,
                            rpc_slots,
                        )
                        .await
                    }),
                    Err(e) => Err(Status::unavailable(e.to_string())),
                };
                finished.blocking_send(outcome).ok();
            });
        match worker {
            Ok(join) => joins.push(join),
            Err(e) => {
                // Stop the shards that did start; nothing serves half-built.
                shutdown_tx.send(true).ok();
                for join in joins {
                    drop(join.join());
                }
                return Err(Status::unavailable(e.to_string()));
            }
        }
    }
    drop(done_tx);
    let mut shutdown = std::pin::pin!(shutdown);
    let mut stopping = false;
    let mut results = Vec::with_capacity(cores);
    while results.len() < cores {
        tokio::select! {
            biased;
            _ = &mut shutdown, if !stopping => {
                stopping = true;
                shutdown_tx.send(true).ok();
            }
            recvd = done_rx.recv() => {
                match recvd {
                    Some(outcome) => {
                        if outcome.is_err() {
                            // Shard parity with the single loop: one
                            // failed accept loop stops the serve.
                            stopping = true;
                            shutdown_tx.send(true).ok();
                        }
                        results.push(outcome);
                    }
                    None => break,
                }
            }
        }
    }
    // Reap off the executor: every shard already reported, so the joins
    // return at once, but a block is still a block.
    let reaped = tokio::task::spawn_blocking(move || {
        for join in joins {
            drop(join.join());
        }
    })
    .await;
    if let Err(e) = reaped {
        return Err(Status::internal(e.to_string()));
    }
    let mut result = Ok(());
    for outcome in results {
        if result.is_ok() {
            result = outcome;
        }
    }
    result
}

/// Create the optional RPC budget once per serving invocation.
pub(crate) fn rpc_slots(config: ServerConfig) -> Option<Arc<Semaphore>> {
    config
        .concurrent_rpc_limit()
        .map(|n| Arc::new(Semaphore::new(n)))
}

/// `None` means refuse this peer. `Some(None)` means unlimited. `Some(Some(p))`
/// is a live slot held until the connection task drops it.
pub(crate) fn take_connection_slot(
    slots: &Option<Arc<Semaphore>>,
) -> Option<Option<tokio::sync::OwnedSemaphorePermit>> {
    match slots {
        None => Some(None),
        Some(sem) => sem.clone().try_acquire_owned().ok().map(Some),
    }
}

/// How long to wait after `accept` fails for want of a resource.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// What a failed `accept` says about the listener.
enum AcceptFailure {
    /// One queued connection died. The next may be fine.
    Connection,
    /// Descriptors, memory or the network are short. The connection can stay
    /// queued and the listener stays ready, so an immediate retry would spin.
    Shortage,
    /// The listener itself is unusable.
    Listener,
}

fn accept_failure(error: &std::io::Error) -> AcceptFailure {
    use std::io::ErrorKind;
    // `EBADF` has no portable kind.
    const BAD_DESCRIPTOR: i32 = 9;
    match error.kind() {
        ErrorKind::ConnectionAborted
        | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionRefused
        | ErrorKind::Interrupted => AcceptFailure::Connection,
        ErrorKind::InvalidInput => AcceptFailure::Listener,
        _ if error.raw_os_error() == Some(BAD_DESCRIPTOR) => AcceptFailure::Listener,
        // Tokio reports a runtime that is shutting down without an OS error.
        _ if error.raw_os_error().is_none() => AcceptFailure::Listener,
        _ => AcceptFailure::Shortage,
    }
}

/// Whether an error from a stream of connections is about a handshake that
/// the stream did itself, such as TLS. A listener reports none of these.
fn is_handshake_failure(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        error.kind(),
        ErrorKind::InvalidData
            | ErrorKind::UnexpectedEof
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected
            | ErrorKind::TimedOut
    )
}

/// The next connection, a fatal listener error, or `None` once `shutdown`
/// resolves. A peer must not be able to stop the server, so failures that
/// leave the listener usable are retried here.
pub(crate) async fn next_connection<T>(
    mut shutdown: Pin<&mut impl Future<Output = ()>>,
    mut poll_accept: impl FnMut(&mut Context<'_>) -> Poll<std::io::Result<T>>,
) -> Option<std::io::Result<T>> {
    let mut pause: Option<Pin<Box<tokio::time::Sleep>>> = None;
    let mut reported = false;
    std::future::poll_fn(|cx| {
        if shutdown.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        loop {
            if let Some(sleep) = &mut pause {
                std::task::ready!(sleep.as_mut().poll(cx));
                pause = None;
            }
            let error = match std::task::ready!(poll_accept(cx)) {
                Ok(connection) => return Poll::Ready(Some(Ok(connection))),
                Err(error) => error,
            };
            match accept_failure(&error) {
                AcceptFailure::Connection => {}
                AcceptFailure::Shortage => {
                    if !reported {
                        tracing::warn!(%error, "cannot accept connections, retrying");
                        reported = true;
                    }
                    pause = Some(Box::pin(tokio::time::sleep(ACCEPT_PAUSE)));
                }
                AcceptFailure::Listener => return Poll::Ready(Some(Err(error))),
            }
        }
    })
    .await
}

/// Serve one accepted TCP connection until it ends, after its TLS handshake
/// if there is one.
pub(crate) async fn serve_tcp<D: Dispatch>(
    dispatch: Arc<D>,
    tcp: TcpStream,
    peer: SocketAddr,
    config: Arc<ServerConfig>,
    goaway: watch::Receiver<bool>,
    rpcs: Option<Arc<Semaphore>>,
    tls: Option<ServerTls>,
) {
    crate::tcp::tune_server(&tcp, *config).ok();
    let local = tcp.local_addr().ok();
    match tls {
        None => {
            drop(
                serve_io(
                    dispatch,
                    crate::bulk_read::BulkTcp::new(tcp, config.steady_receive_window()),
                    ConnectionInfo::tcp(peer, local),
                    config,
                    goaway,
                    rpcs,
                )
                .await,
            );
        }
        Some(tls) => {
            let limit = config.io_handshake_timeout();
            let accept = tokio::time::timeout(limit, tls.accept_reported(tcp, limit));
            let io = tokio::select! {
                res = accept => match res {
                    Ok(Ok(io)) => Some(io),
                    _ => None,
                },
                _ = wait_for_drain(goaway.clone()) => None,
            };
            if let Some(io) = io {
                let identity = crate::tls::peer_identity_of(&io);
                let connection = ConnectionInfo::tls(peer, local, identity);
                #[cfg(feature = "tonic")]
                let connection = connection
                    .with_tonic_tls(tonic::transport::server::Connected::connect_info(&io));
                let io = crate::tls::TlsTcp::server(io, config.steady_receive_window());
                drop(serve_io(dispatch, io, connection, config, goaway, rpcs).await);
            }
        }
    }
}

/// Accept connections until `shutdown` resolves, then drain in-flight work.
pub(crate) async fn accept_loop<D: Dispatch>(
    dispatch: Arc<D>,
    listener: TcpListener,
    config: ServerConfig,
    shutdown: impl Future<Output = ()> + Send,
    tls: Option<ServerTls>,
) -> Result<(), Status> {
    let slots = connection_slots(config);
    let rpcs = rpc_slots(config);
    accept_loop_with_slots(dispatch, listener, config, shutdown, tls, slots, rpcs).await
}

/// [`accept_loop`] with shared connection and RPC budgets for per-core serving.
pub(crate) async fn accept_loop_with_slots<D: Dispatch>(
    dispatch: Arc<D>,
    listener: TcpListener,
    config: ServerConfig,
    shutdown: impl Future<Output = ()> + Send,
    tls: Option<ServerTls>,
    slots: Option<Arc<Semaphore>>,
    rpcs: Option<Arc<Semaphore>>,
) -> Result<(), Status> {
    // Channelz: the listen socket, held for the whole accept loop.
    let _channelz_listen = dispatch.channelz_server().map(|server| {
        let local = listener
            .local_addr()
            .ok()
            .map(crate::channelz::EndpointAddr::Tcp);
        let security = if tls.is_some() {
            crate::channelz::SocketSecurity::Tls {
                local_certificate: Vec::new(),
                remote_certificate: Vec::new(),
            }
        } else {
            crate::channelz::SocketSecurity::None
        };
        crate::channelz::Registry::global_shared().register_socket(
            crate::channelz::SocketParent::Server(server),
            local,
            None,
            None,
            security,
            true,
        )
    });
    // Dropping every clone of `drain_tx` is what tells us the last connection
    // task has finished.
    let (drain_tx, mut drain_rx) = mpsc::channel::<()>(1);
    let (goaway_tx, goaway_rx) = watch::channel(false);
    let mut shutdown = std::pin::pin!(shutdown);
    let mut result = Ok(());
    loop {
        let accepted = next_connection(shutdown.as_mut(), |cx| listener.poll_accept(cx)).await;
        let Some(accepted) = accepted else {
            break;
        };
        match accepted {
            Ok((tcp, peer)) => {
                let Some(permit) = take_connection_slot(&slots) else {
                    drop(tcp);
                    continue;
                };
                let dispatch = Arc::clone(&dispatch);
                let goaway = goaway_rx.clone();
                let drain = drain_tx.clone();
                let tls = tls.clone();
                let rpcs = rpcs.clone();
                let config = Arc::new(config);
                let executor = dispatch.executor().clone();
                executor.spawn(async move {
                    serve_tcp(dispatch, tcp, peer, config, goaway, rpcs, tls).await;
                    drop(permit);
                    drop(drain);
                });
            }
            Err(e) => {
                result = Err(Status::unavailable(e.to_string()));
                break;
            }
        }
    }
    goaway_tx.send(true).ok();
    drop(goaway_tx);
    drop(drain_tx);
    // Resolves once every connection task has dropped its `drain` clone.
    while drain_rx.recv().await.is_some() {}
    result
}

/// Unix-domain accept loop. Same drain/GOAWAY contract as the TCP accept
/// loop, without TLS or `TCP_NODELAY` (neither applies).
#[cfg(unix)]
pub(crate) async fn accept_unix_loop<D: Dispatch>(
    dispatch: Arc<D>,
    listener: UnixListener,
    config: ServerConfig,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<(), Status> {
    // Channelz: the listen socket, held for the whole accept loop.
    let _channelz_listen = dispatch.channelz_server().map(|server| {
        let local = listener.local_addr().ok().and_then(|addr| {
            addr.as_pathname()
                .map(|path| crate::channelz::EndpointAddr::Uds(path.display().to_string()))
        });
        crate::channelz::Registry::global_shared().register_socket(
            crate::channelz::SocketParent::Server(server),
            local,
            None,
            None,
            crate::channelz::SocketSecurity::None,
            true,
        )
    });
    let (drain_tx, mut drain_rx) = mpsc::channel::<()>(1);
    let (goaway_tx, goaway_rx) = watch::channel(false);
    let slots = connection_slots(config);
    let rpcs = rpc_slots(config);
    let mut shutdown = std::pin::pin!(shutdown);
    let mut result = Ok(());
    loop {
        let accepted = next_connection(shutdown.as_mut(), |cx| listener.poll_accept(cx)).await;
        let Some(accepted) = accepted else {
            break;
        };
        match accepted {
            Ok((io, peer_addr)) => {
                let Some(permit) = take_connection_slot(&slots) else {
                    drop(io);
                    continue;
                };
                let dispatch = Arc::clone(&dispatch);
                let goaway = goaway_rx.clone();
                let drain = drain_tx.clone();
                let rpcs = rpcs.clone();
                let cred = peer_cred_of(&io);
                let config = Arc::new(config);
                let executor = dispatch.executor().clone();
                executor.spawn(async move {
                    let connection = ConnectionInfo::unix(cred, Some(peer_addr));
                    #[cfg(feature = "tonic")]
                    let connection = connection
                        .with_tonic_uds(tonic::transport::server::Connected::connect_info(&io));
                    drop(serve_io(dispatch, io, connection, config, goaway, rpcs).await);
                    drop(permit);
                    drop(drain);
                });
            }
            Err(e) => {
                result = Err(Status::unavailable(e.to_string()));
                break;
            }
        }
    }
    goaway_tx.send(true).ok();
    drop(goaway_tx);
    drop(drain_tx);
    while drain_rx.recv().await.is_some() {}
    result
}

/// Accept from a custom [`Incoming`] until it is exhausted or `shutdown`
/// resolves, then drain. No TLS: the acceptor already holds a byte stream.
/// A plain TCP stream gets the configured TCP options.
pub(crate) async fn accept_incoming<D: Dispatch, I: Incoming>(
    dispatch: Arc<D>,
    mut incoming: I,
    config: ServerConfig,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<(), Status> {
    let (drain_tx, mut drain_rx) = mpsc::channel::<()>(1);
    let (goaway_tx, goaway_rx) = watch::channel(false);
    let slots = connection_slots(config);
    let rpcs = rpc_slots(config);
    let shutdown = std::pin::pin!(shutdown);
    let mut shutdown = Some(shutdown);
    let mut result = Ok(());
    loop {
        tokio::task::consume_budget().await;
        let accepted = {
            let accept = std::pin::pin!(incoming.accept());
            let mut accept = Some(accept);
            std::future::poll_fn(|cx| {
                if let Some(fut) = shutdown.as_mut() {
                    if fut.as_mut().poll(cx).is_ready() {
                        return Poll::Ready(None);
                    }
                }
                if let Some(fut) = accept.as_mut() {
                    if let Poll::Ready(res) = fut.as_mut().poll(cx) {
                        return Poll::Ready(Some(res));
                    }
                }
                Poll::Pending
            })
            .await
        };
        let Some(accepted) = accepted else {
            break;
        };
        let Some(accepted) = accepted else {
            break;
        };
        match accepted {
            Ok((io, peer)) => {
                let Some(permit) = take_connection_slot(&slots) else {
                    drop(io);
                    continue;
                };
                let dispatch = Arc::clone(&dispatch);
                let goaway = goaway_rx.clone();
                let drain = drain_tx.clone();
                let rpcs = rpcs.clone();
                if let Some(tcp) = (&io as &dyn Any).downcast_ref::<TcpStream>() {
                    crate::tcp::tune_server(tcp, config).ok();
                }
                let info = incoming.peer(&io, peer);
                let config = Arc::new(config);
                let executor = dispatch.executor().clone();
                executor.spawn(async move {
                    drop(serve_io(dispatch, io, info, config, goaway, rpcs).await);
                    drop(permit);
                    drop(drain);
                });
            }
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    goaway_tx.send(true).ok();
    drop(goaway_tx);
    drop(drain_tx);
    while drain_rx.recv().await.is_some() {}
    result
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "bounded accept loop controls")]
    use super::{ACCEPT_PAUSE, next_connection};
    use std::io::{Error, ErrorKind};
    use std::task::Poll;

    #[tokio::test(start_paused = true)]
    async fn only_a_broken_listener_ends_accepting() {
        let started = tokio::time::Instant::now();
        // Newest last: two dead connections, ENOBUFS, then a live one.
        let mut results = vec![
            Err(Error::from(ErrorKind::InvalidInput)),
            Ok(7),
            Err(Error::from_raw_os_error(105)),
            Err(Error::from(ErrorKind::ConnectionReset)),
            Err(Error::from(ErrorKind::ConnectionAborted)),
        ];
        let mut never = std::pin::pin!(std::future::pending());
        let mut accept =
            |_: &mut std::task::Context<'_>| results.pop().map_or(Poll::Pending, Poll::Ready);
        let live = next_connection(never.as_mut(), &mut accept).await;
        assert_eq!(live.expect("running").expect("connection"), 7);
        assert_eq!(started.elapsed(), ACCEPT_PAUSE);
        let broken = next_connection(never.as_mut(), &mut accept).await;
        assert!(broken.expect("running").is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_interrupts_a_shortage() {
        let shutdown = std::pin::pin!(tokio::time::sleep(ACCEPT_PAUSE * 5 / 2));
        let mut attempts = 0;
        let result = next_connection(shutdown, |_| {
            attempts += 1;
            Poll::<Result<(), _>>::Ready(Err(Error::from_raw_os_error(105)))
        })
        .await;
        assert!(result.is_none());
        assert_eq!(attempts, 3);
    }
}
