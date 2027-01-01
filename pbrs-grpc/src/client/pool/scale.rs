//! More connections to one backend while its stream limit is reached (A105).
//!
//! The connection in the backend's [`ConnSlot`] stays the first choice. A
//! call that finds every connection full waits here instead of in HTTP/2, so
//! it can use whichever connection has room first. Waiting calls start one
//! dial at a time, up to the configured number of connections. Connections
//! that were added close again once they have been idle.

use super::*;
pub(crate) use line::Line;
use tokio::sync::oneshot;
use tokio::time::Instant;

mod line;

/// How long an added connection may sit idle without a configured limit.
const IDLE: Duration = Duration::from_secs(30);

/// Finished calls, new connections and closed ones wake waiting calls at
/// once. A peer that raises its limit, or a config that allows more
/// connections, is noticed after this long.
const RECHECK: Duration = Duration::from_secs(1);

/// The added connections of one backend, and the calls that wait for one.
#[derive(Default)]
pub(crate) struct Scale {
    state: Mutex<State>,
    line: Arc<Line>,
}

#[derive(Default)]
struct State {
    /// Oldest first.
    extras: Vec<Arc<Mutex<ConnSlot>>>,
    /// Dropping this cancels the dial.
    dial: Option<oneshot::Sender<()>>,
    failures: u32,
    retry_at: Option<Instant>,
    /// The backend is gone.
    closed: bool,
}

/// The backend that a call was assigned to.
pub(super) enum Site<'a> {
    /// Every slot of a direct channel.
    Direct,
    Resolved {
        entry: &'a Arc<Mutex<ConnSlot>>,
        generation: u64,
        picker: &'a ResolverPicker,
        address: &'a ResolvedAddress,
        display: &'a str,
    },
    Balanced {
        entry: &'a Arc<Mutex<ConnSlot>>,
        generation: u64,
        route: &'a Arc<balanced::Route>,
    },
}

/// Everything a dial needs once its call has gone.
enum Dialer {
    Direct(Endpoint, crate::executor::TaskExecutor),
    Resolved(String, Vec<ResolvedAddress>),
    Balanced(Arc<balanced::Route>),
}

#[allow(clippy::large_enum_variant, reason = "matched as soon as it returns")]
enum Take {
    Ready(LiveConn),
    Full,
    Dead,
}

#[allow(clippy::large_enum_variant, reason = "matched as soon as it returns")]
enum Found {
    Ready(LiveConn),
    Full,
    /// The backend's own slot needs a connection first.
    Redial(usize),
}

/// Start a stream on `slot` if its connection has room for one. The caller
/// holds the slot, so the connection cannot retire in between.
fn take(slot: &ConnSlot, line: &Arc<Line>, route: ConnectionRoute) -> Take {
    let (Some(mut send), Some(busy)) = (slot.send.clone(), &slot.busy) else {
        return Take::Dead;
    };
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    if matches!(send.poll_ready(&mut cx), Poll::Ready(Err(_))) {
        return Take::Dead;
    }
    busy.tell(line);
    let Some(lease) = busy.try_start(send.current_max_send_streams()) else {
        return Take::Full;
    };
    Take::Ready(LiveConn {
        send,
        load: AttemptLoad::None,
        lease: Some(lease),
        driver: slot.stop.clone(),
        channelz_socket: socket_id_of(slot),
        route,
    })
}

impl ChannelInner {
    /// Connections that one backend may have. More than one turns scaling on.
    pub(super) fn connection_cap(&self) -> usize {
        let config = &self.dial.base;
        match self.connections.load(Ordering::Relaxed) {
            0 => config.connections_per_subchannel(),
            n => n.min(config.connections_per_subchannel_limit()),
        }
    }

