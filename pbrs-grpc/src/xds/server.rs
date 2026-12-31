//! A server that a control plane configures (A36, A41).
//!
//! The accept loop also follows the control plane. Each connection takes the
//! filter chain that matches its addresses and keeps it until it closes. A
//! changed listener therefore drains the connections made under the old one,
//! while a changed route configuration applies to them at once.

use super::bootstrap::XdsBootstrap;
use super::cache::{Cache, Lookup};
use super::driver::best_host;
use super::inbound::{Chain, Inbound};
use super::rbac::header_of;
use super::resource::{Action, Filter, Kind, Resource, RouteConfig, RouteSource};
use super::router::route_matches;
use super::security::ServerTlsSource;
use crate::authz::{PeerPrincipals, peer_of};
use crate::config::ServerConfig;
use crate::executor::TaskExecutor;
use crate::lb::SharedRng;
use crate::limits::ByteBudgetTracker;
use crate::server::Rpc;
use crate::server::accept::{
    connection_slots, next_connection, rpc_slots, serve_tcp, take_connection_slot,
};
use crate::server::dispatch::Dispatch;
use crate::status::Status;
use crate::telemetry::LifecycleObserver;
use crate::tls::ServerTls;
use futures_util::future::Either;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

/// Whether an xDS server accepts connections.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ServingMode {
    /// The control plane has sent a usable configuration.
    Serving,
    /// Connections are closed as they arrive, for this reason.
    NotServing(Status),
}

type ModeObserver = Arc<dyn Fn(SocketAddr, &ServingMode) + Send + Sync>;

/// Settings for [`Router::serve_xds`](crate::Router::serve_xds) and
/// [`Server::serve_xds`](crate::Server::serve_xds).
///
/// ```no_run
/// use pbrs_grpc::xds::{ServingMode, XdsServerConfig};
/// use pbrs_grpc::{Router, Status};
///
/// # async fn example(router: Router) -> Result<(), Box<dyn std::error::Error>> {
/// let listener = tokio::net::TcpListener::bind("0.0.0.0:50051").await?;
/// let xds = XdsServerConfig::new().on_mode_change(|address, mode| match mode {
///     ServingMode::Serving => println!("serving on {address}"),
///     ServingMode::NotServing(why) => println!("not serving: {}", why.message()),
///     _ => {}
/// });
/// // Replace this with your shutdown signal.
/// let stop = std::future::pending();
/// router.serve_xds(listener, stop, xds).await?;
/// # Ok(())
/// # }
/// ```
///
/// The bootstrap document must have `server_listener_resource_name_template`.
/// Its `%s` stands for the listening address, such as `0.0.0.0:50051`, and
/// the listener resource must have the same address.
#[derive(Clone)]
pub struct XdsServerConfig {
    bootstrap: Option<XdsBootstrap>,
    fallback_tls: Option<ServerTls>,
    update_grace: Duration,
    observer: Option<ModeObserver>,
}

impl fmt::Debug for XdsServerConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("XdsServerConfig")
            .field("bootstrap", &self.bootstrap)
            .field("fallback_tls", &self.fallback_tls)
            .field("update_grace", &self.update_grace)
            .field("observer", &self.observer.is_some())
            .finish()
    }
}

impl Default for XdsServerConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl XdsServerConfig {
    /// Read the bootstrap document from the environment. See
    /// [`XdsBootstrap::from_env`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            bootstrap: None,
            fallback_tls: None,
            update_grace: Duration::from_secs(600),
            observer: None,
        }
    }

    /// Use this bootstrap document.
    #[must_use]
    pub fn bootstrap(mut self, bootstrap: XdsBootstrap) -> Self {
        self.bootstrap = Some(bootstrap);
        self
    }

    /// Use this TLS where the control plane sets none. The default is
    /// plaintext.
    #[must_use]
    pub fn fallback_tls(mut self, tls: ServerTls) -> Self {
        self.fallback_tls = Some(tls);
        self
    }

    /// How long calls may continue after a changed listener replaces their
    /// connection. The default is ten minutes.
    #[must_use]
    pub fn update_grace(mut self, grace: Duration) -> Self {
        self.update_grace = grace;
        self
    }

    /// Learn when the server starts or stops serving, and why. The callback
    /// runs in the accept loop, so it must not block.
    #[must_use]
    pub fn on_mode_change(
        mut self,
        observer: impl Fn(SocketAddr, &ServingMode) + Send + Sync + 'static,
    ) -> Self {
        self.observer = Some(Arc::new(observer));
        self
    }
}

