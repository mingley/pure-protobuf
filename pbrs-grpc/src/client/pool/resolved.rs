//! Resolver-owned pickers. One driver applies the addresses and service
//! config from each snapshot, so a policy replacement starts fully primed.
//! RPC attempts retain the generation that chose their connection.
use super::{
    AttemptLoad, ChannelInner, ConnSlot, ConnectionRoute, HealthDirective, LbPolicy,
    LbPolicyConfig, LifecycleObserver, LiveConn, Metadata, ResolverHandle, ResolverTask, RrTable,
    Selection, ServiceConfig, SharedServiceConfig, Status, empty_slot,
    ensure_default_policies_registered, first_registered_policy, instantiate, retire_slot,
    spawn_handoff_drain,
};
use crate::channelz::{ChannelId, Connectivity, Registry, TraceSeverity};
use crate::resolver::{
    BuiltResolver, ConfigUpdate, Resolution, ResolvedAddress, ServiceConfigFallback,
};
use crate::short_lock::Mutex;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
#[cfg(feature = "xds")]
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::watch;

/// No picker is published while waiting for a usable first DNS config.
pub(crate) type PickerWatch = watch::Receiver<Option<Arc<ResolverPicker>>>;

pub(crate) struct ResolverPicker {
    pub(super) policy: LbPolicy,
    pub(super) table: RrTable,
    sticky: Option<Arc<Mutex<ConnSlot>>>,
    /// The other addresses of endpoints that have any, by the first. Locked
    /// after a slot, and only to dial or to apply a snapshot.
    alternates: Mutex<Option<Arc<Alternates>>>,
    pub(super) scope: Option<Arc<crate::metrics::Scope>>,
}

type Alternates = HashMap<ResolvedAddress, Vec<ResolvedAddress>>;

impl ResolverPicker {
    pub(super) fn new(config: &LbPolicyConfig) -> Result<Self, Status> {
        let policy = instantiate(config).map_err(|_| {
            Status::invalid_argument(format!(
                "loadBalancingConfig selected {:?}, which has no runtime in this build",
                config.name()
            ))
        })?;
        Ok(Self {
            sticky: matches!(policy, LbPolicy::PickFirst(_)).then(|| Arc::new(empty_slot())),
            policy,
            table: RrTable::new(),
            alternates: Mutex::new(None),
            scope: None,
        })
    }

    pub(super) fn connected(&self) -> bool {
        match &self.sticky {
            Some(slot) => super::slot_connected(slot),
            None => super::table_connected(&self.table.conns),
        }
    }

    /// Give the policy its endpoints. Returns whether other addresses of an
    /// endpoint changed.
    pub(super) async fn apply(&self, snapshot: &Resolution) -> bool {
        {
            let _scope = crate::metrics::enter(self.scope.as_ref());
            self.policy.apply(snapshot).await;
        }
        let next: Alternates = snapshot
            .endpoints()
            .into_iter()
            .flatten()
            .filter(|endpoint| !endpoint.alternates.is_empty())
            .map(|endpoint| (endpoint.address.clone(), endpoint.alternates.clone()))
            .collect();
        let mut current = self.alternates.lock().await;
        let changed = match &*current {
            Some(current) => **current != next,
            None => !next.is_empty(),
        };
        *current = (!next.is_empty()).then(|| Arc::new(next));
        changed
    }

    /// Put the other addresses of each endpoint after its first.
    pub(super) async fn with_alternates(&self, plan: Vec<ResolvedAddress>) -> Vec<ResolvedAddress> {
        let Some(alternates) = self.alternates.lock().await.clone() else {
            return plan;
        };
        let mut all = Vec::with_capacity(plan.len());
        for address in plan {
            let others = alternates.get(&address);
            all.push(address);
            all.extend(others.into_iter().flatten().cloned());
        }
        all
    }

    /// The endpoint in `primaries` that has the address `winner`. `None` if a
    /// newer snapshot took it away.
    pub(super) async fn primary_of(
        &self,
        primaries: &[ResolvedAddress],
        winner: &ResolvedAddress,
    ) -> Option<ResolvedAddress> {
        if primaries.contains(winner) {
            return Some(winner.clone());
        }
        let alternates = self.alternates.lock().await.clone()?;
        let has = |primary: &&ResolvedAddress| {
            alternates
                .get(*primary)
                .is_some_and(|others| others.contains(winner))
        };
        primaries.iter().find(has).cloned()
    }