    /// A place on one of the site's connections, after waiting for room if
    /// all are full. `Err` names the direct slot that needs a dial. For other
    /// sites it means that the pick is out of date.
    #[inline(never)]
    pub(super) fn place<'a>(
        self: &'a Arc<Self>,
        site: Site<'a>,
    ) -> Pin<Box<impl Future<Output = Result<LiveConn, usize>> + 'a>> {
        Box::pin(async move {
            let scale = match &site {
                Site::Direct => match &self.scale {
                    Some(scale) => Arc::clone(scale),
                    None => return Err(0),
                },
                Site::Resolved {
                    entry, generation, ..
                }
                | Site::Balanced {
                    entry, generation, ..
                } => {
                    let mut slot = entry.lock().await;
                    if slot.r#gen != *generation {
                        return Err(0);
                    }
                    Arc::clone(slot.scale.get_or_insert_with(Arc::default))
                }
            };
            scale.place(self, &site).await
        })
    }
}

impl Scale {
    async fn place(
        self: &Arc<Self>,
        inner: &Arc<ChannelInner>,
        site: &Site<'_>,
    ) -> Result<LiveConn, usize> {
        if self.line.is_empty() {
            match self.find(inner, site).await {
                Found::Ready(conn) => return Ok(conn),
                Found::Redial(slot) => return Err(slot),
                Found::Full => {}
            }
        }
        // Leaving, also by being dropped, lets the next call look.
        let ticket = self.line.join();
        loop {
            // Room that is made after this is seen by the next round.
            if ticket.may_look() {
                match self.find(inner, site).await {
                    Found::Ready(conn) => return Ok(conn),
                    Found::Redial(slot) => return Err(slot),
                    Found::Full => {}
                }
            }
            let wait = self.grow(inner, site).await;
            tokio::time::timeout(wait, ticket.woken.notified())
                .await
                .ok();
        }
    }

