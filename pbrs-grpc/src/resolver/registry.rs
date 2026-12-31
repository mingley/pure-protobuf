//! Scheme registry and resolver configuration.
//!
//! Factories register by scheme name at initialization
//! ([`register_resolver_factory`]); [`resolver_for`] builds the
//! resolver for a parsed target. Built-in schemes (`dns`,
//! `passthrough`, `ipv4`, `ipv6`, `unix`, `unix-abstract`) register on
//! first use. [`ResolverConfig::with_resolver`] adds one for a single channel.

#![allow(
    clippy::disallowed_types,
    reason = "init-time factory registry; reads happen at resolver build, never across await"
)]

use super::dns::{DnsConfig, DnsLookup};
use super::snapshot::Resolution;
use super::target::ParsedTarget;
use super::txt::TxtLookup;
use crate::status::Status;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::{Notify, watch};

/// Builds the resolver for one scheme.
pub trait ResolverFactory: Send + Sync + 'static {
    /// Scheme name this factory builds (`dns`, `passthrough`, …). Targets
    /// match it in any case. `xds` is reserved.
    fn scheme(&self) -> &str;

    /// The `:authority` that calls send, which TLS also verifies unless the
    /// channel names a server. The default is [`ParsedTarget::authority`].
    /// A resolver must not take it from an untrusted answer.
    fn authority(&self, target: &ParsedTarget) -> String {
        target.authority()
    }

    /// Resolve the initial snapshot and start refreshing. The initial
    /// lookup runs now, so an unresolvable target fails here instead of
    /// failing the first RPC with a worse error.
    fn build(
        &self,
        target: &ParsedTarget,
        config: &ResolverConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<BuiltResolver, Status>> + Send + '_>,
    >;
}

/// Configuration shared by every resolver scheme.
#[derive(Clone, Default)]
pub struct ResolverConfig {
    dns: Option<DnsConfig>,
    dns_provider: Option<Arc<dyn DnsLookup>>,
    txt_provider: Option<Arc<dyn TxtLookup>>,
    resolvers: Vec<Arc<dyn ResolverFactory>>,
    pub(crate) service_config_fallback: Option<ServiceConfigFallback>,
    #[cfg(feature = "xds")]
    xds_bootstrap: Option<crate::xds::XdsBootstrap>,
}

#[derive(Clone)]
pub(crate) struct ServiceConfigFallback {
    pub(crate) default: Option<Arc<str>>,
    pub(crate) dns_only: bool,
}

impl core::fmt::Debug for ResolverConfig {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ResolverConfig")
            .field("dns", &self.dns)
            .field("dns_provider", &self.dns_provider.is_some())
            .field("txt_provider", &self.txt_provider.is_some())
            .field(
                "resolvers",
                &self
                    .resolvers
                    .iter()
                    .map(|r| r.scheme())
                    .collect::<Vec<_>>(),
            )
            .field(
                "service_config_fallback",
                &self.service_config_fallback.is_some(),
            )
            .finish()
    }
}

impl ResolverConfig {
    /// Static schemes (`passthrough:`, `ipv4:`, `ipv6:`, `unix:`,
    /// `unix-abstract:`) and custom resolvers. `dns:` targets are rejected: DNS needs
    /// explicit refresh bounds, and no numerical default is approved.
    #[must_use]
    pub fn static_only() -> Self {
        Self::default()
    }

    /// Full configuration with explicit DNS bounds.
    #[must_use]
    pub fn with_dns(dns: DnsConfig) -> Self {
        Self {
            dns: Some(dns),
            ..Self::default()
        }
    }

    /// Full configuration with an injected DNS provider (tests and
    /// custom DNS stacks; production uses [`SystemDns`](super::SystemDns)).
    #[must_use]
    pub fn with_dns_provider(dns: DnsConfig, provider: Arc<dyn DnsLookup>) -> Self {
        Self {
            dns: Some(dns),
            dns_provider: Some(provider),
            ..Self::default()
        }
    }

