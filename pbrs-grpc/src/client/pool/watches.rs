//! Connection-scoped health and load reports.
//!
//! A health watch gates new picks until the first SERVING response.
//! UNIMPLEMENTED disables the watch. ORCA reports only affect weights.

use super::*;

pub(super) enum HealthTarget {
    Address {
        policy: LbPolicy,
        addr: ResolvedAddress,
        slot: Weak<Mutex<ConnSlot>>,
    },
    Endpoint {
        policy: Arc<crate::lb::KeyedRoundRobin<usize>>,
        id: usize,
        secure: bool,
    },
}

impl HealthTarget {
    pub(super) async fn gone(&self, stop: &watch::Receiver<bool>) {
        match self {
            Self::Address {
                policy: LbPolicy::RoundRobin(policy),
                addr,
                ..
            } => policy.health_gone_from(addr, stop).await,
            Self::Address { policy, slot, .. } => {
                let Some(slot) = slot.upgrade() else { return };
                let mut slot = slot.lock().await;
                if slot.watching(stop) {
                    slot.clear_health(policy).await;
                }
            }
            Self::Endpoint { policy, id, .. } => policy.health_gone_from(id, stop).await,
        }
    }

    pub(super) async fn report(&self, stop: &watch::Receiver<bool>, signal: HealthSignal) {
        match self {
            Self::Address {
                policy: LbPolicy::RoundRobin(policy),
                addr,
                ..
            } => policy.health_report_from(addr, stop, signal).await,
            Self::Address { policy, addr, slot } => {
                let Some(slot) = slot.upgrade() else { return };
                let slot = slot.lock().await;
                if slot.stop.is_some() && slot.watching(stop) && !*stop.borrow() {
                    policy.note_health(addr, signal).await;
                }
            }
            Self::Endpoint { policy, id, .. } => policy.health_report_from(id, stop, signal).await,
        }
    }
}

struct HealthWatch {
    channel_id: crate::channelz::ChannelId,
    send: backend::SendRequest,
    authority: Authority,
    https: bool,
    wire: crate::config::Wire,
    frame: crate::wire::SegFrame,
    target: HealthTarget,
    stop: watch::Receiver<bool>,
    empty_attempts: u32,
    reported: Option<HealthSignal>,
    _stream: Option<crate::keepalive::Reserved>,
}

/// A17 and A51 retry every status except UNIMPLEMENTED, including
/// CANCELLED from the peer. Only local retirement ends a live watch.
enum WatchEnd {
    /// Backend does not implement the service on this transport.
    Disabled,
    /// The local connection or membership retired.
    Stopped,
    /// The peer ended the stream.
    Retry,
}

/// Count consecutive attempts without a message. Any report resets
/// the count to zero, so the next attempt starts immediately.
async fn begin_watch_attempt(empty_attempts: &mut u32) {
    if let Some(round) = empty_attempts.checked_sub(1) {
        tokio::time::sleep(transient_backoff(round)).await;
    }
    *empty_attempts = empty_attempts.saturating_add(1);
}

impl HealthWatch {
    async fn run(mut self) {
        loop {
            let result = tokio::select! {
                biased;
                _ = self.stop.changed() => WatchEnd::Stopped,
                () = begin_watch_attempt(&mut self.empty_attempts) => self.once().await,
            };
            match result {
                WatchEnd::Disabled => {
                    // A17: report once for this Watch, without recording the
                    // service name, peer status text or connection target.
                    const MESSAGE: &str = "Health Watch returned UNIMPLEMENTED. Disabling health checks for this connection.";
                    crate::channelz::Registry::global().trace_channel(
                        self.channel_id,
                        crate::channelz::TraceSeverity::Error,
                        MESSAGE,
                    );
                    tracing::error!(channel_id = self.channel_id.get(), "{MESSAGE}");
                    self.report(HealthSignal::Healthy).await;
                    return;
                }
                WatchEnd::Stopped => {
                    self.target.gone(&self.stop).await;
                    return;
                }
                WatchEnd::Retry => {
                    // A failed Watch on a dead/GOAWAY sender cannot recover
                    // through another stream on that sender. Release health
                    // ownership so an RPC can lazily redial the subchannel.
                    // Application health failures on a usable transport keep
                    // the ordinary retry/backoff path below.
                    if self.transport_closed() {
                        self.target.gone(&self.stop).await;
                        return;
                    }
                    self.report(HealthSignal::Unhealthy).await;
                }
            }
        }
    }