    /// Whether the connection in `slot` still goes to its endpoint.
    pub(super) async fn reachable(&self, slot: &ConnSlot) -> bool {
        let (Some(primary), Some(alternate)) = (&slot.address, &slot.alternate) else {
            return true;
        };
        let primary = std::slice::from_ref(primary);
        self.primary_of(primary, alternate).await.is_some()
    }

    /// Return whether a pending connection attempt may need a new pick.
    pub(super) async fn refresh(&self, snapshot: &Resolution, grace: Duration) -> bool {
        let addrs = snapshot.addresses();
        let Some(sticky) = &self.sticky else {
            return super::reconcile_rr(self, snapshot, grace).await;
        };
        let mut slot = sticky.lock().await;
        if self.apply(snapshot).await {
            // Added connections can go to any of the addresses.
            if let Some(scale) = slot.scale.take() {
                scale.close(grace).await;
            }
        }
        let gone = slot
            .address
            .as_ref()
            .is_some_and(|addr| !addrs.contains(addr));
        if gone || !self.reachable(&slot).await {
            if !gone {
                slot.clear_health(&self.policy).await;
            }
            slot.address = None;
            slot.alternate = None;
            slot.health_watch = None;
            if let Some(scale) = slot.scale.take() {
                scale.close(grace).await;
            }
            let old = retire_slot(&mut slot);
            drop(slot);
            if let Some(old) = old {
                spawn_handoff_drain(old, grace);
            }
        }
        // A pending pick-first race can be dialing any address in its plan.
        true
    }
}

fn select(config: Option<&ServiceConfig>) -> Result<LbPolicyConfig, Status> {
    let policies = config.map_or(&[][..], ServiceConfig::lb_policies);
    if policies.is_empty() {
        return Ok(LbPolicyConfig::PickFirst {
            shuffle_address_list: false,
        });
    }
    first_registered_policy(policies)
        .cloned()
        .ok_or_else(|| Status::invalid_argument("loadBalancingConfig lists no registered policy"))
}

struct Initial {
    json: Option<String>,
    config: Option<ServiceConfig>,
    choice: LbPolicyConfig,
    picker: ResolverPicker,
}

impl Initial {
    fn prepare(json: Option<&str>) -> Result<Self, Status> {
        let config = json.map(ServiceConfig::parse_for_resolver).transpose()?;
        let choice = select(config.as_ref())?;
        let picker = ResolverPicker::new(&choice)?;
        Ok(Self {
            json: json.map(str::to_owned),
            config,
            choice,
            picker,
        })
    }

    fn resolve(
        snapshot: &Resolution,
        recovery: Option<&ServiceConfigFallback>,
    ) -> Result<Option<Self>, Status> {
        // Validate caller input even when the first DNS answer overrides it.
        // Never silently substitute an implicit empty config for invalid DNS.
        let fallback = recovery
            .and_then(|r| r.default.as_deref())
            .map(|json| Self::prepare(Some(json)))
            .transpose()?;
        if snapshot.invalid_service_config_choice()
            || (snapshot.service_config().is_none() && fallback.is_some())
        {
            return Ok(fallback);
        }
        match Self::prepare(snapshot.service_config()) {
            Ok(initial) => Ok(Some(initial)),
            Err(_) if recovery.is_some() => Ok(fallback),
            Err(error) => Err(error),
        }
    }
}

