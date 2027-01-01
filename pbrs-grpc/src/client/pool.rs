//! Connection slots, picking, acquisition and retirement.

use super::channel::Dial;
use super::retry::RetryStatsRecorder;
use super::streaming::run_server_stream;
use super::{Channel, Target};
use crate::config::ChannelConfig;
use crate::health::{HealthCheckRequest, HealthCheckResponse};
use crate::lb::{
    CallReports, HealthSignal, LbPolicy, Pick, PickFirst, Selection, disables_health_check,
    ensure_default_policies_registered, first_registered_policy, instantiate, signal_for,
    transient_backoff,
};
use crate::limits::{ByteBudgetTracker, BytePermit};
use crate::metadata::Metadata;
use crate::orca::{OrcaLoadReport, OrcaLoadReportRequest};
use crate::resolver::{
    Resolution, ResolvedAddress, ResolverConfig, ResolverHandle, ResolverTask, parse_target,
    resolver_for,
};
use crate::service_config::{LbPolicyConfig, ServiceConfig, SharedServiceConfig};
use crate::short_lock::Mutex;
use crate::status::{Code, Status};
use crate::stream::Streaming;
use crate::telemetry::{LifecycleObserver, ReconnectEvent};
use crate::tls::ClientTls;
use crate::transport::{ClientConnection, SendRequest, h2 as backend};
use http::uri::Authority;
use std::collections::HashMap;
use std::future::Future;
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::task::Poll;
use std::time::Duration;
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;

mod balanced;
mod connect;
mod dials;
mod resolved;
mod scale;
mod timers;
mod watches;

pub(crate) use scale::Line;

pub(crate) use connect::finish_h2_with_executor;
#[cfg(unix)]
use connect::handshake;
use connect::{dial_racing, dial_tcp, handshake_with_executor};

pub(super) use balanced::connect as connect_balanced;
use dials::Dials;
pub(crate) use resolved::{RequestMetadata, ResolverPicker};
#[cfg(test)]
use watches::admit_slot_watch;
use watches::{
    HealthTarget, admit_health_watch, reuse_health_ok, spawn_health_watch, spawn_oob_watch,
};

pub(super) struct BalanceInput {
    pub(super) uri: http::Uri,
    pub(super) origin: Option<Arc<http::Uri>>,
    pub(super) target: BalanceTarget,
    /// Settings of the endpoint. An https URI without any uses the web roots.
    pub(super) tls: Option<ClientTls>,
    pub(super) executor: crate::executor::TaskExecutor,
}

/// Where a balanced endpoint is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum BalanceTarget {
    Tcp(String),
    #[cfg(unix)]
    Unix(PathBuf),
}

/// One pooled HTTP/2 client. `gen` changes whenever the slot is redialed, so a
/// grabber that observed the previous generation die does not overwrite a
/// reconnect that already landed. `send` is `None` until the first successful
/// handshake on a lazy channel, and after a dead handle is discarded or the
/// slot idle-closes.
#[derive(Default)]
pub(crate) struct ConnSlot {
    pub(crate) r#gen: u64,
    pub(crate) send: Option<backend::SendRequest>,
    /// Stops the connection driver (idle close, age close, lost-race handshake, drop).
    pub(crate) stop: Option<watch::Sender<bool>>,
    /// One health watch per transport, including the UNIMPLEMENTED fallback.
    /// Keyed round robin keeps its equivalent token in the policy.
    health_watch: Option<watch::Receiver<bool>>,
    /// Cancel the optional age/idle task when this generation retires.
    cancel_timer: Option<tokio::sync::oneshot::Sender<()>>,
    dials: Option<Arc<Dials>>,
    /// Outstanding RPCs; `None` when neither idle-close nor age is configured.
    pub(crate) busy: Option<Arc<crate::keepalive::Busy>>,
    /// Pinned resolver address. URI-keyed balanced entries keep their dial
    /// target on the route so hostnames are resolved on each connection.
    pub(crate) address: Option<ResolvedAddress>,
    /// The alternate address that the connection uses instead.
    alternate: Option<ResolvedAddress>,
    /// Channelz socket for the live connection; dropping unregisters.
    /// Taken (unregistering) wherever `send` is cleared.
    pub(crate) channelz_socket: Option<crate::channelz::SocketHandle>,
    /// Channelz subchannel for the entry's resolver address or balanced TCP
    /// target. Lives with the entry across redials.
    pub(crate) channelz_subchannel: Option<crate::channelz::SubchannelHandle>,
    /// More connections to the same backend, once a call had to wait for one.
    scale: Option<Arc<scale::Scale>>,
    /// When the connection reaches its maximum age.
    expires: Option<tokio::time::Instant>,
}

impl ConnSlot {
    fn cancel_timer(&mut self) {
        if let Some(cancel) = self.cancel_timer.take() {
            cancel.send(()).ok();
        }
    }

    /// Whether calls need a place from [`ChannelInner::place`]. If not, they
    /// count as active from here.
    fn start(&self, inner: &ChannelInner) -> (bool, Option<crate::keepalive::Lease>) {
        if self.scale.is_some() || inner.connection_cap() > 1 {
            return (true, None);
        }
        let lease = self.busy.as_ref().map(crate::keepalive::Busy::start);
        (false, lease)
    }

    fn watching(&self, stop: &watch::Receiver<bool>) -> bool {
        self.health_watch
            .as_ref()
            .is_some_and(|owner| owner.same_channel(stop))
    }

    async fn clear_health(&mut self, policy: &LbPolicy) {
        if self.health_watch.is_some() {
            if let Some(address) = &self.address {
                policy.note_health_gone(address).await;
            }
            self.health_watch = None;
        }
    }
}

/// A finished handshake: the sender plus the handles that stop its driver.
pub(crate) struct Dialed {
    pub(crate) send: backend::SendRequest,
    pub(crate) stop: watch::Sender<bool>,
    pub(crate) busy: Option<Arc<crate::keepalive::Busy>>,
    /// Local socket address, when the transport reports one (TCP;
    /// Unix clients are unnamed).
    pub(crate) local_addr: Option<crate::channelz::EndpointAddr>,
    /// Connected peer address, when the transport reports one.
    pub(crate) peer_addr: Option<crate::channelz::EndpointAddr>,
}

#[derive(Debug)]
pub(crate) struct SlotLoad {
    in_flight: AtomicUsize,
    max_streams: AtomicUsize,
}

impl SlotLoad {
    fn new() -> Self {
        Self {
            in_flight: AtomicUsize::new(0),
            max_streams: AtomicUsize::new(usize::MAX),
        }
    }

    fn snapshot(&self) -> (usize, usize) {
        (
            self.in_flight.load(Ordering::Relaxed),
            self.max_streams.load(Ordering::Relaxed).max(1),
        )
    }

    fn start(self: &Arc<Self>, max_streams: usize) -> SlotLoadGuard {
        self.max_streams
            .store(max_streams.max(1), Ordering::Relaxed);
        self.start_inflight()
    }

    /// Count one in-flight RPC and leave the concurrency cap alone.
    ///
    /// A one-slot pool never reads that cap. Refreshing it locked the
    /// connection on every warm RPC.
    fn start_inflight(self: &Arc<Self>) -> SlotLoadGuard {
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        SlotLoadGuard {
            load: Arc::clone(self),
        }
    }
}

#[derive(Debug)]
pub(crate) struct SlotLoadGuard {
    load: Arc<SlotLoad>,
}