    fn transport_closed(&self) -> bool {
        // Clone clears the backend's pending-stream reservation. This probe
        // only observes connection readiness/error and never reserves a new
        // stream or replaces another pending stream's waker.
        let mut send = self.send.clone();
        let mut context = std::task::Context::from_waker(futures_util::task::noop_waker_ref());
        matches!(send.poll_ready(&mut context), Poll::Ready(Err(_)))
    }

    async fn once(&mut self) -> WatchEnd {
        if *self.stop.borrow() {
            return WatchEnd::Stopped;
        }
        let md = Metadata::new();
        let routing = crate::client::channel::DirectRouting {
            authority: &self.authority,
            https: self.https,
        };
        // Channelz: LB-internal maintenance stream, not attributed to the
        // socket's data counters. `stop` aborts the watch without sharing
        // the per-RPC cancel flag.
        let response = tokio::select! {
            response = run_server_stream::<HealthCheckResponse>(
                self.send.clone(),
                &routing,
                "/grpc.health.v1.Health/Watch",
                &md,
                None,
                None,
                false,
                self.frame.clone(),
                crate::rpc_cancel::RpcCancel::new(),
                self.wire,
                crate::wire::PBRS_GRPC_UA,
                BytePermit::empty(),
                None,
                None,
            ) => response,
            _ = self.stop.changed() => return WatchEnd::Stopped,
        };
        let response = match response {
            Ok(response) => response,
            Err(status) if disables_health_check(&status) => return WatchEnd::Disabled,
            Err(_) => return WatchEnd::Retry,
        };
        let mut stream = response.into_inner();
        loop {
            tokio::select! {
                biased;
                _ = self.stop.changed() => return WatchEnd::Stopped,
                message = stream.message() => {
                    match message {
                        Ok(Some(body)) => {
                            // Any message resets the retry backoff.
                            self.empty_attempts = 0;
                            self.report(signal_for(body.status())).await;
                        }
                        // A clean end is unexpected (Watch is
                        // infinite): retry like a failure.
                        Ok(None) => return WatchEnd::Retry,
                        Err(status) if disables_health_check(&status) => {
                            return WatchEnd::Disabled;
                        }
                        Err(_) => return WatchEnd::Retry,
                    }
                }
            }
        }
    }

    /// Report on change only; the first report always goes out (it
    /// clears the pending record and wakes initial waiters).
    async fn report(&mut self, signal: HealthSignal) {
        if self.reported != Some(signal) {
            self.reported = Some(signal);
            self.target.report(&self.stop, signal).await;
        }
    }
}

/// One OOB ORCA loop for a subchannel connection: streams
/// `xds.service.orca.v3.OpenRcaService/StreamCoreMetrics` on the
/// subchannel's own connection and folds reports into the WRR
/// policy's weights. `UNIMPLEMENTED` stops silently (A51: never
/// retry OOB on a connection whose backend lacks the service);
/// other failures back off and retry, reset by any received
/// message. Reports are advisory: OOB failures never mark the
/// address unhealthy. The loop ends silently when the
/// subconnection's stop channel fires (drain, discard, shutdown).
struct OobWatch {
    generation: u64,
    send: backend::SendRequest,
    authority: Authority,
    https: bool,
    wire: crate::config::Wire,
    frame: crate::wire::SegFrame,
    empty_attempts: u32,
    _stream: Option<crate::keepalive::Reserved>,
}

impl OobWatch {
    async fn run(mut self, slot: crate::lb::OobLease, mut stop: watch::Receiver<bool>) {
        // Membership and transport retire independently. Either ends the
        // maintenance stream, including during handshake and retry sleep.
        tokio::select! {
            biased;
            _ = stop.changed() => {}
            _ = slot.retired() => {}
            _ = self.pump(&slot) => {}
        }
    }

    async fn pump(&mut self, slot: &crate::lb::OobLease) {
        loop {
            begin_watch_attempt(&mut self.empty_attempts).await;
            match self.once(slot).await {
                WatchEnd::Stopped => return,
                WatchEnd::Disabled => {
                    slot.disable(self.generation);
                    return;
                }
                WatchEnd::Retry => {}
            }
        }
    }