    /// Override the TXT provider (tests and custom DNS stacks;
    /// production uses [`SystemTxt`](super::SystemTxt)).
    #[must_use]
    pub fn with_txt_provider(mut self, provider: Arc<dyn TxtLookup>) -> Self {
        self.txt_provider = Some(provider);
        self
    }

    /// Resolve targets of [`ResolverFactory::scheme`] with `factory`.
    ///
    /// It takes precedence over a built-in or registered resolver for the
    /// same scheme, and the last call for a scheme wins. See the
    /// [module documentation](super) for an example.
    #[must_use]
    pub fn with_resolver(mut self, factory: Arc<dyn ResolverFactory>) -> Self {
        self.resolvers.push(factory);
        self
    }

    pub(crate) fn factory_for(&self, scheme: &str) -> Option<Arc<dyn ResolverFactory>> {
        self.resolvers
            .iter()
            .rfind(|factory| factory.scheme().eq_ignore_ascii_case(scheme))
            .cloned()
            .or_else(|| registry().lock().ok()?.get(scheme).cloned())
    }

    /// Use this service config when the resolver supplies none.
    ///
    /// Set this before [`Channel::connect_uri`](crate::Channel::connect_uri)
    /// to choose a load balancer for static addresses. A valid DNS choice
    /// overrides the default. Missing or invalid initial DNS settings use
    /// the default, and later invalid updates keep the last valid settings.
    /// Channel construction validates the default even when DNS wins.
    ///
    /// This and [`Self::with_dns_service_config_recovery`] set one fallback.
    /// The last call wins.
    ///
    /// ```no_run
    /// use pbrs_grpc::{Channel, Status};
    /// use pbrs_grpc::resolver::ResolverConfig;
    ///
    /// # async fn example() -> Result<(), Status> {
    /// let resolver = ResolverConfig::static_only().with_default_service_config(
    ///     r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
    /// );
    /// let channel = Channel::connect_uri("ipv4:127.0.0.1:50051,127.0.0.1:50052", resolver).await?;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn with_default_service_config(mut self, json: &str) -> Self {
        self.service_config_fallback = Some(ServiceConfigFallback {
            default: Some(Arc::from(json)),
            dns_only: false,
        });
        self
    }

    /// Keep a DNS channel alive when its first service config is invalid.
    ///
    /// With `None`, fail-fast calls return [`Unavailable`](crate::Code::Unavailable)
    /// until DNS recovers. Wait-for-ready calls can wait through the refresh.
    /// Give them a deadline. With `Some(json)`, the channel can use that
    /// service config immediately, including an explicit `"{}"`.
    ///
    /// Missing TXT and no matching choice use the supplied default or an
    /// empty config. A valid DNS choice supersedes the default. Later invalid
    /// updates keep the last good settings. [`Channel::connect_uri`](crate::Channel::connect_uri)
    /// validates the default even if a DNS choice wins. Initial address
    /// lookup errors still fail construction. This replaces any previous
    /// [`Self::with_default_service_config`] and applies only to DNS targets.
    ///
    /// Without this option, an invalid first DNS config fails construction.
    ///
    /// ```no_run
    /// use pbrs_grpc::{Channel, GreeterClient, HelloRequest, Request, Status};
    /// use pbrs_grpc::resolver::{DnsConfig, ResolverConfig};
    /// use std::time::Duration;
    ///
    /// async fn greet(bounds: DnsConfig) -> Result<(), Status> {
    ///     let resolver = ResolverConfig::with_dns(bounds)
    ///         .with_dns_service_config_recovery(None);
    ///     let channel = Channel::connect_uri("dns:///greeter.example.com:50051", resolver).await?;
    ///     let mut request = Request::new(HelloRequest::new());
    ///     request.set_wait_for_ready(true);
    ///     request.set_timeout(Duration::from_secs(5));
    ///     GreeterClient::new(channel).say_hello(request).await?;
    ///     Ok(())
    /// }
    /// ```
    #[must_use]
    pub fn with_dns_service_config_recovery(mut self, default: Option<&str>) -> Self {
        self.service_config_fallback = Some(ServiceConfigFallback {
            default: default.map(Arc::from),
            dns_only: true,
        });
        self
    }

    /// Use this bootstrap for `xds:` targets instead of the environment.
    ///
    /// Clusters that resolve through DNS also need [`Self::with_dns`].
    #[cfg(feature = "xds")]
    #[must_use]
    pub fn with_xds_bootstrap(mut self, bootstrap: crate::xds::XdsBootstrap) -> Self {
        self.xds_bootstrap = Some(bootstrap);
        self
    }

    #[cfg(feature = "xds")]
    pub(crate) fn xds_bootstrap(&self) -> Option<&crate::xds::XdsBootstrap> {
        self.xds_bootstrap.as_ref()
    }

    /// DNS bounds, or `None` for [`Self::static_only`].
    #[must_use]
    pub fn dns(&self) -> Option<&DnsConfig> {
        self.dns.as_ref()
    }

    /// Injected DNS provider, if any.
    #[must_use]
    pub fn dns_provider(&self) -> Option<&Arc<dyn DnsLookup>> {
        self.dns_provider.as_ref()
    }

    /// Injected TXT provider, if any.
    #[must_use]
    pub fn txt_provider(&self) -> Option<&Arc<dyn TxtLookup>> {
        self.txt_provider.as_ref()
    }
}