type RouteState = Result<Arc<RouteConfig>, Status>;

/// The connections made under one version of the listener.
struct Generation {
    listener: Arc<Inbound>,
    /// By index in `listener.chains`.
    chains: Vec<Arc<ChainState>>,
    /// Any change drains the connections. `true` means that a new listener
    /// is the reason, and `false` that the server is stopping.
    drain: watch::Sender<bool>,
}

struct ChainState {
    listener: Arc<Inbound>,
    index: usize,
    routes: watch::Receiver<RouteState>,
    tls: Option<ServerTlsSource>,
}

impl ChainState {
    fn chain(&self) -> Option<&Chain> {
        self.listener.chains.get(self.index)
    }
}

struct Follower {
    cache: Cache,
    bootstrap: XdsBootstrap,
    name: String,
    address: SocketAddr,
    observer: Option<ModeObserver>,
    active: Option<Generation>,
    /// Why there is no active generation, once that is known.
    reason: Option<Status>,
    /// Named route configurations of the active generation.
    routes: HashMap<String, watch::Sender<RouteState>>,
}

impl Follower {
    fn refresh(&mut self) {
        self.walk();
        // A new listener can wait for its routes while the active one still
        // follows its own.
        let names: Vec<_> = self.routes.keys().cloned().collect();
        for name in names {
            if let (Some(state), Some(sender)) = (self.route(&name), self.routes.get(&name)) {
                sender.send_if_modified(|current| {
                    let same = match (&*current, &state) {
                        (Ok(old), Ok(new)) => Arc::ptr_eq(old, new),
                        (Err(old), Err(new)) => same_status(old, new),
                        _ => false,
                    };
                    *current = state;
                    !same
                });
            }
        }
        self.cache.finish_walk();
    }

    fn walk(&mut self) {
        let listener = match self.cache.lookup(Kind::Listener, &self.name) {
            Lookup::Pending => return,
            Lookup::Failed(status) => return self.stop(status),
            Lookup::Found(Resource::Inbound(listener)) => listener,
            Lookup::Found(_) => {
                return self.stop(Status::unavailable(format!(
                    "xDS listener {:?} is for clients",
                    self.name
                )));
            }
        };
        if listener.address != self.address {
            return self.stop(Status::unavailable(format!(
                "xDS listener {:?} has the address {}, but this server listens on {}",
                self.name, listener.address, self.address
            )));
        }
        if let Some(active) = &self.active {
            if active.listener == listener {
                return;
            }
        }
        let names: BTreeSet<String> = listener
            .chains
            .iter()
            .filter_map(|chain| match &chain.routes {
                RouteSource::Named(name) => Some(name.clone()),
                RouteSource::Inline(_) => None,
            })
            .collect();
        let mut routes = HashMap::new();
        let mut complete = true;
        for name in names {
            // Ask for all of them, so that they load in parallel.
            match self.route(&name) {
                Some(state) => {
                    routes.insert(name, watch::channel(state).0);
                }
                None => complete = false,
            }
        }
        if complete {
            self.activate(listener, routes);
        }
    }

    /// `None` while the route configuration is loading. One that fails to
    /// load fails its requests, not the whole server (A36).
    fn route(&mut self, name: &str) -> Option<RouteState> {
        match self.cache.lookup(Kind::Route, name) {
            Lookup::Pending => None,
            Lookup::Failed(status) => Some(Err(status)),
            Lookup::Found(Resource::Route(config)) => Some(Ok(config)),
            Lookup::Found(_) => Some(Err(Status::internal("xDS resource has the wrong type"))),
        }
    }

    fn activate(
        &mut self,
        listener: Arc<Inbound>,
        routes: HashMap<String, watch::Sender<RouteState>>,
    ) {
        let mut chains = Vec::new();
        for (index, chain) in listener.chains.iter().enumerate() {
            let source = match &chain.routes {
                RouteSource::Inline(config) => watch::channel(Ok(Arc::clone(config))).1,
                RouteSource::Named(name) => match routes.get(name) {
                    Some(sender) => sender.subscribe(),
                    None => return,
                },
            };
            let tls = match &chain.security {
                None => None,
                Some(security) => match security.source(&self.bootstrap) {
                    Ok(source) => Some(source),
                    Err(status) => return self.stop(status),
                },
            };
            chains.push(Arc::new(ChainState {
                listener: Arc::clone(&listener),
                index,
                routes: source,
                tls,
            }));
        }
        let previous = self.active.replace(Generation {
            listener,
            chains,
            drain: watch::channel(false).0,
        });
        self.routes = routes;
        self.reason = None;
        match previous {
            Some(previous) => {
                previous.drain.send_replace(true);
            }
            None => self.notify(&ServingMode::Serving),
        }
    }