impl Drop for SlotLoadGuard {
    fn drop(&mut self) {
        self.load.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Bounds how often one attempt moves on from an endpoint it cannot reach.
const MAX_REDIALS: usize = 16;

/// Identifies exactly which transport an attempt used. A resolver can
/// remove and recreate a slot at the same address with the same generation.
pub(crate) enum ConnectionRoute {
    Direct {
        index: usize,
        generation: u64,
    },
    Resolved {
        entry: Weak<Mutex<ConnSlot>>,
        generation: u64,
    },
    Balanced {
        route: Arc<balanced::Route>,
        generation: u64,
        /// Set for a connection beside the one in the endpoint's slot.
        added: Option<Weak<Mutex<ConnSlot>>>,
    },
    /// Resolved, and requests carry the endpoint's own name (A81).
    #[cfg(feature = "xds")]
    Named(Box<NamedRoute>),
}

#[cfg(feature = "xds")]
pub(crate) struct NamedRoute {
    entry: Weak<Mutex<ConnSlot>>,
    generation: u64,
    authority: Authority,
}

impl ConnectionRoute {
    /// The authority of the endpoint, if it has its own.
    #[inline]
    pub(crate) fn authority(&self) -> Option<&Authority> {
        match self {
            Self::Balanced { route, .. } => Some(route.request_authority()),
            #[cfg(feature = "xds")]
            Self::Named(route) => Some(&route.authority),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn scheme(&self) -> Option<&http::uri::Scheme> {
        match self {
            Self::Balanced { route, .. } => Some(route.request_scheme()),
            _ => None,
        }
    }

    /// Whether the connection is known not to use TLS, although the channel
    /// could not tell before it was picked.
    #[inline]
    pub(crate) fn cleartext(&self) -> bool {
        matches!(self, Self::Balanced { route, .. } if !route.secure())
    }
}

/// Occupancy for one physical attempt. The response reader owns it after
/// headers. Early drops release the counter without fabricating an outcome.
#[derive(Default)]
pub(crate) enum AttemptLoad {
    #[default]
    None,
    Direct {
        _guard: SlotLoadGuard,
    },
    Selected {
        _guard: crate::lb::LrTrack,
        reports: CallReports,
    },
}

impl AttemptLoad {
    fn direct(guard: SlotLoadGuard) -> Self {
        Self::Direct { _guard: guard }
    }

    fn selected(selection: Selection<'_>) -> Self {
        let (guard, reports) = selection.start();
        Self::Selected {
            _guard: guard,
            reports,
        }
    }

    /// Labels for the endpoint of an observed xDS call.
    pub(crate) fn place(&self) -> Option<Arc<crate::metrics::Place>> {
        match self {
            #[cfg(feature = "xds")]
            Self::Selected { reports, .. } => reports.place.clone(),
            _ => None,
        }
    }

    pub(crate) fn release(self) -> CallReports {
        match self {
            Self::Selected { reports, .. } => reports,
            Self::None | Self::Direct { .. } => CallReports::default(),
        }
    }

    /// The end of a call from the tonic bridge, which has raw trailers.
    #[cfg(feature = "tonic")]
    pub(crate) fn note_status(&mut self, code: Code, trailers: Option<&http::HeaderMap>) {
        if let Self::Selected { reports, .. } = self {
            let trailers = trailers
                .filter(|_| reports.wants_metrics())
                .map(Metadata::from_headers)
                .unwrap_or_default();
            let report = reports.finish(code, &trailers);
            // See `finish` for why this does not wait.
            let _sample = super::call::poll_now(std::pin::pin!(report));
        }
    }

    /// Observe terminal headers before response interceptors edit metadata.
    /// A response with a body transfers the guard to its wire reader.
    pub(crate) fn observe_headers<T>(
        &mut self,
        result: &Result<crate::Response<Streaming<T>>, Status>,
    ) {
        match result {
            Ok(response) if response.get_ref().ended_in_headers() => {
                self.finish(Ok(response.metadata()));
            }
            Err(status) => self.finish(Err(status)),
            Ok(_) => {}
        }
    }

    /// The first terminal read wins, including when trailers() follows an
    /// error. Local timeouts, codecs, forwarded input errors and dropped
    /// calls provide no evidence about the selected backend.
    pub(crate) fn finish(&mut self, result: Result<&Metadata, &Status>) {
        let Self::Selected { mut reports, .. } = std::mem::take(self) else {
            return;
        };
        let (code, trailers) = match result {
            Ok(trailers) => (Code::Ok, trailers),
            Err(status)
                if status.is_peer_or_transport_error() && !status.is_transparent_retryable() =>
            {
                (status.code(), status.metadata())
            }
            Err(_) => return,
        };
        // ORCA is advisory. A synchronous stream poll must never wait
        // for the picker or spawn a task to queue stale observations.
        let report = reports.finish(code, trailers);
        let _sample = super::call::poll_now(std::pin::pin!(report));
    }
}

/// A sender taken from a pool slot, plus the generation so a raced `GOAWAY`
/// can discard this slot instead of writing into a reconnect that already
/// landed.
pub(crate) struct LiveConn {
    pub(crate) send: backend::SendRequest,
    pub(crate) load: AttemptLoad,
    pub(crate) lease: Option<crate::keepalive::Lease>,
    /// Clone of the slot's driver-stop sender. Held on a received
    /// [`Streaming`] so dropping the last [`Channel`] does not stop the
    /// connection under an in-flight stream.
    pub(crate) driver: Option<watch::Sender<bool>>,
    /// Channelz socket serving this connection, for stream/message counters.
    /// Most records resolve the ID when written. Hedged attempts can retain
    /// an entry at start so their terminal count survives unregistration.
    pub(crate) channelz_socket: Option<crate::channelz::SocketId>,
    pub(crate) route: ConnectionRoute,
}

type SlotTable<K> = Mutex<HashMap<K, Arc<Mutex<ConnSlot>>>>;

// The public snapshot is nonblocking. Keep the optimistic answer for
// a contended lock regardless of how the pool selects a transport.
fn slot_connected(slot: &Mutex<ConnSlot>) -> bool {
    slot.try_lock().map_or(true, |slot| slot.send.is_some())
}

fn table_connected<K>(table: &SlotTable<K>) -> bool {
    table.try_lock().map_or(true, |slots| {
        slots.values().any(|slot| slot_connected(slot))
    })
}

/// One subchannel per resolved address, grown and shrunk with the
/// resolver list. Entries are never reindexed, so an in-flight
/// [`LiveConn`] keeps its address identity across churn.
pub(crate) struct RrTable {
    conns: SlotTable<ResolvedAddress>,
}

/// Encoded once per health-enabled service config and shared by subchannels.
type HealthDirective = Arc<crate::wire::SegFrame>;

impl RrTable {
    fn new() -> Self {
        Self {
            conns: Mutex::new(HashMap::new()),
        }
    }
}

/// Backoff between wait-for-ready handshake attempts, in milliseconds.
/// Caps at the last entry; see [`ChannelInner::acquire`].
const WAIT_FOR_READY_BACKOFF_MS: &[u64] = &[20, 40, 80, 160, 320, 640, 1000];

/// The public configuration stays copyable. Only channels with keepalive
/// enabled share a learned interval across their pool and future dials.
#[derive(Clone)]
pub(crate) struct DialConfig {
    base: ChannelConfig,
    interval: Option<crate::keepalive::ClientInterval>,
    /// What metrics call the connection.
    pub(crate) subchannel: Option<crate::metrics::Subchannel>,
}

impl DialConfig {
    pub(crate) fn named(base: ChannelConfig, target: &str, secure: bool) -> Self {
        Self::scoped(base, crate::metrics::Scope::new(target, secure))
    }

    fn scoped(base: ChannelConfig, scope: Arc<crate::metrics::Scope>) -> Self {
        Self {
            subchannel: Some(crate::metrics::Subchannel::new(scope)),
            ..Self::from(base)
        }
    }
}

impl From<ChannelConfig> for DialConfig {
    fn from(base: ChannelConfig) -> Self {
        Self {
            base,
            interval: base
                .keep_alive_ping_interval()
                .map(crate::keepalive::ClientInterval::new),
            subchannel: None,
        }
    }
}

pub(crate) struct ChannelInner {
    /// Held across upload retries, independently of ordinary HTTP/2 send permits.
    pub(super) upload_replay: std::sync::OnceLock<ByteBudgetTracker>,
    pub(crate) executor: crate::executor::TaskExecutor,
    pub(crate) slots: Vec<Mutex<ConnSlot>>,
    pub(crate) loads: Vec<Arc<SlotLoad>>,
    pub(crate) next: AtomicUsize,
    /// Set if a direct channel may open more connections than its slots.
    scale: Option<Arc<scale::Scale>>,
    /// Connections per backend from the resolver's service config, or 0.
    connections: Arc<AtomicUsize>,
    pub(crate) authority: Authority,
    pub(crate) endpoint: Endpoint,
    /// Dropping the channel aborts both the resolver and picker driver.
    resolver: Option<ResolverHandle>,
    pub(crate) tls: Option<ClientTls>,
    /// Settings used to dial. Per-clone overlays on [`Channel`] (timeout,
    /// wait-for-ready, send_compressed, gzip_compression_level, message sizes,
    /// stream_buffer, max_send_buffer_size, https_scheme, origin) do not change
    /// how a dead slot is redialed.
    pub(crate) dial: DialConfig,
    /// Channelz channel registration; dropping the last [`Channel`]
    /// unregisters the channel (and its direct sockets).
    pub(crate) channelz: crate::channelz::ChannelHandle,
}

/// Where a handshake should connect. TCP is `host:port`; Unix is a filesystem
/// path. HTTP/2 `:authority` for a Unix socket is `localhost`. [`Self::Once`]
/// is an already-connected stream that cannot be redialed.
#[derive(Clone)]
pub(crate) enum Endpoint {
    Tcp(String),
    #[cfg(unix)]
    Unix(PathBuf),
    /// Dials through a connector the application supplied.
    Custom {
        display: String,
        connect: Connector,
    },
    Once,
    /// Resolver-managed target. `display` is the original target URI
    /// (never a resolved IP); `current` is the latest snapshot. Each
    /// dial borrows the current `Arc` without awaiting. During opt-in
    /// DNS startup recovery the picker can be absent until a refresh.
    Resolved {
        display: String,
        current: watch::Receiver<Arc<Resolution>>,
        /// Published only after a new policy has its initial address list.
        picker: resolved::PickerWatch,
    },
    /// Full-URI identities, separate from public resolver address identity.
    Balanced(Arc<balanced::Balanced>),
    /// Every RPC moves to a cluster's channel before it needs a connection.
    #[cfg(feature = "xds")]
    Xds(Arc<crate::xds::Router>),
}

/// Open one application-supplied connection and run the HTTP/2 handshake.
type Connector = Arc<
    dyn Fn(
            DialConfig,
            crate::executor::TaskExecutor,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Dialed, Status>> + Send>>
        + Send
        + Sync,
>;

impl Endpoint {
    /// Dial through `connect`. With `tls`, secure the stream that it returns.
    pub(crate) fn custom<IO, E, F, Fut>(display: String, tls: Option<ClientTls>, connect: F) -> Self
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<IO, E>> + Send + 'static,
    {
        let label = display.clone();
        let connect: Connector = Arc::new(move |config, executor| {
            let begun = tokio::time::Instant::now();
            let io = connect();
            let label = label.clone();
            let tls = tls.clone();
            Box::pin(async move {
                let io = match io.await {
                    Ok(io) => io,
                    Err(e) => {
                        return Err(match e.into().downcast::<Status>() {
                            Ok(status) => *status,
                            Err(e) => Status::unavailable(format!("connect {label}: {e}"))
                                .with_boxed_cause(e),
                        });
                    }
                };
                match tls {
                    None => finish_h2_with_executor(&config, io, &executor).await,
                    Some(tls) => {
                        let limit = config.base.handshake_timeout();
                        let io = tls.connect_io_reported(io, begun, limit).await?;
                        finish_h2_with_executor(&config, io, &executor).await
                    }
                }
            })
        });
        Self::Custom { display, connect }
    }

    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Tcp(host) => host.clone(),
            #[cfg(unix)]
            Self::Unix(path) => path.display().to_string(),
            Self::Custom { display, .. } => display.clone(),
            Self::Once => "once".to_owned(),
            Self::Resolved { display, .. } => display.clone(),
            Self::Balanced(state) => state.display.to_owned(),
            #[cfg(feature = "xds")]
            Self::Xds(_) => "xds".to_owned(),
        }
    }

    pub(crate) fn can_redial(&self) -> bool {
        !matches!(self, Self::Once)
    }
}

/// Register a channelz channel named for its endpoint.
pub(crate) fn register_channel_for(endpoint: &Endpoint) -> crate::channelz::ChannelHandle {
    let target = endpoint.describe();
    crate::channelz::Registry::global_shared().register_channel(target.clone(), target)
}

pub(crate) async fn connect_inner(
    target: Target,
    config: ChannelConfig,
    tls: Option<ClientTls>,
) -> Result<Channel, Status> {
    let executor = crate::executor::TaskExecutor::default();
    connect_direct(target.dial(tls)?, config, executor).await
}

pub(crate) async fn connect_direct(
    dial: Dial,
    config: ChannelConfig,
    executor: crate::executor::TaskExecutor,
) -> Result<Channel, Status> {
    let Dial {
        endpoint,
        authority,
        tls,
    } = dial;
    let n = config.connection_count();
    let config = DialConfig::named(config, &endpoint.describe(), tls.is_some());
    let mut sends = Vec::with_capacity(n);
    for _ in 0..n {
        sends.push(handshake_with_executor(&endpoint, &config, tls.as_ref(), &executor).await?);
    }
    let channelz = register_channel_for(&endpoint);
    let channel_id = channelz.id();
    let secure = tls.is_some();
    Ok(finish_channel_with_executor(
        endpoint,
        authority,
        config,
        tls,
        live_slots(sends, channel_id, secure),
        None,
        SharedServiceConfig::default(),
        channelz,
        executor,
    ))
}

pub(crate) fn connect_lazy_inner(
    target: Target,
    config: ChannelConfig,
    tls: Option<ClientTls>,
) -> Result<Channel, Status> {
    let executor = crate::executor::TaskExecutor::default();
    Ok(connect_direct_lazy(target.dial(tls)?, config, executor))
}

pub(crate) fn connect_direct_lazy(
    dial: Dial,
    config: ChannelConfig,
    executor: crate::executor::TaskExecutor,
) -> Channel {
    let channelz = register_channel_for(&dial.endpoint);
    let named = DialConfig::named(config, &dial.endpoint.describe(), dial.tls.is_some());
    finish_channel_with_executor(
        dial.endpoint,
        dial.authority,
        named,
        dial.tls,
        empty_slots(config.connection_count()),
        None,
        SharedServiceConfig::default(),
        channelz,
        executor,
    )
}

fn connect_per_core_inner(
    target: Target,
    config: ChannelConfig,
    tls: Option<ClientTls>,
    cores: usize,
) -> Result<Vec<Channel>, Status> {
    if cores == 0 {
        return Err(Status::invalid_argument(
            "per-core connect needs at least one core",
        ));
    }
    let mut channels = Vec::with_capacity(cores);
    for _ in 0..cores {
        channels.push(connect_lazy_inner(target.clone(), config, tls.clone())?);
    }
    Ok(channels)
}

// Per-core constructors live with the pool rather than on `Channel`'s home
// module: each channel owns an independent pool, and this is where pools
// are built.
impl Channel {
    /// Connect one lazy channel per core, each with an independent pool.
    ///
    /// Drive `channels[i]` from core `i`'s thread and no pool mutex is ever
    /// contended cross-core. Channels dial on first use, on whatever
    /// runtime drives them, so construct (or first call) each channel from
    /// its own core's runtime to keep dials and connection drivers local
    /// too. Applies to every call shape.
    ///
    /// Returns `invalid_argument` when `cores` is zero.
    pub fn connect_per_core(
        target: impl Into<Target>,
        cores: usize,
    ) -> Result<Vec<Channel>, Status> {
        Self::connect_per_core_with(target, ChannelConfig::default(), cores)
    }

    /// [`Self::connect_per_core`] with `config`. Applies to every call shape.
    pub fn connect_per_core_with(
        target: impl Into<Target>,
        config: ChannelConfig,
        cores: usize,
    ) -> Result<Vec<Channel>, Status> {
        connect_per_core_inner(target.into(), config, None, cores)
    }

    /// [`Self::connect_per_core`] over TLS. Applies to every call shape.
    pub fn connect_tls_per_core(
        target: impl Into<Target>,
        cores: usize,
        tls: ClientTls,
    ) -> Result<Vec<Channel>, Status> {
        Self::connect_tls_per_core_with(target, ChannelConfig::default(), cores, tls)
    }

    /// [`Self::connect_tls_per_core`] with `config`. Applies to every call
    /// shape.
    pub fn connect_tls_per_core_with(
        target: impl Into<Target>,
        config: ChannelConfig,
        cores: usize,
        tls: ClientTls,
    ) -> Result<Vec<Channel>, Status> {
        connect_per_core_inner(target.into(), config, Some(tls), cores)
    }
}

#[cfg(unix)]
pub(crate) async fn connect_unix_inner(
    path: &Path,
    config: ChannelConfig,
) -> Result<Channel, Status> {
    let endpoint = Endpoint::Unix(path.to_owned());
    let n = config.connection_count();
    let config = DialConfig::named(config, &endpoint.describe(), false);
    let mut sends = Vec::with_capacity(n);
    for _ in 0..n {
        sends.push(handshake(&endpoint, &config, None).await?);
    }
    let channelz = register_channel_for(&endpoint);
    let channel_id = channelz.id();
    Ok(finish_channel(
        endpoint,
        unix_authority(),
        config,
        None,
        live_slots(sends, channel_id, false),
        None,
        SharedServiceConfig::default(),
        channelz,
    ))
}

/// Resolve `uri` once, then serve dials from the live snapshot.
/// Fails fast when the target is malformed, the scheme is unknown, or
/// the initial lookup is empty or fails. Slots stay lazy: each dial
/// borrows the current snapshot without awaiting.
pub(crate) async fn connect_uri_inner(
    uri: &str,
    config: ChannelConfig,
    tls: Option<ClientTls>,
    resolver: ResolverConfig,
) -> Result<Channel, Status> {
    let tls = tls.map(|tls| tls.for_target(uri));
    #[cfg(feature = "xds")]
    if let Some(target) = crate::xds::Target::parse(uri) {
        return connect_xds(uri, target?, config, tls, resolver).await;
    }
    let target = parse_target(uri, &resolver)?;
    if tls.is_some() && matches!(target.scheme.as_str(), "unix" | "unix-abstract") {
        return Err(Status::invalid_argument(
            "TLS over a Unix socket is not supported",
        ));
    }
    let built = resolver_for(&target, &resolver).await?;
    if built.initial.is_empty() {
        return Err(Status::unavailable(format!(
            "resolve {uri}: no addresses in initial snapshot"
        )));
    }
    let authority = match target.scheme.as_str() {
        "unix" | "unix-abstract" => unix_authority(),
        _ => {
            let name = resolver.factory_for(&target.scheme);
            let name = name.map_or_else(|| target.authority(), |f| f.authority(&target));
            Target::from(name).parse()?
        }
    };
    let channelz = crate::channelz::Registry::global_shared().register_channel(uri, uri);
    let shared = SharedServiceConfig::default();
    let scope = crate::metrics::Scope::new(uri, tls.is_some());
    let recovery = resolver
        .service_config_fallback
        .filter(|fallback| !fallback.dns_only || target.scheme == "dns");
    let (picker, handle) = resolved::start(
        built,
        shared.clone(),
        channelz.id(),
        config.age_grace(),
        recovery,
        &scope,
    )
    .await?;
    let endpoint = Endpoint::Resolved {
        display: uri.to_owned(),
        current: handle.watch.clone(),
        picker,
    };
    Ok(finish_channel(
        endpoint,
        authority,
        DialConfig::scoped(config, scope),
        tls,
        Vec::new(),
        Some(handle),
        shared,
        channelz,
    ))
}

#[cfg(feature = "xds")]
async fn connect_xds(
    uri: &str,
    target: crate::xds::Target,
    config: ChannelConfig,
    tls: Option<ClientTls>,
    resolver: ResolverConfig,
) -> Result<Channel, Status> {
    let authority: Authority = Target::from(target.authority().to_owned()).parse()?;
    let router =
        crate::xds::Router::start(target, authority.clone(), config, tls.clone(), resolver).await?;
    let channelz = crate::channelz::Registry::global_shared().register_channel(uri, uri);
    Ok(finish_channel(
        Endpoint::Xds(router),
        authority,
        config.into(),
        tls,
        Vec::new(),
        None,
        SharedServiceConfig::default(),
        channelz,
    ))
}

/// The channel behind one xDS cluster. `updates` carries its endpoints and
/// load balancing policy. A cluster whose channel cannot be built gets one
/// that never connects, and the reason.
#[cfg(feature = "xds")]
pub(crate) async fn connect_xds_cluster(
    name: &str,
    scope: Arc<crate::metrics::Scope>,
    authority: Authority,
    config: ChannelConfig,
    tls: Option<ClientTls>,
    initial: Arc<Resolution>,
    updates: watch::Receiver<Arc<Resolution>>,
) -> (Channel, Option<Status>) {
    let display = format!("xds cluster {name}");
    let channelz = crate::channelz::Registry::global_shared().register_channel(&display, &display);
    let shared = SharedServiceConfig::default();
    let started = resolved::start(
        crate::resolver::BuiltResolver::fed(initial, updates),
        shared.clone(),
        channelz.id(),
        config.age_grace(),
        None,
        &scope,
    )
    .await;
    let (endpoint, handle, broken) = match started {
        Ok((picker, handle)) => (
            Endpoint::Resolved {
                display,
                current: handle.watch.clone(),
                picker,
            },
            Some(handle),
            None,
        ),
        Err(status) => (Endpoint::Once, None, Some(status)),
    };
    let channel = finish_channel(
        endpoint,
        authority,
        DialConfig::scoped(config, scope),
        tls,
        Vec::new(),
        handle,
        shared,
        channelz,
    );
    (channel, broken)
}

#[allow(
    clippy::too_many_arguments,
    reason = "channel assembly: endpoint, authority, config, tls, slots, resolver, service config, channelz"
)]
pub(crate) fn finish_channel(
    endpoint: Endpoint,
    authority: Authority,
    config: DialConfig,
    tls: Option<ClientTls>,
    slots: Vec<Mutex<ConnSlot>>,
    resolver: Option<ResolverHandle>,
    service_config: SharedServiceConfig,
    channelz: crate::channelz::ChannelHandle,
) -> Channel {
    finish_channel_with_executor(
        endpoint,
        authority,
        config,
        tls,
        slots,
        resolver,
        service_config,
        channelz,
        crate::executor::TaskExecutor::default(),
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "channel assembly plus the connection-driver executor"
)]
pub(crate) fn finish_channel_with_executor(
    endpoint: Endpoint,
    authority: Authority,
    dial: DialConfig,
    tls: Option<ClientTls>,
    slots: Vec<Mutex<ConnSlot>>,
    resolver: Option<ResolverHandle>,
    service_config: SharedServiceConfig,
    channelz: crate::channelz::ChannelHandle,
    executor: crate::executor::TaskExecutor,
) -> Channel {
    let config = dial.base;
    let https = tls.is_some();
    let loads = (0..slots.len())
        .map(|_| Arc::new(SlotLoad::new()))
        .collect();
    let scale =
        (!slots.is_empty() && config.connections_per_subchannel() > slots.len()).then(Arc::default);
    let inner = Arc::new(ChannelInner {
        scale,
        connections: service_config.connections(),
        upload_replay: std::sync::OnceLock::new(),
        executor,
        slots,
        loads,
        next: AtomicUsize::new(0),
        authority: authority.clone(),
        endpoint,
        resolver,
        tls,
        dial,
        channelz,
    });
    if config.connection_idle().is_some() || config.connection_age().is_some() {
        // The new channel has not escaped, so these locks are uncontended.
        for (index, entry) in inner.slots.iter().enumerate() {
            if let Ok(mut slot) = entry.try_lock() {
                timers::arm(&mut slot, config, || {
                    timers::Owner::Direct(Arc::downgrade(&inner), index)
                });
            }
        }
    }
    Channel {
        inner,
        local: Arc::new(super::channel::ChannelLocal {
            config: Arc::new(config),
            interceptors: Arc::from([]),
            response_interceptors: Arc::from([]),
            credentials: Arc::from([]),
            rpc_slots: rpc_slots_from(config),
            byte_budget: ByteBudgetTracker::default(),
            user_agent: crate::wire::PBRS_GRPC_UA,
            https,
            origin: None,
            authority,
            authority_override: false,
            observer: None,
            service_config,
            retry_stats: Arc::new(RetryStatsRecorder::new()),
            binlog: None,
            #[cfg(feature = "xds")]
            xds: None,
        }),
    }
}

pub(crate) fn rpc_slots_from(config: ChannelConfig) -> Option<Arc<Semaphore>> {
    config
        .concurrent_rpc_limit()
        .map(|n| Arc::new(Semaphore::new(n)))
}

pub(crate) fn live_slots(
    dialed: Vec<Dialed>,
    channel: crate::channelz::ChannelId,
    tls: bool,
) -> Vec<Mutex<ConnSlot>> {
    dialed
        .into_iter()
        .map(|d| {
            // Channelz: eagerly dialed connections register their
            // sockets here (the grab path reuses them and never runs
            // `note_dial_ok`). Direct slots hang under the channel.
            let security = if tls {
                crate::channelz::SocketSecurity::Tls {
                    local_certificate: Vec::new(),
                    remote_certificate: Vec::new(),
                }
            } else {
                crate::channelz::SocketSecurity::None
            };
            let global = crate::channelz::Registry::global();
            global.set_channel_state(channel, crate::channelz::Connectivity::Ready);
            let guard = crate::channelz::Registry::global_shared().register_socket(
                crate::channelz::SocketParent::Channel(channel),
                d.local_addr,
                d.peer_addr,
                None,
                security,
                false,
            );
            Mutex::new(ConnSlot {
                send: Some(d.send),
                stop: Some(d.stop),
                busy: d.busy,
                channelz_socket: Some(guard),
                ..ConnSlot::default()
            })
        })
        .collect()
}

pub(crate) fn empty_slots(n: usize) -> Vec<Mutex<ConnSlot>> {
    (0..n).map(|_| empty_slot()).collect()
}

fn empty_slot() -> Mutex<ConnSlot> {
    Mutex::new(ConnSlot::default())
}

#[cfg(unix)]
pub(crate) fn unix_authority() -> Authority {
    Authority::from_static("localhost")
}

impl ChannelInner {
    /// Labels for an observed call that reaches no endpoint.
    pub(crate) fn default_place(&self) -> Option<Arc<crate::metrics::Place>> {
        let subchannel = self
            .dial
            .subchannel
            .as_ref()
            .filter(|_| cfg!(feature = "xds"));
        subchannel.map(|subchannel| subchannel.scope().place(None))
    }