/// A built resolver: the initial snapshot, the update stream, and the
/// refresh task's lifetime. Dropping the last owner stops refreshing.
pub struct BuiltResolver {
    /// First snapshot; empty only when the lookup authoritatively is.
    /// Construction fails rather than serving a failure as empty.
    pub initial: Arc<Resolution>,
    /// Latest-value update stream. Receivers `borrow()` the current
    /// `Arc` without awaiting, so updates never block picks.
    pub watch: watch::Receiver<Arc<Resolution>>,
    task: Option<ResolverTask>,
    refresh: Option<Arc<Notify>>,
}

/// Publishes the later answers of a resolver from [`BuiltResolver::spawn`].
#[derive(Debug)]
pub struct ResolverUpdates {
    snapshots: watch::Sender<Arc<Resolution>>,
    refresh: Arc<Notify>,
}

impl ResolverUpdates {
    /// Replace the endpoints. New calls use them, and calls in progress on a
    /// removed address may finish. The generation is assigned here. An answer
    /// that equals the current one is ignored.
    ///
    /// After a failed lookup, publish nothing to keep the last answer.
    pub fn publish(&self, mut next: Resolution) {
        self.snapshots.send_if_modified(|current| {
            if current.same_endpoints(&next) && current.config == next.config {
                return false;
            }
            next.set_generation(current.generation().wrapping_add(1));
            *current = Arc::new(std::mem::replace(&mut next, Resolution::empty(0)));
            true
        });
    }

    /// Wait until the channel fails to connect to an address, which may mean
    /// that the last answer is out of date.
    ///
    /// Failures can repeat quickly, so bound how often you look up again.
    pub async fn refresh_requested(&self) {
        self.refresh.notified().await;
    }
}

impl core::fmt::Debug for BuiltResolver {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BuiltResolver")
            .field("initial", &self.initial)
            .field("refreshing", &self.task.is_some())
            .finish()
    }
}