    fn stop(&mut self, status: Status) {
        if self
            .reason
            .as_ref()
            .is_some_and(|reason| same_status(reason, &status))
        {
            return;
        }
        if let Some(active) = self.active.take() {
            active.drain.send_replace(true);
        }
        self.routes.clear();
        self.reason = Some(status.clone());
        self.notify(&ServingMode::NotServing(status));
    }

    fn notify(&self, mode: &ServingMode) {
        if let Some(observer) = &self.observer {
            observer(self.address, mode);
        }
    }

    /// The configuration for a new connection. `None` means to close it.
    fn admit(
        &self,
        tcp: &TcpStream,
        peer: SocketAddr,
    ) -> Option<(Arc<ChainState>, watch::Receiver<bool>)> {
        let active = self.active.as_ref()?;
        let index = active.listener.select(tcp.local_addr().ok()?, peer)?;
        let chain = Arc::clone(active.chains.get(index)?);
        Some((chain, active.drain.subscribe()))
    }
}

fn same_status(a: &Status, b: &Status) -> bool {
    a.code() == b.code() && a.message() == b.message()
}

pub(crate) async fn serve<D: Dispatch>(
    dispatch: Arc<D>,
    listener: TcpListener,
    config: ServerConfig,
    shutdown: impl Future<Output = ()> + Send,
    xds: XdsServerConfig,
) -> Result<(), Status> {
    let bootstrap = match xds.bootstrap {
        Some(bootstrap) => bootstrap,
        None => XdsBootstrap::from_env().await?,
    };
    let address = listener
        .local_addr()
        .map_err(|error| Status::unavailable(error.to_string()))?;
    let name = bootstrap.server_listener_name(address)?;
    // Reject an authority that the document does not have.
    bootstrap.servers_for(&name)?;
    let mut follower = Follower {
        cache: Cache::new(bootstrap.clone(), "#server".to_owned()),
        bootstrap,
        name,
        address,
        observer: xds.observer,
        active: None,
        reason: None,
        routes: HashMap::new(),
    };
    follower.refresh();

    let _channelz_listen = dispatch.channelz_server().map(|server| {
        crate::channelz::Registry::global_shared().register_socket(
            crate::channelz::SocketParent::Server(server),
            Some(crate::channelz::EndpointAddr::Tcp(address)),
            None,
            None,
            crate::channelz::SocketSecurity::None,
            true,
        )
    });
    let slots = connection_slots(config);
    let rpcs = rpc_slots(config);
    let rng = Arc::new(SharedRng::seed());
    // Every connection task holds a clone, so the channel closes with the
    // last of them.
    let (running, mut finished) = mpsc::channel::<()>(1);
    let (stopping, _) = watch::channel(false);
    let mut shutdown = std::pin::pin!(shutdown);
    let mut result = Ok(());
    loop {
        let accepted = tokio::select! {
            accepted = next_connection(shutdown.as_mut(), |cx| listener.poll_accept(cx)) => accepted,
            change = follower.cache.changed() => {
                follower.cache.apply(change);
                follower.refresh();
                continue;
            }
        };
        let (tcp, peer) = match accepted {
            None => break,
            Some(Ok(accepted)) => accepted,
            Some(Err(error)) => {
                result = Err(Status::unavailable(error.to_string()));
                break;
            }
        };
        let Some((chain, drain)) = follower.admit(&tcp, peer) else {
            continue;
        };
        let Some(permit) = take_connection_slot(&slots) else {
            continue;
        };
        let guarded = Arc::new(Guarded {
            inner: Arc::clone(&dispatch),
            chain,
            peer: OnceLock::new(),
            rng: Arc::clone(&rng),
            drain: drain.clone(),
            update_grace: xds.update_grace,
        });
        let fallback = xds.fallback_tls.clone();
        let rpcs = rpcs.clone();
        let running = running.clone();
        let mut stopping = stopping.subscribe();
        dispatch.executor().clone().spawn(async move {
            let updated = drain.clone();
            let connection = async {
                let tls = match &guarded.chain.tls {
                    None => fallback,
                    Some(source) => {
                        let load =
                            tokio::time::timeout(config.io_handshake_timeout(), source.tls());
                        match load.await {
                            Ok(Ok(tls)) => Some(tls),
                            Ok(Err(error)) => {
                                tracing::warn!(%error, "closing a connection");
                                return;
                            }
                            Err(_) => return,
                        }
                    }
                };
                serve_tcp(guarded, tcp, peer, Arc::new(config), drain, rpcs, tls).await;
            };
            // A connection that is already draining for an update has the
            // longer grace. Stopping the server shortens it.
            let cut_short = async {
                stopping.changed().await.ok();
                if !*updated.borrow() {
                    std::future::pending::<()>().await;
                }
                let (_, _, grace) = config.connection_lifetime();
                tokio::time::sleep(grace).await;
            };
            tokio::select! {
                () = connection => {}
                () = cut_short => {}
            }
            drop(permit);
            drop(running);
        });
    }
    stopping.send_replace(true);
    if let Some(active) = follower.active.take() {
        active.drain.send_replace(false);
    }
    drop(follower);
    drop(running);
    while finished.recv().await.is_some() {}
    result
}