    pub(super) fn connected(&self) -> bool {
        match &self.endpoint {
            Endpoint::Resolved { picker, .. } => {
                picker.borrow().as_ref().is_some_and(|p| p.connected())
            }
            Endpoint::Balanced(state) => state.connected(),
            #[cfg(feature = "xds")]
            Endpoint::Xds(router) => router.connected(),
            _ => self.slots.iter().any(slot_connected),
        }
    }

    pub(crate) fn pick(&self) -> Result<usize, Status> {
        let n = self.slots.len();
        if n == 0 {
            return Err(Status::unavailable("empty connection pool"));
        }
        if n == 1 {
            return Ok(0);
        }
        let start = self.next.fetch_add(1, Ordering::Relaxed) % n;
        let mut best = None;
        let mut best_load = usize::MAX;
        let mut fallback = start;
        let mut fallback_load = usize::MAX;
        for offset in 0..n {
            let idx = (start + offset) % n;
            let Some(load) = self.loads.get(idx) else {
                continue;
            };
            let (in_flight, max_streams) = load.snapshot();
            if in_flight < fallback_load {
                fallback = idx;
                fallback_load = in_flight;
            }
            if in_flight < max_streams && in_flight < best_load {
                best = Some(idx);
                best_load = in_flight;
            }
        }
        Ok(best.unwrap_or(fallback))
    }

