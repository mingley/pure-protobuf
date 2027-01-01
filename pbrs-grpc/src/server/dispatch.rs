//! Service dispatch: [`Service`], [`DynService`], [`Dispatch`], [`Single`].

#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use super::accept::Server;
#[allow(unused_imports, reason = "intra-doc links resolve against these names")]
use super::router::Router;
use super::rpc::Rpc;
use crate::config::ServerConfig;
use crate::limits::ByteBudgetTracker;
use crate::telemetry::{LifecycleObserver, ObserverChain, RejectionReason};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::Semaphore;

/// A gRPC service that can be served.
///
/// `protoc-gen-pbrs` emits one implementation per `service` in your `.proto`,
/// so the usual path is to implement the generated trait (`Greeter`) and let
/// the generated type (`GreeterServer`) implement this.
///
/// Implementing it by hand takes a name and a `match` on
/// [`Rpc::method`]:
///
/// ```
/// use pbrs_grpc::{HelloReply, HelloRequest, Request, Response, Rpc, Service, Status};
///
/// struct Echo;
///
/// impl Service for Echo {
///     const NAME: &'static str = "demo.Echo";
///
///     async fn call(&self, rpc: Rpc) {
///         match rpc.method() {
///             "Ping" => {
///                 rpc.unary(|req: Request<HelloRequest>| async move {
///                     let mut reply = HelloReply::new();
///                     reply.set_message(req.get_ref().name());
///                     Ok::<_, Status>(Response::new(reply))
///                 })
///                 .await;
///             }
///             _ => rpc.unimplemented(),
///         }
///     }
/// }
/// ```
pub trait Service: Send + Sync + 'static {
    /// Fully qualified proto service name, e.g. `helloworld.Greeter`.
    ///
    /// [`Router`] keys on this, and it is the `<service>` half of the
    /// `/<service>/<method>` request path.
    const NAME: &'static str;

    /// Additional service names accepted by [`Router`]. The original path
    /// remains visible to the handler and interceptors. For example, the
    /// reflection service accepts both its v1 and v1alpha names. Wrappers
    /// should forward this list together with [`Self::NAME`].
    const ALIASES: &'static [&'static str] = &[];

    /// Dispatch one RPC.
    ///
    /// Match on [`Rpc::method`] and consume the [`Rpc`] with the call shape
    /// the method declares. Returning without consuming it resets the stream.
    fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send;

    /// Settings this service keeps when it shares a [`Router`] with others.
    ///
    /// The router applies the per-RPC settings that were set explicitly:
    /// message limits, timeout, RPC cap, send buffer and compression. The
    /// others belong to a connection, which services share. Serving fails with
    /// [`crate::Code::FailedPrecondition`] if one of them differs from the
    /// router's.
    ///
    /// The default has no settings. Generated servers report theirs. A wrapper
    /// should forward this, or the settings of the service inside are lost.
    fn mount_config(&self) -> Option<crate::ServerConfig> {
        None
    }

    /// Whether services inside this one have settings that `server` cannot
    /// apply. Only tuples and their wrappers need it.
    #[doc(hidden)]
    fn check_members(&self, server: &crate::ServerConfig) -> Result<(), crate::Status> {
        let _ = server;
        Ok(())
    }

    /// Build the per-method future used by both server and router.
    ///
    /// The default boxes [`Self::call`]. Generated services select the method
    /// before boxing, so unrelated methods do not enlarge each RPC's future.
    fn call_boxed(&self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(self.call(rpc))
    }
}

/// Object-safe [`Service`], so [`Router`] can hold a heterogeneous map.
pub(crate) trait DynService: Send + Sync + 'static {
    fn dispatch<'a>(&'a self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

/// Refuse settings of `service` that `server` would have to drop.
pub(super) fn check_mounted(
    name: &str,
    service: &ServerConfig,
    server: &ServerConfig,
) -> Result<(), crate::Status> {
    let unusable = server.unusable(service);
    if unusable.is_empty() {
        return Ok(());
    }
    Err(crate::Status::failed_precondition(format!(
        "{name} sets {}; this applies to whole connections, so set it on the Router or Server that accepts them",
        unusable.join(", ")
    )))
}