    async fn find(&self, inner: &ChannelInner, site: &Site<'_>) -> Found {
        let mut redial = None;
        match site {
            Site::Direct => {
                let first = inner.pick().unwrap_or(0);
                let count = inner.slots.len();
                for offset in 0..count {
                    let index = (first + offset) % count;
                    let (Some(slot), Some(load)) = (inner.slots.get(index), inner.loads.get(index))
                    else {
                        continue;
                    };
                    let slot = slot.lock().await;
                    let route = ConnectionRoute::Direct {
                        index,
                        generation: slot.r#gen,
                    };
                    match take(&slot, &self.line, route) {
                        Take::Ready(mut conn) => {
                            let limit = conn.send.current_max_send_streams();
                            conn.load = AttemptLoad::direct(load.start(limit));
                            return Found::Ready(conn);
                        }
                        Take::Full => {}
                        Take::Dead => redial = redial.or(Some(index)),
                    }
                }
            }
            Site::Resolved {
                entry, generation, ..
            }
            | Site::Balanced {
                entry, generation, ..
            } => {
                let slot = entry.lock().await;
                if slot.r#gen != *generation {
                    return Found::Redial(0);
                }
                match take(&slot, &self.line, site.route(entry, slot.r#gen, false)) {
                    Take::Ready(conn) => return Found::Ready(conn),
                    Take::Full => {}
                    Take::Dead => return Found::Redial(0),
                }
            }
        }
        let mut state = self.state.lock().await;
        if state.closed {
            return Found::Redial(0);
        }
        let mut index = 0;
        while let Some(extra) = state.extras.get(index) {
            let mut slot = extra.lock().await;
            match take(&slot, &self.line, site.route(extra, slot.r#gen, true)) {
                Take::Ready(conn) => return Found::Ready(conn),
                Take::Full => index += 1,
                Take::Dead => {
                    let old = retire_slot(&mut slot);
                    drop(slot);
                    inner.retire(old);
                    state.extras.remove(index);
                }
            }
        }
        redial.map_or(Found::Full, Found::Redial)
    }

    /// Dial one more connection if that is allowed now. Returns how long to
    /// wait for a signal before looking again.
    async fn grow(self: &Arc<Self>, inner: &Arc<ChannelInner>, site: &Site<'_>) -> Duration {
        let dialer = match site {
            Site::Direct => Dialer::Direct(inner.endpoint.clone(), inner.executor.clone()),
            Site::Resolved {
                picker,
                address,
                display,
                ..
            } => Dialer::Resolved(
                (*display).to_owned(),
                picker.with_alternates(vec![(*address).clone()]).await,
            ),
            Site::Balanced { route, .. } => Dialer::Balanced(Arc::clone(route)),
        };
        let own = if matches!(site, Site::Direct) {
            inner.slots.len()
        } else {
            1
        };
        let parent = site.parent(inner).await;
        let mut state = self.state.lock().await;
        let full = own.saturating_add(state.extras.len()) >= inner.connection_cap();
        if full || state.closed || state.dial.is_some() || !inner.endpoint.can_redial() {
            return RECHECK;
        }
        if let Some(wait) = state
            .retry_at
            .map(|at| at.saturating_duration_since(Instant::now()))
            .filter(|wait| !wait.is_zero())
        {
            return wait.min(RECHECK);
        }
        let (cancel, mut cancelled) = oneshot::channel();
        state.dial = Some(cancel);
        drop(state);
        let (scale, channel) = (Arc::downgrade(self), Arc::downgrade(inner));
        let (dial, tls) = (inner.dial.clone(), inner.tls.clone());
        let secure = match &dialer {
            Dialer::Balanced(route) => route.secure(),
            _ => tls.is_some(),
        };
        drop(tokio::spawn(async move {
            let limit = dial.base.handshake_timeout();
            let connect = tokio::time::timeout(limit, dialer.dial(&dial, tls.as_ref()));
            let result = tokio::select! {
                biased;
                _ = &mut cancelled => return,
                result = connect => result
                    .unwrap_or_else(|_| Err(Status::unavailable("connection attempt timed out"))),
            };
            let (Some(scale), Some(channel)) = (scale.upgrade(), channel.upgrade()) else {
                if let Ok((_, dialed)) = result {
                    dialed.stop.send(true).ok();
                }
                return;
            };
            scale.finish(&channel, parent, secure, result).await;
        }));
        RECHECK
    }

    async fn finish(
        &self,
        inner: &ChannelInner,
        parent: crate::channelz::SocketParent,
        secure: bool,
        result: Result<(Option<ResolvedAddress>, Dialed), Status>,
    ) {
        let mut state = self.state.lock().await;
        state.dial = None;
        match result {
            Ok((_, dialed)) if state.closed => {
                dialed.stop.send(true).ok();
            }
            Ok((address, dialed)) => {
                let socket = inner.register_socket(
                    parent,
                    dialed.local_addr.clone(),
                    dialed
                        .peer_addr
                        .clone()
                        .or_else(|| address.as_ref().map(crate::channelz::EndpointAddr::from)),
                    secure,
                );
                let mut slot = ConnSlot {
                    send: Some(dialed.send),
                    stop: Some(dialed.stop),
                    busy: Some(dialed.busy.unwrap_or_default()),
                    address,
                    channelz_socket: Some(socket),
                    ..ConnSlot::default()
                };
                let config = inner.dial.base;
                let idle = config.connection_idle().unwrap_or(IDLE);
                let entry = Arc::new_cyclic(|entry| {
                    timers::arm(&mut slot, config.max_connection_idle(idle), || {
                        timers::Owner::Entry(entry.clone())
                    });
                    Mutex::new(slot)
                });
                state.extras.push(entry);
                state.failures = 0;
                state.retry_at = None;
            }
            Err(status) => {
                let backoff = transient_backoff(state.failures);
                state.failures = state.failures.saturating_add(1);
                state.retry_at = Instant::now().checked_add(backoff);
                crate::channelz::Registry::global().trace_channel(
                    inner.channelz.id(),
                    crate::channelz::TraceSeverity::Warning,
                    format!("Additional connection failed: {status}"),
                );
            }
        }
        drop(state);
        self.line.wake();
    }

    /// The backend went away. Its added connections finish their calls.
    pub(super) async fn close(&self, grace: Duration) {
        let extras = {
            let mut state = self.state.lock().await;
            state.closed = true;
            state.dial = None;
            std::mem::take(&mut state.extras)
        };
        for extra in extras {
            let old = retire_slot(&mut *extra.lock().await);
            if let Some(old) = old {
                spawn_handoff_drain(old, grace);
            }
        }
        self.line.wake();
    }
}

impl<'a> Site<'a> {
    pub(super) fn resolved(
        entry: &'a Arc<Mutex<ConnSlot>>,
        generation: u64,
        picker: &'a ResolverPicker,
        address: &'a ResolvedAddress,
        display: &'a str,
    ) -> Self {
        Self::Resolved {
            entry,
            generation,
            picker,
            address,
            display,
        }
    }