    async fn once(&mut self, slot: &crate::lb::OobLease) -> WatchEnd {
        let md = Metadata::new();
        let routing = crate::client::channel::DirectRouting {
            authority: &self.authority,
            https: self.https,
        };
        // Channelz: LB-internal maintenance stream, not attributed to the
        // socket's data counters. `stop` aborts the stream without sharing
        // the per-RPC cancel flag.
        let response = run_server_stream::<OrcaLoadReport>(
            self.send.clone(),
            &routing,
            "/xds.service.orca.v3.OpenRcaService/StreamCoreMetrics",
            &md,
            None,
            None,
            false,
            self.frame.clone(),
            crate::rpc_cancel::RpcCancel::new(),
            self.wire,
            crate::wire::PBRS_GRPC_UA,
            BytePermit::empty(),
            None,
            None,
        )
        .await;
        let response = match response {
            Ok(response) => response,
            Err(status) if status.code() == Code::Unimplemented => return WatchEnd::Disabled,
            Err(_) => return WatchEnd::Retry,
        };
        let mut stream = response.into_inner();
        loop {
            match stream.message().await {
                Ok(Some(report)) => {
                    self.empty_attempts = 0;
                    if !slot.publish(&report).await {
                        return WatchEnd::Stopped;
                    }
                }
                // A clean end is unexpected for a continuous stream.
                Ok(None) => return WatchEnd::Retry,
                Err(status) if status.code() == Code::Unimplemented => return WatchEnd::Disabled,
                Err(_) => return WatchEnd::Retry,
            }
        }
    }
}

/// A selected WRR membership owns at most one pump. Its lease releases
/// on every exit, including task cancellation and encoding failures.
pub(super) async fn spawn_oob_watch(
    inner: &ChannelInner,
    entry: &Mutex<ConnSlot>,
    selection: &mut Selection<'_>,
    send: &backend::SendRequest,
    driver: &Option<watch::Sender<bool>>,
    generation: u64,
) {
    let Some((period, slot)) = selection.reports.take_oob() else {
        return;
    };
    if slot.disabled(generation) {
        return;
    }
    let Some(stop) = driver.as_ref().map(watch::Sender::subscribe) else {
        return;
    };
    if *stop.borrow() {
        return;
    }
    let mut request = OrcaLoadReportRequest::new();
    request
        .report_interval_mut()
        .set_seconds(i64::try_from(period.as_secs()).unwrap_or(i64::MAX));
    request
        .report_interval_mut()
        .set_nanos(i32::try_from(period.subsec_nanos()).unwrap_or(i32::MAX));
    let wire = inner.dial.base.wire();
    let frame = match crate::wire::encode_msg(&request, None, wire.limits, wire.gzip_level) {
        Ok(frame) => frame,
        Err(_) => return,
    };
    let pump = OobWatch {
        generation,
        send: send.clone(),
        authority: inner.authority.clone(),
        https: inner.tls.is_some(),
        wire,
        frame,
        empty_attempts: 0,
        _stream: reserve(entry).await,
    };
    drop(tokio::spawn(pump.run(slot, stop)));
}

/// Ensure a Watch runs for a live subchannel connection and wait for
/// its first report (A17 CONNECTING). Returns the first signal, or
/// `None` when the connection died while waiting (caller re-picks).
/// With no directive, returns `Some(Healthy)` without watching.
async fn ensure_health_watch(
    inner: &ChannelInner,
    picker: &ResolverPicker,
    entry: &Arc<Mutex<ConnSlot>>,
    addr: &ResolvedAddress,
    send: &backend::SendRequest,
    stop: watch::Receiver<bool>,
    directive: &HealthDirective,
) -> Option<HealthSignal> {
    let policy = &picker.policy;
    let pending = match policy {
        LbPolicy::RoundRobin(policy) => {
            admit_health_watch(&picker.table.conns, policy.health_core(), addr, &stop).await?
        }
        _ => admit_slot_watch(entry, policy, addr, &stop).await?,
    };
    if pending {
        let target = HealthTarget::Address {
            policy: policy.clone(),
            addr: addr.clone(),
            slot: Arc::downgrade(entry),
        };
        spawn_health_watch(
            inner,
            &inner.authority,
            target,
            send.clone(),
            stop.clone(),
            directive,
            reserve(entry).await,
        );
    }
    wait_for_health(policy, addr, stop).await
}

/// Count a maintenance stream against the peer's stream limit.
pub(super) async fn reserve(entry: &Mutex<ConnSlot>) -> Option<crate::keepalive::Reserved> {
    let slot = entry.lock().await;
    slot.busy.as_ref().map(crate::keepalive::Busy::reserve)
}

