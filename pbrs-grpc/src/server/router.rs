//! Path routing and service registration.

use super::dispatch::{Dispatch, DynService, Handler, Hooks, Service};
use super::rpc::Rpc;
use crate::config::ServerConfig;
use crate::limits::ByteBudgetTracker;
use crate::telemetry::LifecycleObserver;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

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
    pub(super) config: ServerConfig,
    pub(super) hooks: Hooks,
    channelz: Option<crate::channelz::ServerHandle>,
}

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
            config: self.config,
            hooks: self.hooks.clone(),
            // A clone registers its own serving lifetime on startup.
            channelz: None,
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

macro_rules! impl_tuple_service {
    ($($idx:tt : $ty:ident => $variant:ident),+ $(,)?) => {
        impl<$($ty: Service),+> Service for ($($ty,)+) {
            const NAME: &'static str = "pbrs_grpc.StaticRouter";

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
                        $(Route::$variant => self.$idx.call(rpc).await,)+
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
            config: ServerConfig::default(),
            hooks: Hooks::default(),
            channelz: None,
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

    pub(super) fn into_dispatch(mut self) -> (Self, ServerConfig) {
        let config = self.config;
        let mut services: Vec<&str> = self.routes.keys().copied().collect();
        services.sort_unstable();
        let name = if services.is_empty() {
            "router".to_owned()
        } else {
            services.join(",")
        };
        self.channelz = Some(crate::channelz::Registry::global_shared().register_server(name));
        (self, config)
    }

    /// Mount [`Service::NAME`] and [`Service::ALIASES`]. The last
    /// registration for each name wins.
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
        let service: Arc<dyn DynService> = service;
        let routes = Arc::make_mut(&mut self.routes);
        for &alias in S::ALIASES {
            routes.insert(alias, Arc::clone(&service));
        }
        routes.insert(S::NAME, service);
        self
    }

    /// Registered service names and aliases, in unspecified order.
    pub fn service_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.routes.keys().copied()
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