    pub(super) fn balanced(
        entry: &'a Arc<Mutex<ConnSlot>>,
        generation: u64,
        route: &'a Arc<balanced::Route>,
    ) -> Self {
        Self::Balanced {
            entry,
            generation,
            route,
        }
    }

    fn route(&self, entry: &Arc<Mutex<ConnSlot>>, generation: u64, added: bool) -> ConnectionRoute {
        match self {
            Self::Balanced { route, .. } => ConnectionRoute::Balanced {
                route: Arc::clone(route),
                generation,
                added: added.then(|| Arc::downgrade(entry)),
            },
            _ => ConnectionRoute::Resolved {
                entry: Arc::downgrade(entry),
                generation,
            },
        }
    }

    /// Added connections appear beside the first one in channelz.
    async fn parent(&self, inner: &ChannelInner) -> crate::channelz::SocketParent {
        let subchannel = match self {
            Self::Direct => None,
            Self::Resolved { entry, .. } | Self::Balanced { entry, .. } => {
                let slot = entry.lock().await;
                slot.channelz_subchannel.as_ref().map(|sub| sub.id())
            }
        };
        match subchannel {
            Some(id) => crate::channelz::SocketParent::Subchannel(id),
            None => crate::channelz::SocketParent::Channel(inner.channelz.id()),
        }
    }
}

impl Dialer {
    async fn dial(
        self,
        config: &DialConfig,
        tls: Option<&ClientTls>,
    ) -> Result<(Option<ResolvedAddress>, Dialed), Status> {
        match self {
            Self::Direct(endpoint, executor) => {
                let dialed = handshake_with_executor(&endpoint, config, tls, &executor).await?;
                Ok((None, dialed))
            }
            Self::Resolved(display, plan) => {
                let (address, dialed) = dial_racing(&display, plan, config, tls).await?;
                Ok((Some(address), dialed))
            }
            Self::Balanced(route) => {
                let dialed = route.dial(config).await?;
                Ok((None, dialed))
            }
        }
    }
}

/// The connection in `entry` is gone. Put the oldest added one that still
/// works in its place, instead of dialing. Returns whether to look again.
pub(super) async fn promote(
    inner: &ChannelInner,
    entry: &Arc<Mutex<ConnSlot>>,
    generation: u64,
    policy: Option<&LbPolicy>,
) -> bool {
    let mut slot = entry.lock().await;
    if slot.r#gen != generation {
        return true;
    }
    let Some(scale) = slot.scale.clone() else {
        return false;
    };
    let mut state = scale.state.lock().await;
    while !state.extras.is_empty() {
        let extra = state.extras.remove(0);
        let mut from = extra.lock().await;
        let route = ConnectionRoute::Resolved {
            entry: Weak::new(),
            generation,
        };
        if matches!(take(&from, &scale.line, route), Take::Dead) {
            inner.retire(retire_slot(&mut from));
            continue;
        }
        from.cancel_timer();
        if let Some(policy) = policy {
            slot.clear_health(policy).await;
        }
        let old = retire_slot(&mut slot);
        slot.send = from.send.take();
        slot.stop = from.stop.take();
        slot.busy = from.busy.take();
        slot.channelz_socket = from.channelz_socket.take();
        slot.expires = from.expires.take();
        slot.alternate = from
            .address
            .take()
            .filter(|address| slot.address.as_ref().is_some_and(|first| first != address));
        timers::arm(&mut slot, inner.dial.base, || {
            timers::Owner::Entry(Arc::downgrade(entry))
        });
        inner.retire(old);
        scale.line.wake();
        return true;
    }
    false
}