/// A routed service with per-RPC settings of its own.
///
/// It takes the place of the service in the route table, so services without
/// settings pay nothing for it.
#[derive(Clone)]
pub(super) struct Scoped {
    service: Arc<dyn DynService>,
    own: ServerConfig,
    /// `own` merged with the settings of the serving router.
    config: Arc<ServerConfig>,
    slots: Option<Arc<Semaphore>>,
}

impl Scoped {
    pub(super) fn new(service: Arc<dyn DynService>, own: ServerConfig) -> Self {
        Self {
            service,
            own,
            config: Arc::new(own),
            slots: super::accept::rpc_slots(own),
        }
    }

    pub(super) fn own(&self) -> &ServerConfig {
        &self.own
    }

    pub(super) fn set_own(&mut self, own: ServerConfig) {
        self.own = own;
        self.slots = super::accept::rpc_slots(own);
    }

    pub(super) fn on(&self, router: ServerConfig) -> Self {
        Self {
            config: Arc::new(router.for_mounted(self.own)),
            ..self.clone()
        }
    }
}

/// Continue `rpc` under the settings of its service. `None` if they reject it.
pub(super) fn scope(mut rpc: Rpc, config: Arc<ServerConfig>) -> Option<Rpc> {
    rpc.config = config;
    // Publish the deadline this service adds.
    let _deadline = rpc.deadline();
    if !rpc.accepts_compressed() && rpc.encoding().is_some() {
        rpc.reject_with_reason(
            crate::wire::headers::encoding_not_supported(false),
            RejectionReason::InvalidRequest,
        );
        return None;
    }
    Some(rpc)
}

impl DynService for Scoped {
    fn dispatch<'a>(&'a self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        let done = || Box::pin(std::future::ready(()));
        let Some(rpc) = scope(rpc, Arc::clone(&self.config)) else {
            return done();
        };
        let Some(slots) = &self.slots else {
            return self.service.dispatch(rpc);
        };
        let Ok(permit) = Arc::clone(slots).try_acquire_owned() else {
            rpc.reject_with_reason(
                crate::Status::resource_exhausted("too many concurrent RPCs for this service"),
                RejectionReason::ConcurrencyLimit,
            );
            return done();
        };
        let call = self.service.dispatch(rpc);
        Box::pin(async move {
            let _permit = permit;
            call.await;
        })
    }
}

impl<S: Service> DynService for S {
    fn dispatch<'a>(&'a self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        start_service_call(self, rpc)
    }
}

/// What the accept loop hands each stream. A [`Server`] selects its service
/// statically; a [`Router`] looks it up. Both use per-method boxed futures.
pub(crate) trait Dispatch: Send + Sync + 'static {
    fn executor(&self) -> &crate::executor::TaskExecutor {
        &crate::executor::TOKIO_EXECUTOR
    }
    fn dispatch(&self, rpc: Rpc) -> impl Future<Output = ()> + Send;
    /// Refuse a call before its interceptors run. Observers and logs see it.
    #[cfg(feature = "xds")]
    fn reject(&self, rpc: Rpc, status: crate::Status) {
        rpc.reject(status);
    }
    /// How long calls may continue once the connection drains, when the
    /// reason for the drain sets a limit of its own.
    fn drain_grace(&self) -> Option<std::time::Duration> {
        None
    }
    fn byte_budget(&self) -> ByteBudgetTracker {
        ByteBudgetTracker::default()
    }
    fn observer(&self) -> Option<&Arc<dyn LifecycleObserver>> {
        None
    }
    /// Channelz server id for per-connection sockets and per-RPC
    /// counters. `None` disables server-side channelz attribution.
    fn channelz_server(&self) -> Option<crate::channelz::ServerId> {
        None
    }
}

/// Build the handler future inside this frame.
///
/// `inline(never)` keeps `Service::call`'s state machine out of the
/// connection task. Generated services override [`Service::call_boxed`] and
/// box a single method; the default boxes [`Service::call`].
#[inline(never)]
fn start_service_call<'a, S: Service>(
    service: &'a S,
    rpc: Rpc,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
    let call = Arc::clone(&rpc.call_cancel);
    let future = service.call_boxed(rpc);
    if call.deadline.expired() {
        // A synchronous custom future constructor can consume its budget.
        // Keep that future unpolled until the terminal owner destroys it.
        Box::pin(async move {
            let _keep = future;
            std::future::pending::<()>().await;
        })
    } else {
        future
    }
}

