//! URI-keyed endpoint pools. Resolver address identity remains unchanged.

use super::*;
use crate::client::channel::{Endpoint as ClientEndpoint, balance_inputs, endpoint_tls};
use crate::lb::{KeyedPick, KeyedRoundRobin};

pub(crate) struct Route {
    id: usize,
    uri: http::Uri,
    /// Preserve the URI spelling, including a leading-zero port.
    authority: Authority,
    origin: Option<Arc<http::Uri>>,
    target: BalanceTarget,
    /// What the endpoint asked for, to notice a change.
    configured_tls: Option<ClientTls>,
    /// What connections use.
    tls: Option<ClientTls>,
    executor: crate::executor::TaskExecutor,
}

impl Route {
    pub(super) async fn dial(&self, config: &DialConfig) -> Result<Dialed, Status> {
        let limit = config.base.handshake_timeout();
        let dial = async {
            match &self.target {
                BalanceTarget::Tcp(host) => {
                    dial_tcp(host, config, self.tls.as_ref(), &self.executor).await
                }
                #[cfg(unix)]
                BalanceTarget::Unix(path) => {
                    let endpoint = Endpoint::Unix(path.clone());
                    super::connect::handshake_io(&endpoint, config, None, &self.executor).await
                }
            }
        };
        let result = tokio::time::timeout(limit, dial).await;
        super::connect::counted(
            config,
            result.unwrap_or_else(|_| {
                let message = format!("connect {}: timed out", self.describe());
                Err(Status::unavailable(message))
            }),
        )
    }

    pub(crate) fn request_authority(&self) -> &Authority {
        self.origin
            .as_deref()
            .and_then(http::Uri::authority)
            .unwrap_or(&self.authority)
    }

    pub(crate) fn request_scheme(&self) -> &http::uri::Scheme {
        let origin = self.origin.as_deref().and_then(http::Uri::scheme);
        origin.unwrap_or(if self.secure() {
            &http::uri::Scheme::HTTPS
        } else {
            &http::uri::Scheme::HTTP
        })
    }

    pub(crate) fn secure(&self) -> bool {
        self.tls.is_some()
    }

    fn describe(&self) -> String {
        match &self.target {
            BalanceTarget::Tcp(_) => self.uri.to_string(),
            #[cfg(unix)]
            BalanceTarget::Unix(path) => format!("unix:{}", path.display()),
        }
    }

    fn dial_name(&self) -> std::borrow::Cow<'_, str> {
        match &self.target {
            BalanceTarget::Tcp(host) => std::borrow::Cow::Borrowed(host),
            #[cfg(unix)]
            BalanceTarget::Unix(_) => std::borrow::Cow::Owned(self.describe()),
        }
    }

    /// Whether a connection for `input` could be one for this route.
    fn serves(&self, input: &BalanceInput) -> bool {
        self.executor.same_instance(&input.executor)
            && match (&self.configured_tls, &input.tls) {
                (None, None) => true,
                (Some(left), Some(right)) => left.same_instance(right),
                _ => false,
            }
    }
}

/// Two endpoints with the same key share one connection. The URI of a Unix
/// endpoint is the same for all of them, so its path counts too.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    uri: http::Uri,
    #[cfg(unix)]
    path: Option<PathBuf>,
}

impl Key {
    fn new(uri: &http::Uri, target: &BalanceTarget) -> Self {
        Self {
            uri: uri.clone(),
            #[cfg(unix)]
            path: match target {
                BalanceTarget::Tcp(_) => None,
                BalanceTarget::Unix(path) => Some(path.clone()),
            },
        }
    }
}

fn origin_identity(origin: Option<&http::Uri>) -> Option<(&str, &str)> {
    origin.and_then(|uri| Some((uri.scheme_str()?, uri.authority()?.as_str())))
}

#[derive(Default)]
struct Snapshot {
    ordered: Vec<Arc<Route>>,
    by_id: HashMap<usize, Arc<Route>>,
}

impl Snapshot {
    fn ids(&self) -> Vec<usize> {
        self.ordered.iter().map(|route| route.id).collect()
    }
}