/// Applies a connection's filter chain to its requests.
struct Guarded<D> {
    inner: Arc<D>,
    chain: Arc<ChainState>,
    /// The client certificate's names, once a rule has asked for them.
    peer: OnceLock<PeerPrincipals>,
    rng: Arc<SharedRng>,
    drain: watch::Receiver<bool>,
    update_grace: Duration,
}

impl<D> Guarded<D> {
    fn check(&self, rpc: &Rpc) -> Result<(), Status> {
        let chain = self
            .chain
            .chain()
            .ok_or_else(|| Status::internal("xDS filter chain is out of range"))?;
        let config = self.chain.routes.borrow().clone().map_err(|status| {
            Status::unavailable(format!("no xDS route configuration: {}", status.message()))
        })?;
        let host = best_host(&config.virtual_hosts, rpc.authority().unwrap_or_default())
            .and_then(|index| config.virtual_hosts.get(index))
            .ok_or_else(|| Status::unavailable("no xDS virtual host matches the request"))?;
        let route = host
            .routes
            .iter()
            .find(|route| route_matches(route, rpc.path(), |name| header_of(rpc, name), &self.rng))
            .ok_or_else(|| Status::unavailable("no xDS route matches the request"))?;
        if !matches!(route.action, Action::Handle) {
            return Err(Status::unavailable(
                "the xDS route is not for requests that a server handles",
            ));
        }
        for (name, base) in &chain.filters {
            let filter = [&route.overrides, &host.overrides]
                .into_iter()
                .find_map(|overrides| overrides.get(name))
                .map_or(Some(base), Option::as_ref);
            let rules = match (filter, base) {
                (Some(Filter::Rbac(rules)), _) => rules,
                // An override of another type does not apply.
                (Some(Filter::Fault(_)), Filter::Rbac(rules)) => rules,
                _ => continue,
            };
            if let Some(rules) = rules {
                let peer = self.peer.get_or_init(|| peer_of(rpc));
                rules.check(name, rpc, peer)?;
            }
        }
        Ok(())
    }
}

impl<D: Dispatch> Dispatch for Guarded<D> {
    fn executor(&self) -> &TaskExecutor {
        self.inner.executor()
    }

    fn dispatch(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
        match self.check(&rpc) {
            Ok(()) => Either::Left(self.inner.dispatch(rpc)),
            Err(status) => {
                self.inner.reject(rpc, status);
                Either::Right(std::future::ready(()))
            }
        }
    }

    fn reject(&self, rpc: Rpc, status: Status) {
        self.inner.reject(rpc, status);
    }

    fn drain_grace(&self) -> Option<Duration> {
        (*self.drain.borrow()).then_some(self.update_grace)
    }

    fn byte_budget(&self) -> ByteBudgetTracker {
        self.inner.byte_budget()
    }

    fn observer(&self) -> Option<&Arc<dyn LifecycleObserver>> {
        self.inner.observer()
    }

    fn channelz_server(&self) -> Option<crate::channelz::ServerId> {
        self.inner.channelz_server()
    }
}