/// State shared by all calls on a service or router. Cloning and mounting
/// preserve the executor, hooks and budget as a unit.
#[derive(Clone, Default)]
pub(super) struct Hooks {
    pub(super) executor: crate::executor::TaskExecutor,
    pub(super) interceptor: Option<Arc<dyn crate::Interceptor>>,
    pub(super) response_interceptor: Option<crate::interceptor::ResponseHook>,
    pub(super) observer: Option<Arc<dyn LifecycleObserver>>,
    pub(super) byte_budget: ByteBudgetTracker,
    pub(super) binlog: Option<Arc<crate::binlog::BinaryLogger>>,
}

impl Hooks {
    /// Connect the call to its observers and logs.
    pub(super) fn attach(&self, rpc: &mut Rpc) {
        rpc.response_interceptor = self.response_interceptor.clone();
        rpc.observer = self.observer.clone();
        self.log_header(rpc);
    }

    #[inline]
    fn log_header(&self, rpc: &mut Rpc) {
        if let Some(tap) = self
            .binlog
            .as_ref()
            .and_then(|binlog| binlog.start_call(rpc.path(), crate::binlog::Logger::Server))
        {
            if let Some(peer) = rpc.remote_addr() {
                tap.set_peer(peer);
            }
            tap.log_client_header(
                rpc.metadata(),
                rpc.path(),
                rpc.authority().unwrap_or(""),
                rpc.effective_timeout(),
            );
            rpc.call_cancel.deadline.set_binlog(&tap);
            rpc.binlog = Some(tap);
        }
    }

    pub(super) fn prepare(&self, rpc: &mut Rpc) -> Result<(), crate::Status> {
        self.attach(rpc);
        self.intercept(rpc)
    }

    /// Run these hooks for a service that is mounted in a router, after the
    /// hooks of the router. The executor and byte budget belong to the
    /// connection, so the router's stay in effect.
    pub(super) fn prepare_mounted(&self, rpc: &mut Rpc) -> Result<(), crate::Status> {
        if let Some(hook) = &self.response_interceptor {
            rpc.push_response_hook(Arc::clone(hook));
        }
        if let Some(observer) = &self.observer {
            let observer = Arc::clone(observer);
            rpc.observer = Some(match rpc.observer.take() {
                None => observer,
                Some(first) => Arc::new(ObserverChain::new(first, observer)),
            });
        }
        if rpc.binlog.is_none() {
            self.log_header(rpc);
        }
        self.intercept(rpc)
    }

    fn intercept(&self, rpc: &mut Rpc) -> Result<(), crate::Status> {
        // A synchronous log sink may have used the remaining budget.
        if rpc.call_cancel.deadline.expired() {
            return Err(crate::Status::deadline_exceeded());
        }
        if let Some(interceptor) = &self.interceptor {
            interceptor.intercept(rpc)?;
            // Interceptors may shorten the deadline through the metadata.
            if rpc
                .deadline()
                .is_some_and(|at| tokio::time::Instant::now() >= at)
            {
                return Err(crate::Status::deadline_exceeded());
            }
        }
        Ok(())
    }
}

/// Dispatch a single service statically, skipping route lookup.
pub(crate) struct Single<S> {
    pub(super) service: Arc<S>,
    pub(super) hooks: Hooks,
    pub(super) channelz: Option<crate::channelz::ServerHandle>,
}

/// Admission consumes the RPC before this future is built. Only the chosen
/// handler occupies space in the connection task.
pub(super) enum Handler<'a> {
    Done,
    Call(Pin<Box<dyn Future<Output = ()> + Send + 'a>>),
}

impl Future for Handler<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        match self.get_mut() {
            Self::Done => Poll::Ready(()),
            Self::Call(call) => call.as_mut().poll(cx),
        }
    }
}

impl<S: Service> Dispatch for Single<S> {
    fn executor(&self) -> &crate::executor::TaskExecutor {
        &self.hooks.executor
    }

    fn dispatch(&self, mut rpc: Rpc) -> impl Future<Output = ()> + Send {
        if let Err(status) = self.hooks.prepare(&mut rpc) {
            rpc.reject(status);
            return Handler::Done;
        }
        Handler::Call(start_service_call(self.service.as_ref(), rpc))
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