type Entries = Arc<SlotTable<usize>>;

pub(crate) struct Balanced {
    // Request cancellation before releasing the channel's other state.
    task: Option<ResolverTask>,
    pub(super) display: &'static str,
    policy: Arc<KeyedRoundRobin<usize>>,
    current: watch::Receiver<Arc<Snapshot>>,
    entries: Entries,
}

/// Normalize full URI keys, preserving first position and last value.
fn snapshot(
    inputs: Vec<BalanceInput>,
    previous: &Snapshot,
    next_id: &mut usize,
) -> Result<Snapshot, Status> {
    let mut positions = HashMap::new();
    let mut ordered: Vec<BalanceInput> = Vec::with_capacity(inputs.len());
    for input in inputs {
        let key = Key::new(&input.uri, &input.target);
        match positions.get(&key).copied() {
            Some(index) => {
                let old = ordered
                    .get_mut(index)
                    .ok_or_else(|| Status::internal("balanced endpoint position disappeared"))?;
                *old = input;
            }
            None => {
                positions.insert(key, ordered.len());
                ordered.push(input);
            }
        }
    }
    let old: HashMap<_, _> = previous
        .ordered
        .iter()
        .map(|route| (Key::new(&route.uri, &route.target), route))
        .collect();
    let mut result = Snapshot::default();
    for input in ordered {
        let authority =
            input.uri.authority().cloned().ok_or_else(|| {
                Status::invalid_argument("balanced endpoint URI needs an authority")
            })?;
        let existing = old
            .get(&Key::new(&input.uri, &input.target))
            .copied()
            .filter(|route| route.serves(&input));
        // URI keys compare hostnames case-insensitively. A spelling-only
        // change can reuse the connection while updating the wire authority.
        let route = if let Some(route) = existing.filter(|route| {
            route.authority.as_str() == authority.as_str()
                && origin_identity(route.origin.as_deref())
                    == origin_identity(input.origin.as_deref())
        }) {
            Arc::clone(route)
        } else {
            let id = if let Some(route) = existing {
                route.id
            } else {
                let id = *next_id;
                *next_id = next_id.checked_add(1).ok_or_else(|| {
                    Status::resource_exhausted("balanced endpoint identity space exhausted")
                })?;
                id
            };
            let tls = match existing {
                Some(route) => route.tls.clone(),
                None => endpoint_tls(&input.uri, input.tls.clone())?,
            };
            Arc::new(Route {
                id,
                authority,
                uri: input.uri,
                origin: input.origin,
                target: input.target,
                configured_tls: input.tls,
                tls,
                executor: input.executor,
            })
        };
        result.by_id.insert(route.id, Arc::clone(&route));
        result.ordered.push(route);
    }
    Ok(result)
}

pub(in crate::client) async fn connect(
    endpoints: Vec<ClientEndpoint>,
    updates: Option<watch::Receiver<Vec<ClientEndpoint>>>,
    config: ChannelConfig,
) -> Result<Channel, Status> {
    // A watched list may fill up later, so only a fixed one must not be empty.
    if endpoints.is_empty() && updates.is_none() {
        return Err(Status::invalid_argument(
            "balance_list needs at least one endpoint",
        ));
    }
    let mut next_id = 1;
    let initial = Arc::new(snapshot(
        balance_inputs(&endpoints, &config, false)?,
        &Snapshot::default(),
        &mut next_id,
    )?);
    // Interceptors and credentials may rely on this for the whole life of
    // the channel, so later endpoints have to keep the promise.
    let secure = !initial.ordered.is_empty() && initial.ordered.iter().all(|r| r.secure());
    let policy = Arc::new(KeyedRoundRobin::new());
    policy.update(initial.ids()).await;
    let (publish, current) = watch::channel(Arc::clone(&initial));
    let entries: Entries = Arc::new(Mutex::new(HashMap::new()));
    let (display, authority) = if updates.is_some() {
        (
            "dns:///pbrs-endpoint-channel.invalid:443",
            "pbrs-endpoint-channel.invalid:443",
        )
    } else {
        (
            "dns:///pbrs-endpoint-list.invalid:443",
            "pbrs-endpoint-list.invalid:443",
        )
    };
    let channelz = crate::channelz::Registry::global_shared().register_channel(display, display);
    let channel_id = channelz.id();
    let task = match updates {
        Some(updates) => Some(ResolverTask::new(tokio::spawn(update_loop(
            updates,
            publish,
            initial,
            Arc::clone(&policy),
            Arc::clone(&entries),
            next_id,
            config,
            secure,
            channel_id,
        )))),
        None => {
            drop(publish);
            None
        }
    };
    let state = Arc::new(Balanced {
        display,
        policy,
        current,
        entries,
        task,
    });
    let shared = SharedServiceConfig::default();
    shared.set(ServiceConfig::parse(
        r#"{"loadBalancingConfig":[{"round_robin":{}}]}"#,
    )?);
    let channel = finish_channel(
        Endpoint::Balanced(state),
        Authority::from_static(authority),
        DialConfig::named(config, display, secure),
        None,
        Vec::new(),
        None,
        shared,
        channelz,
    );
    Ok(channel.with_local(|local| local.https = secure))
}