pub(super) async fn start(
    built: BuiltResolver,
    shared: SharedServiceConfig,
    channel_id: ChannelId,
    grace: Duration,
    recovery: Option<ServiceConfigFallback>,
    scope: &Arc<crate::metrics::Scope>,
) -> Result<(PickerWatch, ResolverHandle), Status> {
    ensure_default_policies_registered();
    let mut previous = Arc::clone(&built.initial);
    let mut initial = Initial::resolve(&previous, recovery.as_ref())?;
    if let Some(initial) = &mut initial {
        initial.picker.scope = Some(Arc::clone(scope));
    }
    let scope = Arc::clone(scope);
    let mut chosen = initial.as_ref().map(|initial| initial.choice.clone());
    let (mut active, mut adopted) = if let Some(initial) = initial {
        initial.picker.apply(&previous).await;
        if let Some(config) = initial.config {
            shared.set(config);
        }
        Registry::global().trace_channel(
            channel_id,
            TraceSeverity::Info,
            format!(
                "Initial resolution: {} addresses (LB policy: {})",
                previous.addresses().len(),
                initial.choice.name()
            ),
        );
        (Some(Arc::new(initial.picker)), initial.json)
    } else {
        Registry::global().set_channel_state(channel_id, Connectivity::TransientFailure);
        Registry::global().trace_channel(
            channel_id,
            TraceSeverity::Warning,
            "Invalid initial DNS service config, waiting for refresh".to_owned(),
        );
        (None, None)
    };
    let mut handle = built.into_handle();
    let default = recovery.and_then(|r| r.default);
    let (publish, picker) = watch::channel(active.clone());
    let mut updates = handle.watch.clone();
    if updates.has_changed().is_err() && Arc::ptr_eq(&previous, &updates.borrow()) {
        return Ok((picker, handle));
    }
    handle.guard(ResolverTask::new(tokio::spawn(async move {
        while updates.changed().await.is_ok() {
            let snapshot = updates.borrow_and_update().clone();
            let addrs = snapshot.addresses();
            // Only a successful answer with no choice resets the default.
            // An address-only update cannot unblock a failed startup.
            let json = match &snapshot.config {
                ConfigUpdate::UseDefault => Some(default.as_deref().unwrap_or("{}")),
                _ => snapshot.service_config(),
            };
            let parsed = json
                .filter(|json| Some(*json) != adopted.as_deref())
                .and_then(|json| {
                    let config = ServiceConfig::parse_for_resolver(json).ok()?;
                    let choice = select(Some(&config)).ok()?;
                    Some((json, config, choice))
                });
            let next = match parsed {
                None => None,
                Some((json, config, choice)) if chosen.as_ref() == Some(&choice) => {
                    Some((json, config, None))
                }
                Some((json, config, choice)) => {
                    let in_place = match &active {
                        Some(active) => active.policy.reconfigure(&choice, &snapshot).await,
                        None => false,
                    };
                    if in_place {
                        chosen = Some(choice);
                        Some((json, config, None))
                    } else if let Ok(mut fresh) = ResolverPicker::new(&choice) {
                        fresh.scope = Some(Arc::clone(&scope));
                        chosen = Some(choice);
                        Some((json, config, Some(fresh)))
                    } else {
                        None
                    }
                }
            };
            // A caller that observes the new method config must also see
            // the new address list, even when the policy is unchanged.
            let repick = if let Some((_, _, Some(fresh))) = &next {
                fresh.apply(&snapshot).await;
                false
            } else if let Some(active) = active
                .as_ref()
                .filter(|_| !snapshot.same_endpoints(&previous))
            {
                active.refresh(&snapshot, grace).await
            } else {
                false
            };
            if let Some((json, config, replacement)) = next {
                if let Some(fresh) = replacement {
                    let old = active.replace(Arc::new(fresh));
                    if old.is_none() {
                        Registry::global().set_channel_state(channel_id, Connectivity::Idle);
                    }
                    // Wake pending picks only after publishing both changes.
                    publish.send_modify(|current| {
                        *current = active.clone();
                        shared.set(config);
                    });
                    if let Some(old) = old {
                        old.refresh(&Resolution::empty(0), grace).await;
                    }
                } else {
                    shared.set(config);
                }
                adopted = Some(json.to_owned());
                Registry::global().trace_channel(
                    channel_id,
                    TraceSeverity::Info,
                    "Service config changed (adopted new document)".to_owned(),
                );
            }
            if repick {
                // A removed peer may never complete its HTTP/2 handshake.
                // Only pending acquisitions watch this signal.
                publish.send_modify(|_| {});
            }
            trace_change(channel_id, previous.addresses().len(), addrs.len());
            previous = snapshot;
        }
    })));
    Ok((picker, handle))
}