    pub(crate) fn slot(&self, i: usize) -> Result<&Mutex<ConnSlot>, Status> {
        self.slots
            .get(i)
            .ok_or_else(|| Status::unavailable("empty connection pool"))
    }

    /// A live direct connection that can open a stream, without the acquire
    /// state machine. `None` means the caller should poll [`Self::acquire`].
    pub(crate) fn try_warm(&self) -> Option<LiveConn> {
        if matches!(
            &self.endpoint,
            Endpoint::Resolved { .. } | Endpoint::Balanced(_)
        ) || self.scale.is_some()
        {
            return None;
        }
        let i = self.pick().ok()?;
        let load = self.loads.get(i)?;
        let (mut handle, lease, r#gen, driver, channelz_socket) = {
            let slot_mutex = self.slot(i).ok()?;
            let slot = slot_mutex.try_lock().ok()?;
            let handle = slot.send.clone()?;
            let lease = slot.busy.as_ref().map(crate::keepalive::Busy::start);
            (
                handle,
                lease,
                slot.r#gen,
                slot.stop.clone(),
                socket_id_of(&slot),
            )
        };
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        if let std::task::Poll::Ready(Ok(())) = handle.poll_ready(&mut cx) {
            // One slot: `pick` returns it without the cap. The multi-slot
            // path still publishes the peer's max concurrent streams.
            let load = AttemptLoad::direct(if self.slots.len() == 1 {
                load.start_inflight()
            } else {
                load.start(handle.current_max_send_streams())
            });
            return Some(LiveConn {
                send: handle,
                load,
                lease,
                driver,
                channelz_socket,
                route: ConnectionRoute::Direct {
                    index: i,
                    generation: r#gen,
                },
            });
        }
        None
    }