#[allow(
    clippy::too_many_arguments,
    reason = "one owned endpoint watch worker and its publication/drain state"
)]
async fn update_loop(
    mut updates: watch::Receiver<Vec<ClientEndpoint>>,
    publish: watch::Sender<Arc<Snapshot>>,
    mut previous: Arc<Snapshot>,
    policy: Arc<KeyedRoundRobin<usize>>,
    entries: Entries,
    mut next_id: usize,
    config: ChannelConfig,
    secure: bool,
    channel: crate::channelz::ChannelId,
) {
    while updates.changed().await.is_ok() {
        let endpoints = updates.borrow_and_update().clone();
        let next = match balance_inputs(&endpoints, &config, secure)
            .and_then(|inputs| snapshot(inputs, &previous, &mut next_id))
        {
            Ok(next) => Arc::new(next),
            Err(status) => {
                crate::channelz::Registry::global().trace_channel(
                    channel,
                    crate::channelz::TraceSeverity::Warning,
                    format!(
                        "Endpoint list update rejected; retaining last valid list: {}",
                        status.message()
                    ),
                );
                continue;
            }
        };
        if next.ordered.len() == previous.ordered.len()
            && next
                .ordered
                .iter()
                .zip(&previous.ordered)
                .all(|(next, previous)| Arc::ptr_eq(next, previous))
        {
            continue;
        }
        // Publish immutable routing metadata before making its identities
        // pickable. A late pick for a removed identity re-picks, never falling
        // back to the default executor or another entry's metadata.
        if publish.send(Arc::clone(&next)).is_err() {
            return;
        }
        let ids = next.ids();
        if ids != previous.ids() {
            policy.update(ids).await;
            let removed = {
                let mut slots = entries.lock().await;
                let old: Vec<_> = slots
                    .keys()
                    .filter(|id| !next.by_id.contains_key(id))
                    .copied()
                    .collect();
                old.into_iter().filter_map(|id| slots.remove(&id)).collect()
            };
            drain_entries(removed, config.age_grace()).await;
        }
        crate::channelz::Registry::global().trace_channel(
            channel,
            crate::channelz::TraceSeverity::Info,
            format!("Endpoint list updated: {} URI entries", next.ordered.len()),
        );
        previous = next;
    }
}

impl Balanced {
    pub(super) fn connected(&self) -> bool {
        table_connected(&self.entries)
    }

    pub(super) async fn discard(&self, route: &Route, generation: u64) -> Option<Displaced> {
        let entry = self.entries.lock().await.get(&route.id).cloned()?;
        discard_slot(&entry, generation).await
    }

    /// Do not hold a pending dial or backoff on a removed endpoint.
    /// Preserve the attempt across reorders and unrelated changes.
    async fn while_present<T>(
        &self,
        id: usize,
        work: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        if self.task.is_none() {
            return Some(work.await);
        }
        let mut changes = self.current.clone();
        tokio::pin!(work);
        loop {
            if !changes.borrow_and_update().by_id.contains_key(&id) {
                return None;
            }
            tokio::select! {
                biased;
                Ok(()) = changes.changed() => {}
                result = &mut work => return Some(result),
            }
        }
    }

