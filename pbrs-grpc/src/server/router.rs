//! Path routing and service registration.

use super::dispatch::{
    Dispatch, DynService, Handler, Hooks, Scoped, Service, check_mounted, scope,
};
use super::rpc::Rpc;
use crate::config::ServerConfig;
use crate::limits::ByteBudgetTracker;
use crate::telemetry::LifecycleObserver;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tracing::Instrument as _;

/// Split `/service/method` without allocating. Unparseable paths yield empty
/// halves, which route to `UNIMPLEMENTED`.
pub(crate) fn split_path(path: &str) -> (&str, &str) {
    let rest = path.strip_prefix('/').unwrap_or(path);
    match rest.rsplit_once('/') {
        Some((service, method)) => (service, method),
        None => ("", ""),
    }
}

/// Dispatch requests by the service name in `/<service>/<method>`.
///
/// An unknown service returns [`crate::Code::Unimplemented`]. Each service
/// handles its own methods. Clones share the route table until one mounts
/// another service. Use [`crate::Server`] for a single service.
///
/// ```no_run
/// use pbrs_grpc::Router;
/// # use pbrs_grpc::{Rpc, Service};
/// # struct A; struct B;
/// # impl Service for A {
/// #     const NAME: &'static str = "demo.A";
/// #     async fn call(&self, rpc: Rpc) { rpc.unimplemented() }
/// # }
/// # impl Service for B {
/// #     const NAME: &'static str = "demo.B";
/// #     async fn call(&self, rpc: Rpc) { rpc.unimplemented() }
/// # }
/// # async fn run() -> Result<(), pbrs_grpc::Status> {
/// Router::new()
///     .add_service(A)
///     .add_service(B)
///     .serve("127.0.0.1:50051".parse().expect("addr"))
///     .await
/// # }
/// ```
pub struct Router {
    routes: Arc<HashMap<&'static str, Arc<dyn DynService>>>,
    /// Routes with settings of their own. Serving merges them with `config`.
    scoped: HashMap<&'static str, Scoped>,
    pub(super) config: ServerConfig,
    pub(super) hooks: Hooks,
    /// Wraps each route when serving starts, so an unused hook costs nothing.
    trace: Option<Arc<TraceFn>>,
    channelz: Option<crate::channelz::ServerHandle>,
    #[cfg(feature = "tower")]
    layer: Option<Arc<super::layer::RouterLayer>>,
    /// All routes inside `layer`, once serving starts.
    #[cfg(feature = "tower")]
    layered: Option<Arc<dyn DynService>>,
}

type TraceFn = dyn Fn(&Rpc) -> tracing::Span + Send + Sync;