impl BuiltResolver {
    /// A resolver that starts with `initial` and keeps `task` running to
    /// publish later answers. The task is stopped with the channel.
    ///
    /// Must be called on a Tokio runtime.
    #[must_use]
    pub fn spawn<F>(initial: Resolution, task: impl FnOnce(ResolverUpdates) -> F) -> Self
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let initial = Arc::new(initial);
        let (snapshots, watch) = watch::channel(Arc::clone(&initial));
        let refresh = Arc::new(Notify::new());
        let task = tokio::spawn(task(ResolverUpdates {
            snapshots,
            refresh: Arc::clone(&refresh),
        }));
        Self::refreshing(initial, watch, ResolverTask::new(task)).on_failure(refresh)
    }

    /// Notify `refresh` when the channel fails to connect to an address.
    pub(crate) fn on_failure(mut self, refresh: Arc<Notify>) -> Self {
        self.refresh = Some(refresh);
        self
    }

    /// A resolver with no refresh task (static schemes).
    #[must_use]
    pub fn once(initial: Arc<Resolution>) -> Self {
        let (_, watch) = watch::channel(Arc::clone(&initial));
        Self {
            initial,
            watch,
            task: None,
            refresh: None,
        }
    }

    /// A resolver that another owner feeds through `watch`.
    #[cfg(feature = "xds")]
    pub(crate) fn fed(initial: Arc<Resolution>, watch: watch::Receiver<Arc<Resolution>>) -> Self {
        Self {
            initial,
            watch,
            task: None,
            refresh: None,
        }
    }

    /// A resolver whose `task` publishes into `watch`.
    #[must_use]
    pub fn refreshing(
        initial: Arc<Resolution>,
        watch: watch::Receiver<Arc<Resolution>>,
        task: ResolverTask,
    ) -> Self {
        Self {
            initial,
            watch,
            task: Some(task),
            refresh: None,
        }
    }

    /// Split off the parts a channel holds: the update stream plus the
    /// task guards that keep refreshing (and adopting) alive.
    #[must_use]
    pub fn into_handle(self) -> ResolverHandle {
        ResolverHandle {
            watch: self.watch,
            tasks: self.task.into_iter().collect(),
            refresh: self.refresh,
        }
    }
}

/// The channel-held half of a built resolver.
#[derive(Debug)]
pub struct ResolverHandle {
    /// Update stream for dial-time snapshots (CH-02) and subchannels (CH-03+).
    pub watch: watch::Receiver<Arc<Resolution>>,
    #[allow(dead_code, reason = "task guards: dropping the handle aborts refresh")]
    tasks: Vec<ResolverTask>,
    refresh: Option<Arc<Notify>>,
}

impl ResolverHandle {
    /// Tell the resolver that an address could not be reached.
    pub(crate) fn request_refresh(&self) {
        if let Some(refresh) = &self.refresh {
            refresh.notify_one();
        }
    }

    /// Guard another channel-owned task (service-config adoption).
    pub(crate) fn guard(&mut self, task: ResolverTask) {
        self.tasks.push(task);
    }
}

/// A refresh task that aborts when its last owner drops, so no lookup
/// or timer outlives the channel (contract t7).
#[derive(Debug)]
pub struct ResolverTask {
    handle: tokio::task::JoinHandle<()>,
}

impl ResolverTask {
    /// Guard `handle`.
    #[must_use]
    pub fn new(handle: tokio::task::JoinHandle<()>) -> Self {
        Self { handle }
    }
}

impl Drop for ResolverTask {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[allow(
    clippy::disallowed_types,
    reason = "init-time factory registry; reads happen at resolver build, never across await"
)]
fn registry() -> &'static Mutex<HashMap<String, Arc<dyn ResolverFactory>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Arc<dyn ResolverFactory>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut map: HashMap<String, Arc<dyn ResolverFactory>> = HashMap::new();
        for factory in super::dns::factories()
            .into_iter()
            .chain(super::fixed::factories())
        {
            map.insert(factory.scheme().to_owned(), factory);
        }
        Mutex::new(map)
    })
}

/// Register a resolver factory for [`ResolverFactory::scheme`]. Call
/// during initialization, before connecting; re-registering a scheme
/// replaces its factory.
pub fn register_resolver_factory(factory: Arc<dyn ResolverFactory>) {
    if let Ok(mut guard) = registry().lock() {
        guard.insert(factory.scheme().to_ascii_lowercase(), factory);
    }
}

/// Build the resolver for `target` from the scheme registry.
pub async fn resolver_for(
    target: &ParsedTarget,
    config: &ResolverConfig,
) -> Result<BuiltResolver, Status> {
    match config.factory_for(&target.scheme) {
        Some(factory) => factory.build(target, config).await,
        None => Err(Status::invalid_argument(format!(
            "no resolver registered for scheme {:?}",
            target.scheme
        ))),
    }
}