fn trace_change(channel_id: ChannelId, prev: usize, count: usize) {
    if prev == count {
        return;
    }
    let (severity, message) = if prev == 0 {
        (
            TraceSeverity::Info,
            format!("Address list repopulated: {count} addresses"),
        )
    } else if count == 0 {
        (
            TraceSeverity::Warning,
            "Address list emptied: 0 addresses".to_owned(),
        )
    } else {
        (
            TraceSeverity::Info,
            format!("Address list updated: {count} addresses (was {prev})"),
        )
    };
    Registry::global().trace_channel(channel_id, severity, message);
}

/// Recompute a ring hash if the picker changes while admission is pending.
/// The Tower bridge only converts headers for policies that need them.
#[derive(Clone, Copy)]
pub(crate) enum RequestMetadata<'a> {
    Native {
        path: &'a str,
        metadata: &'a Metadata,
    },
    #[cfg(feature = "tonic")]
    Headers {
        path: &'a str,
        headers: &'a http::HeaderMap,
    },
    /// The xDS route already hashed the request if its policy needs that.
    #[cfg(feature = "xds")]
    Routed {
        path: &'a str,
        metadata: &'a Metadata,
        routed: &'a crate::xds::Routed,
    },
}

impl RequestMetadata<'_> {
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::Native { path, .. } => path,
            #[cfg(feature = "tonic")]
            Self::Headers { path, .. } => path,
            #[cfg(feature = "xds")]
            Self::Routed { path, .. } => path,
        }
    }

    pub(crate) fn metadata(&self) -> std::borrow::Cow<'_, Metadata> {
        match self {
            Self::Native { metadata, .. } => std::borrow::Cow::Borrowed(metadata),
            #[cfg(feature = "tonic")]
            Self::Headers { headers, .. } => {
                std::borrow::Cow::Owned(Metadata::from_headers(headers))
            }
            #[cfg(feature = "xds")]
            Self::Routed { metadata, .. } => std::borrow::Cow::Borrowed(metadata),
        }
    }

    /// Whether the call has metadata under a name that is not binary.
    pub(crate) fn has_header(&self, name: &str) -> bool {
        match self {
            Self::Native { metadata, .. } => metadata.get(name).is_some(),
            #[cfg(feature = "tonic")]
            Self::Headers { headers, .. } => headers.contains_key(name),
            #[cfg(feature = "xds")]
            Self::Routed { metadata, .. } => metadata.get(name).is_some(),
        }
    }

    fn hash(self, policy: &LbPolicy) -> Option<u64> {
        match self {
            Self::Native { metadata, .. } => policy.request_hash(metadata),
            #[cfg(feature = "xds")]
            Self::Routed {
                metadata, routed, ..
            } => {
                // A policy that names a header itself comes first (A76).
                let hash = routed.hash?;
                Some(policy.request_hash(metadata).unwrap_or(hash))
            }
            #[cfg(feature = "tonic")]
            Self::Headers { headers, .. } => {
                if !policy.uses_request_hash() {
                    return None;
                }
                policy.request_hash(&Metadata::from_headers(headers))
            }
        }
    }
}

/// Options that stay fixed across picker changes for one pending RPC.
#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    pub(super) display: &'a str,
    pub(super) wait_for_ready: bool,
    pub(super) observer: Option<&'a dyn LifecycleObserver>,
    pub(super) health: Option<&'a HealthDirective>,
    pub(super) request: Option<RequestMetadata<'a>>,
    #[cfg(feature = "xds")]
    pub(super) routed: Option<&'a crate::xds::Routed>,
}

#[cfg(feature = "xds")]
impl<'a> RequestMetadata<'a> {
    /// The session the call belongs to.
    pub(crate) fn session(self) -> Option<&'a crate::xds::Affinity> {
        match self {
            Self::Routed { routed, .. } => routed.session.as_deref(),
            _ => None,
        }
    }
}