    /// Clone a live sender for this slot, redialing only when `ready` reports
    /// the connection is gone or the slot has never been dialed. `ready`
    /// waiting on stream capacity is not treated as death: that wait happens
    /// without holding the slot lock. Handshake and wait-for-ready backoff
    /// also run without the lock, so a down peer cannot stall other RPCs on
    /// the same slot. A `GOAWAY` that races after `ready` is handled by
    /// discarding that generation and retrying once on unary and
    /// server-streaming.
    pub(crate) async fn acquire(
        self: &Arc<Self>,
        wait_for_ready: bool,
        observer: Option<&dyn LifecycleObserver>,
        health: Option<Arc<crate::service_config::ServiceConfigState>>,
        metadata: Option<RequestMetadata<'_>>,
    ) -> Result<LiveConn, Status> {
        // Reject a local configuration error before claiming a connection.
        // Clearing a pending Watch would let other waiters see a healthy peer.
        let health = match (&self.endpoint, health) {
            (Endpoint::Balanced(_) | Endpoint::Resolved { .. }, Some(state)) => {
                Some(watches::health_frame(self, &state)?)
            }
            _ => None,
        };
        if let Endpoint::Balanced(state) = &self.endpoint {
            return balanced::acquire(self, state, wait_for_ready, observer, health).await;
        }
        if let Endpoint::Resolved {
            picker, display, ..
        } = &self.endpoint
        {
            return resolved::acquire(
                self,
                picker,
                display,
                wait_for_ready,
                observer,
                health,
                metadata,
            )
            .await;
        }
        let i = if self.scale.is_some() {
            match self.place(scale::Site::Direct).await {
                Ok(conn) => return Ok(conn),
                Err(slot) => slot,
            }
        } else {
            self.pick()?
        };
        let load = self
            .loads
            .get(i)
            .cloned()
            .ok_or_else(|| Status::unavailable("empty connection pool"))?;
        let mut attempt = 0usize;
        loop {
            let (handle, lease, r#gen, driver, channelz_socket) = {
                let slot_mutex = self.slot(i)?;
                // A warm call finds the slot free. `try_lock` clones the sender
                // without polling the async semaphore; a held lock still waits.
                if let Ok(slot) = slot_mutex.try_lock() {
                    let lease = slot.busy.as_ref().map(crate::keepalive::Busy::start);
                    (
                        slot.send.clone(),
                        lease,
                        slot.r#gen,
                        slot.stop.clone(),
                        socket_id_of(&slot),
                    )
                } else {
                    let slot = slot_mutex.lock().await;
                    let lease = slot.busy.as_ref().map(crate::keepalive::Busy::start);
                    (
                        slot.send.clone(),
                        lease,
                        slot.r#gen,
                        slot.stop.clone(),
                        socket_id_of(&slot),
                    )
                }
            };
            if let Some(handle) = handle {
                if let Ok(ready) = handle.ready().await {
                    let load = AttemptLoad::direct(load.start(ready.current_max_send_streams()));
                    return Ok(LiveConn {
                        send: ready,
                        load,
                        lease,
                        driver,
                        channelz_socket,
                        route: ConnectionRoute::Direct {
                            index: i,
                            generation: r#gen,
                        },
                    });
                }
            }
            drop(lease);
            // Dial and backoff live in a separate future. A warm pool hit
            // must not copy that state machine on every RPC.
            match drive_direct_redial(self, i, &load, r#gen, attempt, wait_for_ready, observer)
                .await
            {
                DirectRedial::Ready(conn) => return Ok(conn),
                DirectRedial::Retry { attempt: next } => {
                    attempt = next;
                    if self.scale.is_some() {
                        if let Ok(conn) = self.place(scale::Site::Direct).await {
                            return Ok(conn);
                        }
                    }
                }
                DirectRedial::Failed(status) => return Err(status),
            }
        }
    }

    /// Acquire through pick_first: one sticky slot whose address tracks
    /// the policy. A live connection to the picked address is reused;
    /// otherwise the address is dialed and stored, displacing a
    /// different address with a graceful handoff (in-flight streams on
    /// the old connection finish within the age grace; they are never
    /// migrated). Raced against the RPC deadline by the caller, like
    /// [`Self::acquire`].
    async fn acquire_sticky(
        self: &Arc<Self>,
        picker: &ResolverPicker,
        policy: &PickFirst,
        sticky: &Arc<Mutex<ConnSlot>>,
        call: resolved::Call<'_>,
    ) -> Result<LiveConn, Status> {
        let resolved::Call {
            display,
            wait_for_ready,
            observer,
            health,
            ..
        } = call;
        let mut updates = policy.watch();
        let mut attempt = 0usize;
        loop {
            let addr = match policy.pick().await {
                Pick::Use(addr) => addr,
                Pick::Wait => {
                    if !wait_for_ready {
                        return Err(Status::unavailable(format!(
                            "resolve {display}: no ready address"
                        )));
                    }
                    updates.changed().await.ok();
                    continue;
                }
                Pick::Fail(status) => {
                    if !wait_for_ready {
                        return Err(status);
                    }
                    // Backoff expiry bumps nothing, so re-poll as well
                    // as watching for policy movement.
                    tokio::select! {
                        _ = updates.changed() => {}
                        () = tokio::time::sleep(Duration::from_millis(20)) => {}
                    }
                    continue;
                }
            };
            let (handle, (scaled, lease), r#gen, driver, slot_addr, channelz_socket) = {
                let slot = sticky.lock().await;
                (
                    slot.send.clone(),
                    slot.start(self),
                    slot.r#gen,
                    slot.stop.clone(),
                    slot.address.clone(),
                    socket_id_of(&slot),
                )
            };
            if slot_addr.as_ref() == Some(&addr) {
                if let Some(handle) = handle {
                    if let Ok(ready) = handle.ready().await {
                        if reuse_health_ok(self, picker, sticky, &addr, &ready, &driver, health)
                            .await
                        {
                            if scaled {
                                match self
                                    .place(scale::Site::resolved(
                                        sticky, r#gen, picker, &addr, display,
                                    ))
                                    .await
                                {
                                    Ok(conn) => return Ok(conn),
                                    Err(_) => continue,
                                }
                            }
                            return Ok(LiveConn {
                                send: ready,
                                load: AttemptLoad::None,
                                lease,
                                driver,
                                channelz_socket,
                                route: ConnectionRoute::Resolved {
                                    entry: Arc::downgrade(sticky),
                                    generation: r#gen,
                                },
                            });
                        }
                        continue;
                    }
                }
                if scaled && scale::promote(self, sticky, r#gen, Some(&picker.policy)).await {
                    continue;
                }
            }
            drop(lease);
            let dial_start = tokio::time::Instant::now();
            drop(updates.borrow_and_update());
            let plan = policy.race_plan().await;
            if plan.is_empty() {
                // The picked address went unhealthy or pending between
                // pick and plan: re-pick instead of racing nothing.
                continue;
            }
            let tried = plan.len();
            let primaries = plan.clone();
            let plan = picker.with_alternates(plan).await;
            let Some(dials) = Dials::current(&mut *sticky.lock().await, r#gen) else {
                continue;
            };
            let dial = async {
                self.note_channel_dial_start();
                dial_racing(display, plan, &self.dial, self.tls.as_ref()).await
            };
            let Some((result, _place)) = dials.run(self.dial.base.handshake_timeout(), dial).await
            else {
                continue;
            };
            // Resolution refreshes hold this slot while updating the policy.
            // A delayed race may have used an obsolete address list.
            let mut slot = sticky.lock().await;
            if slot.r#gen != r#gen || updates.has_changed().unwrap_or(true) {
                if let Ok((_, dialed)) = result {
                    dialed.stop.send(true).ok();
                }
                continue;
            }
            match result {
                Ok((winner, dialed)) => {
                    let Some(addr) = picker.primary_of(&primaries, &winner).await else {
                        dialed.stop.send(true).ok();
                        continue;
                    };
                    slot.clear_health(&picker.policy).await;
                    policy.note_success(&addr).await;
                    let dial_local = dialed.local_addr.clone();
                    let (send, displaced) = if slot.address.as_ref() != Some(&addr) {
                        slot.address = Some(addr.clone());
                        if let Some(scale) = slot.scale.take() {
                            scale.close(self.dial.base.age_grace()).await;
                        }
                        replace_for_handoff(&mut slot, dialed)
                    } else {
                        (store_dialed(&mut slot, dialed), None)
                    };
                    slot.alternate = (winner != addr).then(|| winner.clone());
                    // LB slots always track busyness: handoff drains
                    // wait on it even without idle/age configured.
                    slot.busy.get_or_insert_with(crate::keepalive::Busy::new);
                    let (scaled, lease) = slot.start(self);
                    let driver = slot.stop.clone();
                    let generation = slot.r#gen;
                    let channelz_socket = Some(self.note_dial_ok(
                        &mut slot,
                        None,
                        Some(crate::channelz::EndpointAddr::from(&winner)),
                        dial_local,
                        self.tls.is_some(),
                    ));
                    timers::arm(&mut slot, self.dial.base, || {
                        timers::Owner::Entry(Arc::downgrade(sticky))
                    });
                    drop(slot);
                    report_reconnect(observer, display, r#gen, attempt, dial_start, None);
                    if let Some(old) = displaced {
                        spawn_handoff_drain(old, self.dial.base.age_grace());
                    }
                    if !reuse_health_ok(self, picker, sticky, &addr, &send, &driver, health).await {
                        // Unhealthy (failover already advanced) or
                        // died while waiting: re-pick.
                        continue;
                    }
                    if scaled {
                        match self
                            .place(scale::Site::resolved(
                                sticky, generation, picker, &addr, display,
                            ))
                            .await
                        {
                            Ok(conn) => return Ok(conn),
                            Err(_) => continue,
                        }
                    }
                    return Ok(LiveConn {
                        send,
                        load: AttemptLoad::None,
                        lease,
                        driver,
                        channelz_socket,
                        route: ConnectionRoute::Resolved {
                            entry: Arc::downgrade(sticky),
                            generation,
                        },
                    });
                }
                Err(status) => {
                    policy.note_round_failed(tried, status.clone()).await;
                    self.note_dial_err(None, &status);
                    drop(slot);
                    report_reconnect(
                        observer,
                        display,
                        r#gen,
                        attempt,
                        dial_start,
                        Some(status.code()),
                    );
                    if wait_for_ready {
                        let delay_ms = WAIT_FOR_READY_BACKOFF_MS
                            .get(attempt)
                            .copied()
                            .unwrap_or(1000);
                        attempt = attempt.saturating_add(1);
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    } else {
                        return Err(status);
                    }
                }
            }
        }
    }

    /// Connect to the endpoint at `hash` on the ring, for later calls (A76).
    fn warm(self: &Arc<Self>, picker: &Arc<ResolverPicker>, hash: u64, display: &str) {
        let inner = Arc::clone(self);
        let picker = Arc::clone(picker);
        let display = display.to_owned();
        self.executor.spawn(async move {
            // The policy learns the outcome. Nothing is waiting for it.
            let call = resolved::Call::connect(&display);
            drop(inner.acquire_address(&picker, Some(hash), call).await);
        });
    }

    /// All policies except pick_first select exactly one address per dial.
    /// The generation owns the address table and any health or load watches.
    async fn acquire_address(
        self: &Arc<Self>,
        picker: &Arc<ResolverPicker>,
        hash: Option<u64>,
        call: resolved::Call<'_>,
    ) -> Result<LiveConn, Status> {
        let resolved::Call {
            display,
            wait_for_ready,
            observer,
            health,
            ..
        } = call;
        let policy = &picker.policy;
        let table = &picker.table;
        let mut updates = policy.watch();
        let mut attempt = 0usize;
        let mut redials = 0usize;
        loop {
            let mut selection = Selection::new(call.request);
            // Selection and lazy slot creation share a lock with refresh.
            // A stale pick cannot put a removed address back in the table.
            let mut conns = table.conns.lock().await;
            let pick = {
                let _scope = crate::metrics::enter(picker.scope.as_ref());
                policy.pick_tracked(hash, Some(&mut selection)).await
            };
            let addr = match pick {
                Pick::Use(addr) => addr,
                Pick::Wait => {
                    drop(conns);
                    if !wait_for_ready {
                        return Err(Status::unavailable(format!(
                            "resolve {display}: no ready address"
                        )));
                    }
                    updates.changed().await.ok();
                    continue;
                }
                Pick::Fail(status) => {
                    drop(conns);
                    if !wait_for_ready {
                        return Err(status);
                    }
                    // Backoff expiry bumps nothing, so re-poll as well
                    // as watching for policy movement.
                    tokio::select! {
                        _ = updates.changed() => {}
                        () = tokio::time::sleep(Duration::from_millis(20)) => {}
                    }
                    continue;
                }
            };
            let entry = Arc::clone(conns.entry(addr.clone()).or_insert_with(|| {
                Arc::new(Mutex::new(ConnSlot {
                    address: Some(addr.clone()),
                    ..ConnSlot::default()
                }))
            }));
            drop(conns);
            if let Some(hash) = selection.warm {
                self.warm(picker, hash.get(), display);
            }
            let (handle, (scaled, lease), r#gen, driver, channelz_socket) = {
                let slot = entry.lock().await;
                (
                    slot.send.clone(),
                    slot.start(self),
                    slot.r#gen,
                    slot.stop.clone(),
                    socket_id_of(&slot),
                )
            };
            if let Some(handle) = handle {
                if let Ok(ready) = handle.ready().await {
                    if reuse_health_ok(self, picker, &entry, &addr, &ready, &driver, health).await {
                        // OOB reports are advisory and never gate reuse.
                        spawn_oob_watch(self, &entry, &mut selection, &ready, &driver, r#gen).await;
                        if scaled {
                            match self
                                .place(scale::Site::resolved(&entry, r#gen, picker, &addr, display))
                                .await
                            {
                                Ok(mut conn) => {
                                    conn.route = call.rename(&addr, conn.route)?;
                                    conn.load = call.load(self, &addr, selection);
                                    return Ok(conn);
                                }
                                Err(_) => continue,
                            }
                        }
                        return Ok(LiveConn {
                            send: ready,
                            route: call.route(&addr, &entry, r#gen)?,
                            load: call.load(self, &addr, selection),
                            lease,
                            driver,
                            channelz_socket,
                        });
                    }
                    continue;
                }
            }
            if scaled && scale::promote(self, &entry, r#gen, Some(&picker.policy)).await {
                continue;
            }
            drop(lease);
            if policy.note_closed(&addr).await {
                continue;
            }
            let dial_start = tokio::time::Instant::now();
            let Some(dials) = Dials::current(&mut *entry.lock().await, r#gen) else {
                continue;
            };
            let plan = picker.with_alternates(vec![addr.clone()]).await;
            let dial = async {
                self.note_dial_start(&entry, &addr).await;
                dial_racing(display, plan, &self.dial, self.tls.as_ref()).await
            };
            let Some((result, _place)) = dials.run(self.dial.base.handshake_timeout(), dial).await
            else {
                continue;
            };
            // Publish in map → slot → policy order, as for health watches.
            // A reorder retains a slot. Removal or a winning redial retires it.
            let conns = table.conns.lock().await;
            let mut slot = entry.lock().await;
            if slot.r#gen != r#gen || !conns.get(&addr).is_some_and(|s| Arc::ptr_eq(s, &entry)) {
                if let Ok((_, dialed)) = result {
                    dialed.stop.send(true).ok();
                }
                continue;
            }
            match result {
                Ok((won_addr, dialed)) => {
                    let primary = std::slice::from_ref(&addr);
                    if picker.primary_of(primary, &won_addr).await.is_none() {
                        dialed.stop.send(true).ok();
                        continue;
                    }
                    let dial_local = dialed.local_addr.clone();
                    slot.clear_health(&picker.policy).await;
                    policy.note_success(&addr).await;
                    drop(conns);
                    let send = store_dialed(&mut slot, dialed);
                    slot.alternate = (won_addr != addr).then(|| won_addr.clone());
                    slot.busy.get_or_insert_with(crate::keepalive::Busy::new);
                    let (scaled, lease) = slot.start(self);
                    let driver = slot.stop.clone();
                    let generation = slot.r#gen;
                    let channelz_socket = Some(self.note_dial_ok(
                        &mut slot,
                        Some(&addr),
                        Some(crate::channelz::EndpointAddr::from(&won_addr)),
                        dial_local,
                        self.tls.is_some(),
                    ));
                    timers::arm(&mut slot, self.dial.base, || {
                        timers::Owner::Entry(Arc::downgrade(&entry))
                    });
                    drop(slot);
                    report_reconnect(observer, display, r#gen, attempt, dial_start, None);
                    if !reuse_health_ok(self, picker, &entry, &addr, &send, &driver, health).await {
                        // Unhealthy or died while waiting: schedule on.
                        continue;
                    }
                    // OOB reports are advisory and never gate dials.
                    spawn_oob_watch(self, &entry, &mut selection, &send, &driver, generation).await;
                    if scaled {
                        match self
                            .place(scale::Site::resolved(
                                &entry, generation, picker, &addr, display,
                            ))
                            .await
                        {
                            Ok(mut conn) => {
                                conn.route = call.rename(&addr, conn.route)?;
                                conn.load = call.load(self, &addr, selection);
                                return Ok(conn);
                            }
                            Err(_) => continue,
                        }
                    }
                    return Ok(LiveConn {
                        send,
                        route: call.route(&addr, &entry, generation)?,
                        load: call.load(self, &addr, selection),
                        lease,
                        driver,
                        channelz_socket,
                    });
                }
                Err(status) => {
                    policy.note_failure(&addr, status.clone()).await;
                    drop(conns);
                    self.note_dial_err(Some(&slot), &status);
                    drop(slot);
                    report_reconnect(
                        observer,
                        display,
                        r#gen,
                        attempt,
                        dial_start,
                        Some(status.code()),
                    );
                    if selection.redial && redials < MAX_REDIALS {
                        // The call can go to another endpoint just as well.
                        redials += 1;
                        call.lost();
                        continue;
                    }
                    if wait_for_ready {
                        let delay_ms = WAIT_FOR_READY_BACKOFF_MS
                            .get(attempt)
                            .copied()
                            .unwrap_or(1000);
                        attempt = attempt.saturating_add(1);
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    } else {
                        return Err(status);
                    }
                }
            }
        }
    }

    /// Channelz: a dial is starting on a per-address entry.
    /// Ensures the address subchannel, moves it to CONNECTING
    /// (deriving the channel state), and traces the attempt (A3).
    async fn note_dial_start(&self, entry: &Arc<Mutex<ConnSlot>>, addr: &ResolvedAddress) {
        self.note_subchannel_dial_start(entry, &addr_text(addr))
            .await;
    }

    async fn note_subchannel_dial_start(&self, entry: &Arc<Mutex<ConnSlot>>, target: &str) {
        let registry = crate::channelz::Registry::global_shared();
        let mut slot = entry.lock().await;
        let sub = slot
            .channelz_subchannel
            .get_or_insert_with(|| registry.register_subchannel(self.channelz.id(), target));
        let id = sub.id();
        drop(slot);
        let global = crate::channelz::Registry::global();
        global.set_subchannel_state(id, crate::channelz::Connectivity::Connecting);
        global.trace_subchannel(
            id,
            crate::channelz::TraceSeverity::Info,
            format!("Starting TCP connection to {target}"),
        );
    }

    /// Channelz: a dial is starting on a pick_first/direct slot
    /// (sockets hang directly under the channel there).
    fn note_channel_dial_start(&self) {
        let global = crate::channelz::Registry::global();
        global.set_channel_state(
            self.channelz.id(),
            crate::channelz::Connectivity::Connecting,
        );
        global.trace_channel(
            self.channelz.id(),
            crate::channelz::TraceSeverity::Info,
            "Starting TCP connection",
        );
    }

    /// Channelz: a dial succeeded. Moves the subchannel (or channel)
    /// to READY, registers the socket under it, and stores the guard
    /// in the slot (replacing any previous generation, which
    /// unregisters). Returns the new socket id for the [`LiveConn`].
    /// Call only on the winning generation: lost-race dials must not
    /// disturb the winner's registration.
    fn note_dial_ok(
        &self,
        slot: &mut ConnSlot,
        sub_addr: Option<&ResolvedAddress>,
        remote: Option<crate::channelz::EndpointAddr>,
        local: Option<crate::channelz::EndpointAddr>,
        secure: bool,
    ) -> crate::channelz::SocketId {
        let registry = crate::channelz::Registry::global_shared();
        let global = crate::channelz::Registry::global();
        let subchannel = match sub_addr {
            Some(addr) => {
                let sub = slot.channelz_subchannel.get_or_insert_with(|| {
                    registry.register_subchannel(self.channelz.id(), addr_text(addr))
                });
                Some(sub.id())
            }
            _ if matches!(self.endpoint, Endpoint::Balanced(_)) => {
                slot.channelz_subchannel.as_ref().map(|sub| sub.id())
            }
            _ => None,
        };
        let parent = match subchannel {
            Some(id) => {
                global.set_subchannel_state(id, crate::channelz::Connectivity::Ready);
                crate::channelz::SocketParent::Subchannel(id)
            }
            _ => {
                global.set_channel_state(self.channelz.id(), crate::channelz::Connectivity::Ready);
                crate::channelz::SocketParent::Channel(self.channelz.id())
            }
        };
        let guard = self.register_socket(parent, local, remote, secure);
        let id = guard.id();
        slot.channelz_socket = Some(guard);
        id
    }

    fn register_socket(
        &self,
        parent: crate::channelz::SocketParent,
        local: Option<crate::channelz::EndpointAddr>,
        remote: Option<crate::channelz::EndpointAddr>,
        secure: bool,
    ) -> crate::channelz::SocketHandle {
        let security = if secure {
            crate::channelz::SocketSecurity::Tls {
                local_certificate: Vec::new(),
                remote_certificate: Vec::new(),
            }
        } else {
            crate::channelz::SocketSecurity::None
        };
        crate::channelz::Registry::global_shared()
            .register_socket(parent, local, remote, None, security, false)
    }

    /// Channelz: a dial failed. Moves the subchannel (or channel) to
    /// TRANSIENT_FAILURE and traces the error (A3).
    fn note_dial_err(&self, slot: Option<&ConnSlot>, status: &Status) {
        if let Some(resolver) = &self.resolver {
            resolver.request_refresh();
        }
        let global = crate::channelz::Registry::global();
        let sub = slot
            .and_then(|slot| slot.channelz_subchannel.as_ref())
            .map(|sub| sub.id());
        match sub {
            Some(id) => {
                global.set_subchannel_state(id, crate::channelz::Connectivity::TransientFailure);
                global.trace_subchannel(
                    id,
                    crate::channelz::TraceSeverity::Error,
                    format!("TCP connection failed: {status}"),
                );
            }
            None => {
                global.set_channel_state(
                    self.channelz.id(),
                    crate::channelz::Connectivity::TransientFailure,
                );
                global.trace_channel(
                    self.channelz.id(),
                    crate::channelz::TraceSeverity::Error,
                    format!("TCP connection failed: {status}"),
                );
            }
        }
    }

    /// A GOAWAY can race a successful ready check. Retire only the
    /// connection used by that attempt, even if a new picker or route
    /// has connected to the same address with the same generation.
    pub(crate) async fn discard_conn(&self, route: &ConnectionRoute) {
        let old = match route {
            ConnectionRoute::Direct { index, generation } => {
                let Ok(slot) = self.slot(*index) else { return };
                discard_slot(slot, *generation).await
            }
            #[cfg(feature = "xds")]
            ConnectionRoute::Named(route) => {
                let Some(slot) = route.entry.upgrade() else {
                    return;
                };
                discard_slot(&slot, route.generation).await
            }
            ConnectionRoute::Resolved { entry, generation } => {
                let Some(slot) = entry.upgrade() else { return };
                discard_slot(&slot, *generation).await
            }
            ConnectionRoute::Balanced {
                generation,
                added: Some(entry),
                ..
            } => {
                let Some(slot) = entry.upgrade() else { return };
                discard_slot(&slot, *generation).await
            }
            ConnectionRoute::Balanced {
                route, generation, ..
            } => {
                let Endpoint::Balanced(state) = &self.endpoint else {
                    return;
                };
                state.discard(route, *generation).await
            }
        };
        self.retire(old);
    }

    /// Accepted RPCs keep their own driver senders. Dropping the pool's
    /// sender lets them finish, whereas signalling it cancels every stream.
    /// The age watcher no longer owns this generation, so start its bounded
    /// drain here for age-limited channels.
    fn retire(&self, old: Option<Displaced>) {
        if let Some(old) = old {
            if self.dial.base.connection_age().is_some() {
                spawn_handoff_drain(old, self.dial.base.age_grace());
            }
        }
    }
}

async fn discard_slot(lock: &Mutex<ConnSlot>, r#gen: u64) -> Option<Displaced> {
    let mut slot = lock.lock().await;
    if slot.r#gen != r#gen {
        return None;
    }
    retire_slot(&mut slot)
}

fn retire_slot(slot: &mut ConnSlot) -> Option<Displaced> {
    slot.send = None;
    slot.advance();
    take_displaced(slot)
}

fn report_reconnect(
    observer: Option<&dyn LifecycleObserver>,
    target: &str,
    generation: u64,
    attempt: usize,
    started: tokio::time::Instant,
    status: Option<Code>,
) {
    if let Some(observer) = observer.filter(|_| generation > 0 || attempt > 0) {
        observer.on_reconnect(&ReconnectEvent {
            target,
            attempt: u32::try_from(attempt).unwrap_or(u32::MAX).saturating_add(1),
            duration: started.elapsed(),
            status,
        });
    }
}

/// Selection and slot ownership change together. Entries stay lazy and
/// removed connections drain without holding the table lock.
async fn reconcile_rr(picker: &ResolverPicker, snapshot: &Resolution, grace: Duration) -> bool {
    let addrs = snapshot.addresses();
    let (removed, moved) = {
        let mut conns = picker.table.conns.lock().await;
        let moved = picker.apply(snapshot).await;
        let mut retained = HashMap::with_capacity(conns.len().min(addrs.len()));
        for address in addrs {
            if let Some((key, entry)) = conns.remove_entry(address) {
                if moved {
                    let mut slot = entry.lock().await;
                    // Added connections can go to any of the addresses.
                    if let Some(scale) = slot.scale.take() {
                        scale.close(grace).await;
                    }
                    if !picker.reachable(&slot).await {
                        // The endpoint stays, but not where it is connected.
                        slot.clear_health(&picker.policy).await;
                        drop(slot);
                        conns.insert(key, entry);
                        continue;
                    }
                }
                retained.insert(key, entry);
            }
        }
        (std::mem::replace(&mut *conns, retained), moved)
    };
    let repick = moved || !removed.is_empty();
    drain_entries(removed.into_values().collect(), grace).await;
    repick
}

async fn drain_entries(removed: Vec<Arc<Mutex<ConnSlot>>>, grace: Duration) {
    for entry in removed {
        let mut slot = entry.lock().await;
        slot.health_watch = None;
        let old = retire_slot(&mut slot);
        let scale = slot.scale.take();
        drop(slot);
        if let Some(scale) = scale {
            scale.close(grace).await;
        }
        if let Some(old) = old {
            spawn_handoff_drain(old, grace);
        }
    }
}

/// Channelz socket id currently serving a slot, if any.
fn socket_id_of(slot: &ConnSlot) -> Option<crate::channelz::SocketId> {
    slot.channelz_socket.as_ref().map(|guard| guard.id())
}

/// One-line address text for channelz subchannel names.
fn addr_text(addr: &ResolvedAddress) -> String {
    match addr {
        ResolvedAddress::Tcp(sock) => sock.to_string(),
        ResolvedAddress::Unix(path) => format!("unix:{}", path.display()),
        ResolvedAddress::UnixAbstract(name) => {
            format!("unix-abstract:@{}", String::from_utf8_lossy(name))
        }
    }
}

fn store_dialed(slot: &mut ConnSlot, dialed: Dialed) -> backend::SendRequest {
    slot.cancel_timer();
    slot.expires = None;
    if let Some(stop) = slot.stop.take() {
        stop.send(true).ok();
    }
    slot.advance();
    slot.send = Some(dialed.send.clone());
    slot.stop = Some(dialed.stop);
    slot.busy = dialed.busy;
    dialed.send
}

/// A displaced connection awaiting its drain: in-flight streams finish
/// within the grace, then the driver stops.
struct Displaced {
    stop: watch::Sender<bool>,
    busy: Option<Arc<crate::keepalive::Busy>>,
    /// Socket stays registered until the drain ends, so in-flight
    /// streams keep attributing to a live entity.
    channelz_socket: Option<crate::channelz::SocketHandle>,
}

fn take_displaced(slot: &mut ConnSlot) -> Option<Displaced> {
    slot.cancel_timer();
    slot.expires = None;
    let busy = slot.busy.take();
    let channelz_socket = slot.channelz_socket.take();
    slot.stop.take().map(|stop| Displaced {
        stop,
        busy,
        channelz_socket,
    })
}

/// Store `dialed`, returning the displaced connection for graceful
/// drain (instead of stopping it like [`store_dialed`]).
fn replace_for_handoff(
    slot: &mut ConnSlot,
    dialed: Dialed,
) -> (backend::SendRequest, Option<Displaced>) {
    let old = take_displaced(slot);
    (store_dialed(slot, dialed), old)
}

fn spawn_handoff_drain(old: Displaced, grace: Duration) {
    drop(tokio::spawn(drain(old, grace)));
}

async fn drain(old: Displaced, grace: Duration) {
    if let Some(busy) = old.busy {
        tokio::select! {
            () = busy.wait_idle() => {}
            () = tokio::time::sleep(grace) => {}
        }
    }
    old.stop.send(true).ok();
    // Keep the socket registered while in-flight streams still use it.
    drop(old.channelz_socket);
}

enum DirectRedial {
    Ready(LiveConn),
    Retry { attempt: usize },
    Failed(Status),
}

/// Dial one direct-pool slot. Kept out of [`ChannelInner::acquire`] so a
/// warm reuse does not copy the handshake future.
#[inline(never)]
fn drive_direct_redial<'a>(
    inner: &'a Arc<ChannelInner>,
    slot_index: usize,
    load: &'a Arc<SlotLoad>,
    generation: u64,
    mut attempt: usize,
    wait_for_ready: bool,
    observer: Option<&'a dyn LifecycleObserver>,
) -> Pin<Box<impl Future<Output = DirectRedial> + 'a>> {
    Box::pin(async move {
        let slot = match inner.slot(slot_index) {
            Ok(slot) => slot,
            Err(status) => return DirectRedial::Failed(status),
        };
        let Some(dials) = Dials::current(&mut *slot.lock().await, generation) else {
            return DirectRedial::Retry { attempt };
        };
        let dial_start = tokio::time::Instant::now();
        let dial = async {
            inner.note_channel_dial_start();
            handshake_with_executor(
                &inner.endpoint,
                &inner.dial,
                inner.tls.as_ref(),
                &inner.executor,
            )
            .await
        };
        let Some((result, _place)) = dials.run(inner.dial.base.handshake_timeout(), dial).await
        else {
            return DirectRedial::Retry { attempt };
        };
        let mut slot = slot.lock().await;
        if slot.r#gen != generation {
            if let Ok(dialed) = result {
                dialed.stop.send(true).ok();
            }
            return DirectRedial::Retry { attempt };
        }
        let notify = |status| {
            if observer.is_some() && (generation > 0 || attempt > 0) {
                report_reconnect(
                    observer,
                    &inner.endpoint.describe(),
                    generation,
                    attempt,
                    dial_start,
                    status,
                );
            }
        };
        match result {
            Ok(dialed) => {
                let dial_local = dialed.local_addr.clone();
                let dial_peer = dialed.peer_addr.clone();
                let (send, displaced) = replace_for_handoff(&mut slot, dialed);
                let lease = slot.busy.as_ref().map(crate::keepalive::Busy::start);
                let driver = slot.stop.clone();
                let generation = slot.r#gen;
                let channelz_socket = Some(inner.note_dial_ok(
                    &mut slot,
                    None,
                    dial_peer,
                    dial_local,
                    inner.tls.is_some(),
                ));
                timers::arm(&mut slot, inner.dial.base, || {
                    timers::Owner::Direct(Arc::downgrade(inner), slot_index)
                });
                drop(slot);
                inner.retire(displaced);
                notify(None);
                let load = AttemptLoad::direct(load.start(send.current_max_send_streams()));
                DirectRedial::Ready(LiveConn {
                    send,
                    load,
                    lease,
                    driver,
                    channelz_socket,
                    route: ConnectionRoute::Direct {
                        index: slot_index,
                        generation,
                    },
                })
            }
            Err(status) => {
                inner.note_dial_err(None, &status);
                drop(slot);
                notify(Some(status.code()));
                if wait_for_ready && inner.endpoint.can_redial() {
                    let delay_ms = WAIT_FOR_READY_BACKOFF_MS
                        .get(attempt)
                        .copied()
                        .unwrap_or(1000);
                    attempt = attempt.saturating_add(1);
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    DirectRedial::Retry { attempt }
                } else {
                    DirectRedial::Failed(status)
                }
            }
        }
    })
}

pub(crate) fn attach_conn<T>(
    response: crate::request::Response<Streaming<T>>,
    lease: Option<crate::keepalive::Lease>,
    driver: Option<watch::Sender<bool>>,
    reset: Option<crate::rpc_cancel::RpcCancel>,
    rpc_slot: Option<super::call::RpcPermit>,
    channelz_socket: Option<crate::channelz::SocketId>,
    load: AttemptLoad,
) -> crate::request::Response<Streaming<T>> {
    response.map(|stream| {
        stream
            .bind_conn(lease, driver, reset, load)
            .bind_rpc_slot(rpc_slot)
            .bind_channelz_socket(channelz_socket)
    })
}

#[cfg(test)]
#[path = "cl08_future_sizes.rs"]
mod cl08_future_sizes;

#[cfg(test)]
mod tests;