/// A first report clears the pending flag, but the same Watch remains
/// responsible for subsequent health changes until its transport retires.
pub(super) async fn admit_slot_watch(
    entry: &Mutex<ConnSlot>,
    policy: &LbPolicy,
    addr: &ResolvedAddress,
    stop: &watch::Receiver<bool>,
) -> Option<bool> {
    let mut slot = entry.lock().await;
    if slot.stop.is_none() || *stop.borrow() || stop.has_changed().is_err() {
        return None;
    }
    if slot.watching(stop) {
        return Some(false);
    }
    let current = slot.stop.as_ref()?.subscribe();
    if !current.same_channel(stop) {
        return None;
    }
    // A wrapper may have removed this member while the dial was pending.
    // In that case no health report for this address can release a waiter.
    if !policy.note_health_pending(addr).await {
        return None;
    }
    slot.health_watch = Some(current);
    Some(true)
}

/// Only a currently installed driver can claim Watch ownership. The fast
/// path needs only the policy lock; changing a token validates map -> slot ->
/// policy in that order. Reconciliation never holds policy while taking map.
pub(super) async fn admit_health_watch<K: Clone + Eq + std::hash::Hash>(
    entries: &SlotTable<K>,
    policy: &crate::lb::KeyedRoundRobin<K>,
    key: &K,
    stop: &watch::Receiver<bool>,
) -> Option<bool> {
    if let Some(pending) = policy.begin_health_watch(key, stop).await {
        return Some(pending);
    }
    let entries = entries.lock().await;
    let entry = entries.get(key)?;
    let slot = entry.lock().await;
    let current = slot.stop.as_ref()?.subscribe();
    if !current.same_channel(stop) || *stop.borrow() || stop.has_changed().is_err() {
        return None;
    }
    policy.bind_health_connection(key, stop).await;
    policy.begin_health_watch(key, stop).await
}

pub(super) fn health_frame(
    inner: &ChannelInner,
    state: &crate::service_config::ServiceConfigState,
) -> Result<HealthDirective, Status> {
    state
        .health_frame
        .get_or_init(|| {
            let wire = inner.dial.base.wire();
            let mut request = HealthCheckRequest::new();
            request.set_service(
                state
                    .config
                    .health_service_name()
                    .unwrap_or_default()
                    .to_owned(),
            );
            crate::wire::encode_msg(&request, None, wire.limits, wire.gzip_level).map(Arc::new)
        })
        .clone()
}

pub(super) fn spawn_health_watch(
    inner: &ChannelInner,
    authority: &Authority,
    target: HealthTarget,
    send: backend::SendRequest,
    stop: watch::Receiver<bool>,
    frame: &HealthDirective,
    stream: Option<crate::keepalive::Reserved>,
) {
    let https = match &target {
        HealthTarget::Endpoint { secure, .. } => *secure,
        _ => inner.tls.is_some(),
    };
    let watch = HealthWatch {
        channel_id: inner.channelz.id(),
        send,
        authority: authority.clone(),
        https,
        wire: inner.dial.base.wire(),
        frame: frame.as_ref().clone(),
        target,
        stop,
        empty_attempts: 0,
        reported: None,
        _stream: stream,
    };
    drop(tokio::spawn(watch.run()));
}

/// Gate connection reuse on health: with no directive the pooled
/// connection is used as-is; otherwise ensure a Watch runs and wait
/// for its first report. Returns false when the caller must re-pick
/// (unhealthy, or the connection died while waiting).
pub(super) async fn reuse_health_ok(
    inner: &ChannelInner,
    picker: &ResolverPicker,
    entry: &Arc<Mutex<ConnSlot>>,
    addr: &ResolvedAddress,
    send: &backend::SendRequest,
    driver: &Option<watch::Sender<bool>>,
    directive: Option<&HealthDirective>,
) -> bool {
    let Some(directive) = directive else {
        return true;
    };
    let Some(stop) = driver.as_ref().map(watch::Sender::subscribe) else {
        return true;
    };
    matches!(
        ensure_health_watch(inner, picker, entry, addr, send, stop, directive).await,
        Some(HealthSignal::Healthy)
    )
}

/// Wait for an address's first Watch report: `None` while no Watch
/// has reported, `None` (no signal) when the connection dies first.
async fn wait_for_health(
    policy: &LbPolicy,
    addr: &ResolvedAddress,
    mut stop: watch::Receiver<bool>,
) -> Option<HealthSignal> {
    if *stop.borrow() {
        return None;
    }
    let mut updates = policy.watch();
    loop {
        if let Some(signal) = policy.health_of(addr).await {
            return Some(signal);
        }
        tokio::select! {
            changed = updates.changed() => {
                if changed.is_err() {
                    return None;
                }
            }
            _ = stop.changed() => return None,
        }
    }
}