impl<'a> Call<'a> {
    /// No RPC, only a connection.
    pub(super) fn connect(display: &'a str) -> Self {
        Self {
            display,
            wait_for_ready: false,
            observer: None,
            health: None,
            request: None,
            #[cfg(feature = "xds")]
            routed: None,
        }
    }
}

impl Call<'_> {
    /// How the attempt gets back to its connection.
    pub(super) fn route(
        &self,
        address: &ResolvedAddress,
        entry: &Arc<Mutex<ConnSlot>>,
        generation: u64,
    ) -> Result<ConnectionRoute, Status> {
        let entry = Arc::downgrade(entry);
        self.rename(address, ConnectionRoute::Resolved { entry, generation })
    }

    /// Attach the endpoint's own name (A81) to a resolved route, which may
    /// lead to a connection added at the stream limit (A105).
    pub(super) fn rename(
        &self,
        address: &ResolvedAddress,
        route: ConnectionRoute,
    ) -> Result<ConnectionRoute, Status> {
        #[cfg(feature = "xds")]
        if let (Some(routed), ConnectionRoute::Resolved { entry, generation }) =
            (self.routed, &route)
        {
            if let Some(authority) = routed.authority(address)? {
                return Ok(ConnectionRoute::Named(Box::new(super::NamedRoute {
                    entry: Weak::clone(entry),
                    generation: *generation,
                    authority,
                })));
            }
        }
        #[cfg(not(feature = "xds"))]
        let _ = address;
        Ok(route)
    }

    /// The backend of the call's session cannot be reached.
    pub(super) fn lost(&self) {
        #[cfg(feature = "xds")]
        if let Some(session) = self.routed.and_then(|routed| routed.session.as_ref()) {
            session.give_up();
        }
    }

    /// Occupancy for an attempt on `address`, which starts now.
    pub(super) fn load(
        &self,
        inner: &ChannelInner,
        address: &ResolvedAddress,
        selection: Selection<'_>,
    ) -> AttemptLoad {
        #[cfg(feature = "xds")]
        let selection = {
            let mut selection = selection;
            selection.reports.load = self.routed.and_then(|routed| routed.count(address));
            if self.routed.is_some() && self.observer.is_some() {
                let subchannel = inner.dial.subchannel.as_ref();
                selection.reports.place = subchannel.map(|s| s.scope().place(Some(address)));
            }
            selection
        };
        #[cfg(not(feature = "xds"))]
        let _ = (inner, address);
        AttemptLoad::selected(selection)
    }
}

/// Keep resolver state out of the direct channel's future. Restart only
/// pending acquisitions on a switch. A closed watch is a static picker.
#[inline(never)]
pub(super) fn acquire<'a>(
    inner: &'a Arc<ChannelInner>,
    picker: &'a PickerWatch,
    display: &'a str,
    wait_for_ready: bool,
    observer: Option<&'a dyn LifecycleObserver>,
    health: Option<HealthDirective>,
    metadata: Option<RequestMetadata<'a>>,
) -> Pin<Box<impl Future<Output = Result<LiveConn, Status>> + 'a>> {
    Box::pin(async move {
        let call = Call {
            display,
            wait_for_ready,
            observer,
            health: health.as_ref(),
            request: metadata,
            #[cfg(feature = "xds")]
            routed: match metadata {
                Some(RequestMetadata::Routed { routed, .. }) => Some(routed),
                _ => None,
            },
        };
        let mut changes = picker.clone();
        loop {
            let Some(current) = changes.borrow_and_update().clone() else {
                if !wait_for_ready || changes.changed().await.is_err() {
                    return Err(Status::unavailable(
                        "waiting for a valid DNS service config",
                    ));
                }
                continue;
            };
            let attempt = async {
                match (&current.policy, &current.sticky) {
                    (LbPolicy::PickFirst(policy), Some(slot)) => {
                        inner.acquire_sticky(&current, policy, slot, call).await
                    }
                    _ => {
                        let hash = metadata.and_then(|md| md.hash(&current.policy));
                        inner.acquire_address(&current, hash, call).await
                    }
                }
            };
            tokio::select! {
                biased;
                Ok(()) = changes.changed() => continue,
                result = attempt => return result,
            }
        }
    })
}