impl std::fmt::Debug for Router {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut services: Vec<&str> = self.routes.keys().copied().collect();
        services.sort_unstable();
        f.debug_struct("Router")
            .field("services", &services)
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

impl Clone for Router {
    fn clone(&self) -> Self {
        Self {
            routes: Arc::clone(&self.routes),
            scoped: self.scoped.clone(),
            config: self.config,
            hooks: self.hooks.clone(),
            trace: self.trace.clone(),
            // A clone registers its own serving lifetime on startup.
            channelz: None,
            #[cfg(feature = "tower")]
            layer: self.layer.clone(),
            #[cfg(feature = "tower")]
            layered: None,
        }
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

fn path_matches_service_or_alias<S: Service>(path: &str) -> bool {
    Router::path_matches_service(path, S::NAME)
        || S::ALIASES
            .iter()
            .any(|alias| Router::path_matches_service(path, alias))
}

/// Continue a call to one member of a tuple under its own settings. A tuple
/// has no place to keep a permit count, so [`check_member`] refuses
/// `max_concurrent_rpcs` on a member.
#[inline]
fn member_scope<S: Service>(service: &S, rpc: Rpc) -> Option<Rpc> {
    match service
        .mount_config()
        .filter(ServerConfig::has_rpc_settings)
    {
        None => Some(rpc),
        Some(own) => {
            let config = Arc::new(rpc.config.for_mounted(own));
            scope(rpc, config)
        }
    }
}

fn check_member<S: Service>(service: &S, server: &ServerConfig) -> Result<(), crate::Status> {
    service.check_members(server)?;
    let Some(own) = service.mount_config() else {
        return Ok(());
    };
    if own.caps_rpcs() {
        return Err(crate::Status::failed_precondition(format!(
            "{} sets max_concurrent_rpcs, which a tuple cannot apply; mount it on a Router",
            S::NAME
        )));
    }
    check_mounted(S::NAME, &own, server)
}

macro_rules! impl_tuple_service {
    ($($idx:tt : $ty:ident => $variant:ident),+ $(,)?) => {
        impl<$($ty: Service),+> Service for ($($ty,)+) {
            const NAME: &'static str = "pbrs_grpc.StaticRouter";

            fn check_members(&self, server: &ServerConfig) -> Result<(), crate::Status> {
                $(check_member(&self.$idx, server)?;)+
                Ok(())
            }

            fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
                enum Route {
                    $($variant,)+
                    Unknown,
                }

                let path = rpc.path();
                let route = if false {
                    Route::Unknown
                } $(
                    else if path_matches_service_or_alias::<$ty>(path) {
                        Route::$variant
                    }
                )+ else {
                    Route::Unknown
                };

                async move {
                    match route {
                        $(Route::$variant => {
                            if let Some(rpc) = member_scope(&self.$idx, rpc) {
                                self.$idx.call(rpc).await;
                            }
                        })+
                        Route::Unknown => rpc.unimplemented(),
                    }
                }
            }
        }
    };
}

impl_tuple_service!(0: A => A);
impl_tuple_service!(0: A => A, 1: B => B);
impl_tuple_service!(0: A => A, 1: B => B, 2: C => C);
impl_tuple_service!(0: A => A, 1: B => B, 2: C => C, 3: D => D);
impl_tuple_service!(0: A => A, 1: B => B, 2: C => C, 3: D => D, 4: E => E);
impl_tuple_service!(
    0: A => A,
    1: B => B,
    2: C => C,
    3: D => D,
    4: E => E,
    5: F => F
);

impl Router {
    /// An empty router with default configuration.
    #[must_use]
    pub fn new() -> Self {
        Self {
            routes: Arc::default(),
            scoped: HashMap::new(),
            config: ServerConfig::default(),
            hooks: Hooks::default(),
            trace: None,
            channelz: None,
            #[cfg(feature = "tower")]
            layer: None,
            #[cfg(feature = "tower")]
            layered: None,
        }
    }

    /// Whether `path` is under `/<service>/` without allocating or hashing.
    ///
    /// Generated static routers use this helper before dispatching directly
    /// to a concrete [`Service`]. It deliberately accepts an empty method half:
    /// the service then returns `UNIMPLEMENTED`, matching dynamic [`Router`]
    /// behavior for `/<service>/`.
    #[doc(hidden)]
    #[must_use]
    pub fn path_matches_service(path: &str, service: &str) -> bool {
        let Some(rest) = path.strip_prefix('/') else {
            return false;
        };
        let Some(rest) = rest.strip_prefix(service) else {
            return false;
        };
        rest.starts_with('/')
    }

    pub(super) fn effective_config(&self) -> ServerConfig {
        self.config
    }

    /// Refuse to serve a setting that would have no effect.
    pub(crate) fn check(&self) -> Result<(), crate::Status> {
        // Name the same service each time.
        let mut scoped: Vec<_> = self.scoped.iter().collect();
        scoped.sort_unstable_by_key(|(name, _)| **name);
        for (name, scoped) in scoped {
            check_mounted(name, scoped.own(), &self.config)?;
        }
        Ok(())
    }

