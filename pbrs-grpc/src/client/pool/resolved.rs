//! Resolver-owned pickers. One driver applies the addresses and service
//! config from each snapshot, so a policy replacement starts fully primed.
//! RPC attempts retain the generation that chose their connection.
use super::{
    ChannelInner, ConnSlot, HealthDirective, LbPolicy, LbPolicyConfig, LifecycleObserver, LiveConn,
    Metadata, ResolverHandle, ResolverTask, RrTable, ServiceConfig, SharedServiceConfig, Status,
    drain_entries, empty_slot, ensure_default_policies_registered, first_registered_policy,
    instantiate, reconcile_rr,
};
use crate::channelz::{ChannelId, Registry, TraceSeverity};
use crate::resolver::{BuiltResolver, ResolvedAddress};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, watch};

pub(crate) struct ResolverPicker {
    pub(super) policy: LbPolicy,
    pub(super) table: RrTable,
    sticky: Option<Arc<Mutex<ConnSlot>>>,
}

impl ResolverPicker {
    fn new(config: &LbPolicyConfig) -> Result<Self, Status> {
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
        })
    }

    pub(super) async fn entry(&self, addr: &ResolvedAddress) -> Option<Arc<Mutex<ConnSlot>>> {
        if let Some(slot) = &self.sticky {
            return Some(Arc::clone(slot));
        }
        self.table.conns.lock().await.get(addr).cloned()
    }

    pub(crate) fn connected(&self) -> bool {
        let live = |slot: &Arc<Mutex<ConnSlot>>| slot.try_lock().map_or(true, |s| s.send.is_some());
        if let Some(slot) = &self.sticky {
            return live(slot);
        }
        self.table
            .conns
            .try_lock()
            .map_or(true, |slots| slots.values().any(live))
    }

    async fn retire(&self, grace: Duration) {
        if let Some(slot) = &self.sticky {
            drain_entries(vec![Arc::clone(slot)], grace).await;
        } else {
            reconcile_rr(&self.table, &[], grace).await;
        }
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

pub(super) async fn start(
    built: BuiltResolver,
    shared: SharedServiceConfig,
    channel_id: ChannelId,
    grace: Duration,
) -> Result<(watch::Receiver<Arc<ResolverPicker>>, ResolverHandle), Status> {
    ensure_default_policies_registered();
    let mut previous = Arc::clone(&built.initial);
    let mut adopted = previous.service_config().map(str::to_owned);
    let config = adopted
        .as_deref()
        .map(ServiceConfig::parse_for_resolver)
        .transpose()?;
    let mut selected = select(config.as_ref())?;
    let mut active = Arc::new(ResolverPicker::new(&selected)?);
    active.policy.update(previous.addresses().to_vec()).await;
    let name = if config
        .as_ref()
        .is_none_or(|cfg| cfg.lb_policies().is_empty())
    {
        "pick_first (default)"
    } else {
        selected.name()
    };
    Registry::global().trace_channel(
        channel_id,
        TraceSeverity::Info,
        format!(
            "Initial resolution: {} addresses (LB policy: {name})",
            previous.addresses().len()
        ),
    );
    if let Some(config) = config {
        shared.set(config);
    }
    let mut handle = built.into_handle();
    let (publish, picker) = watch::channel(Arc::clone(&active));
    let mut updates = handle.watch.clone();
    if updates.has_changed().is_err() && Arc::ptr_eq(&previous, &updates.borrow()) {
        return Ok((picker, handle));
    }
    handle.guard(ResolverTask::new(tokio::spawn(async move {
        while updates.changed().await.is_ok() {
            let snapshot = updates.borrow_and_update().clone();
            let addrs = snapshot.addresses();
            // A21: a missing or unusable document preserves both the last
            // method config and the picker. Its address update still applies.
            let next = snapshot
                .service_config()
                .filter(|json| Some(*json) != adopted.as_deref())
                .and_then(|json| {
                    let config = ServiceConfig::parse_for_resolver(json).ok()?;
                    let choice = select(Some(&config)).ok()?;
                    let replacement = (choice != selected)
                        .then(|| ResolverPicker::new(&choice))
                        .transpose()
                        .ok()?;
                    Some((json, config, choice, replacement))
                });
            // A caller that observes the new method config must also see
            // the new address list, even when the policy is unchanged.
            if let Some((_, _, _, Some(fresh))) = &next {
                fresh.policy.update(addrs.to_vec()).await;
            } else if addrs != previous.addresses() {
                active.policy.update(addrs.to_vec()).await;
                reconcile_rr(&active.table, addrs, grace).await;
            }
            if let Some((json, config, choice, replacement)) = next {
                if let Some(fresh) = replacement {
                    let old = std::mem::replace(&mut active, Arc::new(fresh));
                    selected = choice;
                    // Wake pending picks only after publishing both changes.
                    publish.send_modify(|current| {
                        *current = Arc::clone(&active);
                        shared.set(config);
                    });
                    old.retire(grace).await;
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
    Native(&'a Metadata),
    #[cfg(feature = "tonic")]
    Headers(&'a http::HeaderMap),
}

impl RequestMetadata<'_> {
    fn hash(self, policy: &LbPolicy) -> Option<u64> {
        match self {
            Self::Native(md) => policy.request_hash(md),
            #[cfg(feature = "tonic")]
            Self::Headers(headers) => {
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
}

/// Keep resolver state out of the direct channel's future. Restart only
/// pending acquisitions on a switch. A closed watch is a static picker.
#[inline(never)]
pub(super) fn acquire<'a>(
    inner: &'a Arc<ChannelInner>,
    picker: &'a watch::Receiver<Arc<ResolverPicker>>,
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
        };
        let mut changes = picker.clone();
        loop {
            let current = changes.borrow_and_update().clone();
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