    async fn acquire(
        &self,
        inner: &Arc<ChannelInner>,
        wait_for_ready: bool,
        observer: Option<&dyn LifecycleObserver>,
        health: Option<HealthDirective>,
    ) -> Result<LiveConn, Status> {
        let mut changes = self.policy.watch();
        let mut attempt = 0usize;
        loop {
            let id = match self.policy.pick().await {
                KeyedPick::Use(id) => id,
                KeyedPick::Wait => {
                    if !wait_for_ready {
                        return Err(Status::unavailable("balance: no ready endpoint"));
                    }
                    changes.changed().await.ok();
                    continue;
                }
                KeyedPick::Fail(status) => {
                    if !wait_for_ready {
                        return Err(status);
                    }
                    tokio::select! {
                        _ = changes.changed() => {}
                        () = tokio::time::sleep(Duration::from_millis(20)) => {}
                    }
                    continue;
                }
            };
            let route = self.current.borrow().by_id.get(&id).cloned();
            let Some(route) = route else {
                changes.changed().await.ok();
                continue;
            };
            let entry = {
                let mut entries = self.entries.lock().await;
                // Synchronize insertion with retirement. If a snapshot was
                // removed before this lock, do not recreate an orphan entry;
                // if removal races after the check, its reconciliation still
                // waits on this lock and will retire the inserted entry.
                if !self.current.borrow().by_id.contains_key(&id) {
                    None
                } else {
                    Some(Arc::clone(
                        entries.entry(id).or_insert_with(|| Arc::new(empty_slot())),
                    ))
                }
            };
            let Some(entry) = entry else {
                changes.changed().await.ok();
                continue;
            };
            let (send, (scaled, lease), generation, driver, socket) = {
                let slot = entry.lock().await;
                (
                    slot.send.clone(),
                    slot.start(inner),
                    slot.r#gen,
                    slot.stop.clone(),
                    socket_id_of(&slot),
                )
            };
            if let Some(send) = send {
                if let Ok(ready) = send.ready().await {
                    if self
                        .health_ok(inner, &entry, &route, &ready, &driver, health.as_ref())
                        .await
                    {
                        if scaled {
                            match inner
                                .place(scale::Site::balanced(&entry, generation, &route))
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
                            channelz_socket: socket,
                            route: ConnectionRoute::Balanced {
                                route,
                                generation,
                                added: None,
                            },
                        });
                    }
                    continue;
                }
            }
            if scaled && scale::promote(inner, &entry, generation, None).await {
                continue;
            }
            drop(lease);
            let Some(dials) = Dials::current(&mut *entry.lock().await, generation) else {
                continue;
            };
            let started = tokio::time::Instant::now();
            let limit = inner.dial.base.handshake_timeout();
            let dial = async {
                inner
                    .note_subchannel_dial_start(&entry, &route.dial_name())
                    .await;
                route.dial(&inner.dial).await
            };
            let Some((result, _place)) = self
                .while_present(id, dials.run(limit, dial))
                .await
                .flatten()
            else {
                attempt = 0;
                continue;
            };
            match result {
                Ok(dialed) => {
                    let mut slot = entry.lock().await;
                    // Removed entries cannot install a late handshake. URI
                    // replacements have a different id, so old RPC failures
                    // cannot discard the replacement's connection either.
                    if !self.current.borrow().by_id.contains_key(&id) || slot.r#gen != generation {
                        dialed.stop.send(true).ok();
                        continue;
                    }
                    let local = dialed.local_addr.clone();
                    let peer = dialed.peer_addr.clone();
                    let send = store_dialed(&mut slot, dialed);
                    slot.busy.get_or_insert_with(crate::keepalive::Busy::new);
                    let (scaled, lease) = slot.start(inner);
                    let driver = slot.stop.clone();
                    let generation = slot.r#gen;
                    let socket =
                        Some(inner.note_dial_ok(&mut slot, None, peer, local, route.secure()));
                    timers::arm(&mut slot, inner.dial.base, || {
                        timers::Owner::Entry(Arc::downgrade(&entry))
                    });
                    drop(slot);
                    self.policy.note_success(&id).await;
                    if let Some(observer) = observer {
                        if generation > 1 || attempt > 0 {
                            observer.on_reconnect(&ReconnectEvent {
                                target: self.display,
                                attempt: u32::try_from(attempt)
                                    .unwrap_or(u32::MAX)
                                    .saturating_add(1),
                                duration: started.elapsed(),
                                status: None,
                            });
                        }
                    }
                    if !self
                        .health_ok(inner, &entry, &route, &send, &driver, health.as_ref())
                        .await
                    {
                        continue;
                    }
                    if scaled {
                        match inner
                            .place(scale::Site::balanced(&entry, generation, &route))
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
                        channelz_socket: socket,
                        route: ConnectionRoute::Balanced {
                            route,
                            generation,
                            added: None,
                        },
                    });
                }
                Err(status) => {
                    let slot = entry.lock().await;
                    if !self.current.borrow().by_id.contains_key(&id) || slot.r#gen != generation {
                        continue;
                    }
                    self.policy.note_failure(&id, status.clone()).await;
                    inner.note_dial_err(Some(&slot), &status);
                    drop(slot);
                    if let Some(observer) = observer {
                        observer.on_reconnect(&ReconnectEvent {
                            target: self.display,
                            attempt: u32::try_from(attempt).unwrap_or(u32::MAX).saturating_add(1),
                            duration: started.elapsed(),
                            status: Some(status.code()),
                        });
                    }
                    if !wait_for_ready {
                        return Err(status);
                    }
                    let delay = WAIT_FOR_READY_BACKOFF_MS
                        .get(attempt)
                        .copied()
                        .unwrap_or(1000);
                    attempt = attempt.saturating_add(1);
                    let backoff = tokio::time::sleep(Duration::from_millis(delay));
                    if self.while_present(id, backoff).await.is_none() {
                        attempt = 0;
                    }
                }
            }
        }
    }

    async fn health_ok(
        &self,
        inner: &ChannelInner,
        entry: &Mutex<ConnSlot>,
        route: &Route,
        send: &backend::SendRequest,
        driver: &Option<watch::Sender<bool>>,
        directive: Option<&HealthDirective>,
    ) -> bool {
        let Some(directive) = directive else {
            return true;
        };
        let id = route.id;
        let Some(mut stop) = driver.as_ref().map(watch::Sender::subscribe) else {
            return true;
        };
        if !self.current.borrow().by_id.contains_key(&id) {
            return false;
        }
        let Some(pending) = admit_health_watch(&self.entries, &self.policy, &id, &stop).await
        else {
            return false;
        };
        if pending {
            let target = HealthTarget::Endpoint {
                policy: Arc::clone(&self.policy),
                id,
                secure: route.secure(),
            };
            spawn_health_watch(
                inner,
                &route.authority,
                target,
                send.clone(),
                stop.clone(),
                directive,
                watches::reserve(entry).await,
            );
        }
        let mut changes = self.policy.watch();
        loop {
            if *stop.borrow() || !self.current.borrow().by_id.contains_key(&id) {
                return false;
            }
            if let Some(signal) = self.policy.health_of(&id).await {
                return signal == HealthSignal::Healthy;
            }
            tokio::select! {
                changed = changes.changed() => { if changed.is_err() { return false; } }
                _ = stop.changed() => return false,
            }
        }
    }
}

#[inline(never)]
pub(super) fn acquire<'a>(
    inner: &'a Arc<ChannelInner>,
    state: &'a Arc<Balanced>,
    wait_for_ready: bool,
    observer: Option<&'a dyn LifecycleObserver>,
    health: Option<HealthDirective>,
) -> Pin<Box<impl Future<Output = Result<LiveConn, Status>> + 'a>> {
    Box::pin(state.acquire(inner, wait_for_ready, observer, health))
}