    pub(super) fn into_dispatch(mut self) -> Result<(Self, ServerConfig), crate::Status> {
        self.check()?;
        let config = self.config;
        let mut services: Vec<&str> = self.routes.keys().copied().collect();
        services.sort_unstable();
        let name = if services.is_empty() {
            "router".to_owned()
        } else {
            services.join(",")
        };
        self.channelz = Some(crate::channelz::Registry::global_shared().register_server(name));
        if !self.scoped.is_empty() {
            let routes = Arc::make_mut(&mut self.routes);
            for (name, scoped) in &self.scoped {
                if !scoped.own().has_rpc_settings() {
                    continue;
                }
                routes.insert(name, Arc::new(scoped.on(config)));
            }
        }
        if let Some(trace) = &self.trace {
            for route in Arc::make_mut(&mut self.routes).values_mut() {
                *route = Arc::new(TracedRoute {
                    service: Arc::clone(route),
                    trace: Arc::clone(trace),
                });
            }
        }
        #[cfg(feature = "tower")]
        if let Some(layer) = &self.layer {
            let routes = super::layer::Routes(Arc::clone(&self.routes));
            self.layered = Some(layer(Arc::new(routes)));
        }
        Ok((self, config))
    }

    /// Mount [`Service::NAME`] and [`Service::ALIASES`]. The last
    /// registration for each name wins.
    ///
    /// Message limits, timeout, RPC cap, send buffer and compression set on a
    /// generated server apply to that service only. Mount a [`crate::Server`]
    /// to give it interceptors and observers as well:
    ///
    /// ```
    /// use pbrs_grpc::{Greeter, GreeterServer, Router, Rpc, Server, Status};
    ///
    /// struct Hello;
    /// impl Greeter for Hello {}
    ///
    /// fn admit(_: &mut Rpc) -> Result<(), Status> {
    ///     Ok(())
    /// }
    ///
    /// let greeter = Server::new(GreeterServer::new(Hello))
    ///     .intercept(admit)
    ///     .max_decoding_message_size(64 * 1024);
    /// let (health, _) = pbrs_grpc::health::service();
    /// let router = Router::new().add_service(greeter).add_service(health);
    /// ```
    ///
    /// Settings that nobody chose for the service come from the router. A
    /// timeout applies on both levels and the earlier one wins. Refusing
    /// compressed requests on the router refuses them for every service.
    ///
    /// Windows, keepalive, connection limits and other transport settings
    /// belong to connections, which all services share. Set them on the router.
    /// If a service has a different value, serving fails with
    /// [`crate::Code::FailedPrecondition`], and so it does if a mounted
    /// [`crate::Server`] has its own executor or byte budget.
    #[must_use]
    pub fn add_service<S: Service>(self, service: S) -> Self {
        self.add_arc(Arc::new(service))
    }

    /// Mount the services that debugging tools such as `grpcdebug` use (A38):
    /// channelz, and with the `xds` feature the xDS client status.
    ///
    /// They show connections, traffic counts and configuration of the whole
    /// process, so serve them only where callers may see that.
    #[must_use]
    pub fn add_admin_services(self) -> Self {
        let channelz = crate::channelz::ChannelzService::shared_global();
        let router = self.add_service(crate::channelz::ChannelzServer::new(channelz));
        #[cfg(feature = "xds")]
        let router = router.add_service(crate::xds::XdsStatusService::new());
        router
    }

    /// Mount a service when present. `None` leaves existing routes intact.
    #[must_use]
    pub fn add_optional_service<S: Service>(self, service: Option<S>) -> Self {
        match service {
            Some(service) => self.add_service(service),
            None => self,
        }
    }

    pub(crate) fn add_arc<S: Service>(mut self, service: Arc<S>) -> Self {
        let own = service.mount_config();
        let service: Arc<dyn DynService> = service;
        let scoped = own.map(|own| Scoped::new(Arc::clone(&service), own));
        let routes = Arc::make_mut(&mut self.routes);
        for &name in S::ALIASES.iter().chain([&S::NAME]) {
            routes.insert(name, Arc::clone(&service));
            match &scoped {
                Some(scoped) => self.scoped.insert(name, scoped.clone()),
                None => self.scoped.remove(name),
            };
        }
        self
    }

    /// Replace the settings of every route that has some.
    pub(super) fn rescope(&mut self, own: ServerConfig) {
        for scoped in self.scoped.values_mut() {
            scoped.set_own(own);
        }
    }

    /// Run every RPC inside the [`tracing::Span`] that `trace` returns.
    ///
    /// This applies to all services of the router, in whichever order they
    /// are mounted. Interceptors of the router run before the span opens. See
    /// [`crate::ServiceExt::trace_fn`].
    #[must_use]
    pub fn trace_fn<F>(mut self, trace: F) -> Self
    where
        F: Fn(&Rpc) -> tracing::Span + Send + Sync + 'static,
    {
        self.trace = Some(Arc::new(trace));
        self
    }

    /// Run every RPC of this router through a Tower layer, including RPCs for
    /// services that it does not have.
    ///
    /// The first layer added sees a request first. Interceptors of the router
    /// run before the layers, those of a mounted [`crate::Server`] after them.
    /// For the layer's requirements and cost, and to wrap only one service,
    /// see [`crate::ServiceExt::layer`].
    #[cfg(feature = "tower")]
    #[must_use]
    pub fn layer<L, B>(mut self, layer: L) -> Self
    where
        L: tower::Layer<crate::RpcService> + Send + Sync + 'static,
        L::Service: tower::Service<http::Request<crate::RequestBody>, Response = http::Response<B>>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<http::Request<crate::RequestBody>>>::Future: Send,
        <L::Service as tower::Service<http::Request<crate::RequestBody>>>::Error:
            Into<Box<dyn std::error::Error + Send + Sync>>,
        B: http_body::Body + Send + 'static,
        B::Data: bytes::Buf + Send,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        self.layer = Some(super::layer::router_layer(layer, self.layer.take()));
        self
    }

    /// Registered service names and aliases, in unspecified order.
    pub fn service_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.routes.keys().copied()
    }
}

struct TracedRoute {
    service: Arc<dyn DynService>,
    trace: Arc<TraceFn>,
}

impl DynService for TracedRoute {
    fn dispatch<'a>(&'a self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        let span = (self.trace)(&rpc);
        let call = span.in_scope(|| self.service.dispatch(rpc));
        Box::pin(call.instrument(span))
    }
}

impl Dispatch for Router {
    fn executor(&self) -> &crate::executor::TaskExecutor {
        &self.hooks.executor
    }

    fn dispatch(&self, mut rpc: Rpc) -> impl Future<Output = ()> + Send {
        if let Err(status) = self.hooks.prepare(&mut rpc) {
            rpc.reject(status);
            return Handler::Done;
        }
        #[cfg(feature = "tower")]
        if let Some(layered) = &self.layered {
            return Handler::Call(layered.dispatch(rpc));
        }
        match self.routes.get(rpc.service()) {
            Some(service) => Handler::Call(service.dispatch(rpc)),
            None => {
                rpc.unimplemented();
                Handler::Done
            }
        }
    }

    #[cfg(feature = "xds")]
    fn reject(&self, mut rpc: Rpc, status: crate::Status) {
        self.hooks.attach(&mut rpc);
        rpc.reject(status);
    }

    fn observer(&self) -> Option<&Arc<dyn LifecycleObserver>> {
        self.hooks.observer.as_ref()
    }

    fn byte_budget(&self) -> ByteBudgetTracker {
        self.hooks.byte_budget.clone()
    }

    fn channelz_server(&self) -> Option<crate::channelz::ServerId> {
        self.channelz.as_ref().map(|handle| handle.id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;
    impl Service for Echo {
        const NAME: &'static str = "demo.Echo";
        const ALIASES: &'static [&'static str] = &["demo.EchoV1"];
        async fn call(&self, rpc: Rpc) {
            rpc.unimplemented();
        }
    }

    #[test]
    fn cloning_shares_routes_until_the_first_registration() {
        let original = Router::new().add_service(Echo);
        let cloned = original.clone();
        assert!(Arc::ptr_eq(&original.routes, &cloned.routes));
        let changed = cloned.add_service(Echo);
        assert!(!Arc::ptr_eq(&original.routes, &changed.routes));
        assert!(Arc::ptr_eq(
            &changed.routes[Echo::NAME],
            &changed.routes[Echo::ALIASES[0]]
        ));
        assert!(!Arc::ptr_eq(
            &original.routes[Echo::NAME],
            &changed.routes[Echo::NAME]
        ));
    }
}
