//! Policy retry and hedging execution.

use super::Channel;
use super::unary::{UnaryFailure, run_unary_frame};
use crate::codec::CodecMessage;
use crate::config::Wire;
use crate::request::Response;
use crate::service_config::{CallRetryThrottle, HedgingPolicy, RetryPolicy, retry_backoff};
use crate::status::Status;
use crate::telemetry::{
    AttemptGuard, AttemptLabels, CallGuard, CancellationReason, LifecycleObserver, OwnedCallLabels,
};
use http::HeaderValue;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinSet;

/// A peer result can be selected before expiry, then spend the rest of
/// the deadline in a logging callback. Account for the completed attempt
/// separately from permission to start another one.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RetryWindow {
    Open,
    Expired,
    Cancelled,
}

impl RetryWindow {
    pub(super) fn current(
        cancel: &crate::rpc_cancel::RpcCancel,
        deadline: Option<tokio::time::Instant>,
    ) -> Self {
        if cancel.is_cancelled() {
            Self::Cancelled
        } else if crate::timeout::remaining_timeout(deadline).is_err() {
            Self::Expired
        } else {
            Self::Open
        }
    }

    fn may_charge(self, status: &Status, policy: Option<&RetryPolicy>) -> bool {
        match self {
            Self::Open => true,
            Self::Expired => status.is_peer_error(),
            // Direct calls log their final refusal before reaching this
            // decision. Cancellation inside the callback cannot undo it.
            // Policy attempts defer logging until after this decision.
            Self::Cancelled => policy.is_none() && status.is_peer_error(),
        }
    }
}

/// Settle an upload whose result is final. A local failure, including a
/// caller forwarding a different RPC's error, costs no token.
pub(super) fn charge_upload_failure(
    throttle: Option<&CallRetryThrottle>,
    status: &Status,
    cancel: &crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
) {
    if let Some(bucket) = throttle {
        // Once the upload returns a peer error, cancellation during its
        // trailer callback cannot undo that result. A transport failure
        // can come from the cancellation itself, so only count it while live.
        if status.is_peer_or_transport_error()
            && (status.is_peer_error()
                || RetryWindow::current(cancel, deadline) == RetryWindow::Open)
        {
            bucket.failure_allows_retry(status);
        }
    }
}

/// An independently running hedge charges the target bucket only for its own failure
/// while the call is live. Return whether that charge now suppresses a retry.
fn charge_hedge_failure(
    throttle: Option<&CallRetryThrottle>,
    status: &Status,
    cancel: &crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
) -> bool {
    throttle.is_some_and(|bucket| {
        status.is_peer_or_transport_error()
            && !cancel.is_cancelled()
            && deadline.is_none_or(|end| tokio::time::Instant::now() < end)
            && !bucket.failure_allows_retry(status)
    })
}

/// Retry statistics for one [`Channel`](super::Channel), A45-style.
///
/// Counters cover unary and server-streaming calls, plus native client
/// uploads and bidirectional calls with a status-based policy. Unary and
/// server-streaming calls count even without a policy. Those calls still
/// record `calls` and their terminal outcome, so exporters can compute retry
/// rates. Recording is a few atomic adds per call outcome plus one per retry
/// decision, always on; there is no sampling flag. GF-01 exports these to
/// OpenTelemetry (A96); until then read them with
/// [`Channel::retry_stats`](super::Channel::retry_stats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RetryStats {
    /// Calls entering a policy-aware executor.
    pub calls: u64,
    /// Additional policy attempts whose request HEADERS were opened.
    /// A retry decision or interrupted backoff alone does not increment this.
    pub policy_retries: u64,
    /// Transparent redials on raced connection deaths (never policy-gated).
    pub transparent_retries: u64,
    /// Hedged sends past the first attempt.
    pub hedged_sends: u64,
    /// Retries or hedged sends refused by the throttling bucket.
    pub throttled: u64,
    /// Dispatched retries that completed a server pushback delay.
    pub pushback_delays: u64,
    /// Retries refused by a server `DoNotRetry` pushback.
    pub pushback_refusals: u64,
    /// Per-attempt recv timeouts that led to a dispatched policy retry.
    pub per_attempt_timeouts: u64,
    /// Calls failing with a retryable outcome after attempts ran out.
    pub exhausted: u64,
    /// Calls committed `OK`, including hedged and retried calls.
    pub committed_ok: u64,
    /// Calls committed non-OK, including exhausted and throttled calls.
    pub committed_err: u64,
}

/// Channel-scoped atomic recorder behind [`RetryStats`].
///
/// One per [`Channel`](super::Channel), shared by clones. All methods are
/// lock-free; contention is one atomic add per recorded event.
#[derive(Debug, Default)]
pub(crate) struct RetryStatsRecorder {
    calls: AtomicU64,
    policy_retries: AtomicU64,
    transparent_retries: AtomicU64,
    hedged_sends: AtomicU64,
    throttled: AtomicU64,
    pushback_delays: AtomicU64,
    pushback_refusals: AtomicU64,
    per_attempt_timeouts: AtomicU64,
    exhausted: AtomicU64,
    committed_ok: AtomicU64,
    committed_err: AtomicU64,
}

impl RetryStatsRecorder {
    /// A zeroed recorder. Distinct from [`Self::snapshot`]: that reads.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A point-in-time copy. Counters keep moving under concurrent calls.
    pub(crate) fn snapshot(&self) -> RetryStats {
        RetryStats {
            calls: self.calls.load(Ordering::Relaxed),
            policy_retries: self.policy_retries.load(Ordering::Relaxed),
            transparent_retries: self.transparent_retries.load(Ordering::Relaxed),
            hedged_sends: self.hedged_sends.load(Ordering::Relaxed),
            throttled: self.throttled.load(Ordering::Relaxed),
            pushback_delays: self.pushback_delays.load(Ordering::Relaxed),
            pushback_refusals: self.pushback_refusals.load(Ordering::Relaxed),
            per_attempt_timeouts: self.per_attempt_timeouts.load(Ordering::Relaxed),
            exhausted: self.exhausted.load(Ordering::Relaxed),
            committed_ok: self.committed_ok.load(Ordering::Relaxed),
            committed_err: self.committed_err.load(Ordering::Relaxed),
        }
    }

    /// Record a call entering a policy-aware executor.
    pub(crate) fn record_call(&self) {
        self.calls.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a policy retry actually sent.
    pub(crate) fn record_policy_retry(&self) {
        self.policy_retries.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a transparent redial on a raced connection death.
    pub(crate) fn record_transparent_retry(&self) {
        self.transparent_retries.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a hedged send past the first attempt.
    pub(crate) fn record_hedged_send(&self) {
        self.hedged_sends.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a retry or hedged send refused by the throttling bucket.
    pub(crate) fn record_throttled(&self) {
        self.throttled.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a retry honoring a server pushback delay.
    pub(crate) fn record_pushback_delay(&self) {
        self.pushback_delays.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a retry refused by a server `DoNotRetry` pushback.
    pub(crate) fn record_pushback_refusal(&self) {
        self.pushback_refusals.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a per-attempt recv timeout that triggered a retry.
    pub(crate) fn record_per_attempt_timeout(&self) {
        self.per_attempt_timeouts.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a call failing retryably after attempts ran out.
    pub(crate) fn record_exhausted(&self) {
        self.exhausted.fetch_add(1, Ordering::Relaxed);
    }

    /// Record a terminal call outcome.
    pub(crate) fn record_committed(&self, ok: bool) {
        if ok {
            self.committed_ok.fetch_add(1, Ordering::Relaxed);
        } else {
            self.committed_err.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Pending policy-attempt accounting, consumed only after request HEADERS
/// open. A transparent replacement of that attempt must not count it again.
pub(crate) struct PolicyRetryDispatch<'a> {
    stats: &'a RetryStatsRecorder,
    pending: Option<(bool, bool)>,
}

impl<'a> PolicyRetryDispatch<'a> {
    pub(crate) fn new(stats: &'a RetryStatsRecorder) -> Self {
        Self {
            stats,
            pending: None,
        }
    }

    pub(crate) fn arm(&mut self, via_pushback: bool, per_attempt_timeout: bool) {
        self.pending = Some((via_pushback, per_attempt_timeout));
    }

    pub(crate) fn on_headers_opened(&mut self) {
        if let Some((via_pushback, per_attempt_timeout)) = self.pending.take() {
            self.stats.record_policy_retry();
            if via_pushback {
                self.stats.record_pushback_delay();
            }
            if per_attempt_timeout {
                self.stats.record_per_attempt_timeout();
            }
        }
    }
}

/// Policy replay's existing service-config §6.3 fallback. This does not
/// change the unlimited outbound message-size default.
pub(super) const POLICY_REPLAY_BYTES: usize = 4 * 1024 * 1024;

/// One encoded request, retained only while replay is authorized. Oversized
/// policy requests move into their first attempt and commit against any
/// replacement; the transport can then release storage during response wait.
pub(crate) struct RequestReplay {
    frame: crate::wire::SegFrame,
    allowed: bool,
}

impl RequestReplay {
    pub(crate) fn new(
        frame: crate::wire::SegFrame,
        policy: bool,
        limits: crate::limits::MessageLimits,
    ) -> Self {
        let payload = frame.total_len().saturating_sub(crate::codec::HEADER_LEN);
        let budget = limits.max_encoding().unwrap_or(POLICY_REPLAY_BYTES);
        Self {
            frame,
            allowed: !policy || payload <= budget,
        }
    }

    pub(crate) fn allowed(&self) -> bool {
        self.allowed
    }

    pub(super) fn policy_attempt(&self, attempts_made: u32) -> PolicyAttempt {
        if self.allowed {
            PolicyAttempt::Retained(attempts_made)
        } else {
            PolicyAttempt::ReplayOverflow
        }
    }

    pub(crate) fn total_len(&self) -> usize {
        self.frame.total_len()
    }

    /// Called once for a committed request, or once per eligible attempt.
    pub(crate) fn next_attempt(&mut self) -> crate::wire::SegFrame {
        if self.allowed {
            self.frame.clone()
        } else {
            std::mem::replace(
                &mut self.frame,
                crate::wire::SegFrame::single(bytes::Bytes::new()),
            )
        }
    }
}

/// A6 policy-retry decision: whether and how long to wait for the next attempt.
///
/// Distinct from a bare delay: the variants tell the caller which
/// [`RetryStats`] counter to record. `Declined` covers no policy, exhausted
/// attempts, replay overflow, cancellation, and non-retryable codes.
pub(crate) enum PolicyDecision {
    /// Retry after this delay. `via_pushback` records whether the server
    /// supplied it.
    Proceed { delay: Duration, via_pushback: bool },
    /// The throttling bucket refused another send.
    Throttled,
    /// The server sent `DoNotRetry` pushback.
    PushbackRefused,
    /// No policy, no replay, attempts exhausted, cancelled, or a non-retryable code (a
    /// per-attempt timeout counts as retryable on its own).
    Declined,
}

/// A peer status or transport failure is not a client timer cancellation,
/// even when it carries exactly the same code and message.
pub(super) fn local_deadline_exceeded(status: &Status) -> bool {
    status.code() == crate::status::Code::DeadlineExceeded && !status.is_peer_or_transport_error()
}

/// Only a local receive timer that shortened the call deadline can trigger
/// a timeout retry. A peer may return DEADLINE_EXCEEDED even before the timer
/// fires, and its status still follows the configured retryable code list.
pub(super) fn attempt_timed_out(
    status: &Status,
    attempt_deadline: Option<tokio::time::Instant>,
    call_deadline: Option<tokio::time::Instant>,
) -> bool {
    local_deadline_exceeded(status)
        && attempt_deadline.is_some_and(|at| {
            call_deadline.is_none_or(|end| at < end) && tokio::time::Instant::now() >= at
        })
}

/// A request can reach the peer even if it could not be retained for retry.
pub(super) enum PolicyAttempt {
    Retained(u32),
    ReplayOverflow,
    /// Initial response headers prohibit replay. A final peer error still counts.
    Committed,
}

/// Decide whether `status` earns another attempt under `policy`.
pub(super) async fn policy_retry_delay(
    throttler: Option<&crate::service_config::RetryThrottler>,
    policy: Option<&RetryPolicy>,
    status: &Status,
    attempt: PolicyAttempt,
    backoff_index: &mut u32,
    per_attempt_timeout: bool,
    window: RetryWindow,
) -> PolicyDecision {
    let refused = matches!(
        status.retry_pushback(),
        Some(crate::status::Pushback::DoNotRetry)
    );
    let retryable = policy
        .is_some_and(|p| per_attempt_timeout || p.retryable_status_codes.contains(&status.code()));
    if !(refused || retryable) {
        return PolicyDecision::Declined;
    }
    let charge = match attempt {
        // The reader already selected this peer status before logging the
        // trailer. Local cancellation, decoding and transport errors don't count.
        PolicyAttempt::Committed => status.is_peer_error() && !status.is_transport(),
        PolicyAttempt::ReplayOverflow => {
            status.is_peer_error() && !status.is_transport() && window.may_charge(status, policy)
        }
        PolicyAttempt::Retained(_) => window.may_charge(status, policy),
    };
    if !charge {
        return PolicyDecision::Declined;
    }
    // Debit once, before checking replay space or the remaining attempts.
    let allowed = match throttler {
        Some(bucket) => bucket.debit_allows_retry().await,
        None => true,
    };
    if window != RetryWindow::Open {
        return PolicyDecision::Declined;
    }
    let (Some(policy), PolicyAttempt::Retained(attempts_made)) = (policy, attempt) else {
        return PolicyDecision::Declined;
    };
    if attempts_made >= policy.max_attempts {
        return PolicyDecision::Declined;
    }
    if refused {
        return PolicyDecision::PushbackRefused;
    }
    if !allowed {
        return PolicyDecision::Throttled;
    }
    if let Some(crate::status::Pushback::Delay(delay)) = status.retry_pushback() {
        // A6 resets the next ordinary backoff after any accepted pushback,
        // including zero. The total attempt budget remains cumulative.
        *backoff_index = 0;
        return PolicyDecision::Proceed {
            delay,
            via_pushback: true,
        };
    }
    let delay = retry_backoff(
        policy.initial_backoff,
        policy.max_backoff,
        policy.backoff_multiplier,
        *backoff_index,
    );
    *backoff_index += 1;
    PolicyDecision::Proceed {
        delay,
        via_pushback: false,
    }
}

/// Whether `status` fails a call whose policy attempts ran out.
pub(super) fn retry_exhausted(
    policy: Option<&RetryPolicy>,
    status: &Status,
    attempts_made: u32,
    per_attempt_timeout: bool,
    window: RetryWindow,
) -> bool {
    match policy {
        None => false,
        Some(policy) => {
            window == RetryWindow::Open
                && attempts_made >= policy.max_attempts
                && (per_attempt_timeout || policy.retryable_status_codes.contains(&status.code()))
                && !matches!(
                    status.retry_pushback(),
                    Some(crate::status::Pushback::DoNotRetry)
                )
        }
    }
}

/// One hedged unary call: everything an attempt task needs, all owned.
///
/// The concurrency semaphore permit travels here so the call keeps holding its
/// slot while hedges are in flight.
pub(crate) struct HedgeUnary {
    pub(crate) path: &'static str,
    pub(crate) md: crate::metadata::Metadata,
    pub(crate) req_timeout: Option<Duration>,
    pub(crate) deadline: Option<tokio::time::Instant>,
    pub(crate) wait: bool,
    pub(crate) compress: bool,
    pub(crate) frame: crate::wire::SegFrame,
    pub(crate) cancel_rx: crate::rpc_cancel::RpcCancel,
    pub(crate) wire: Wire,
    pub(crate) ua: HeaderValue,
    pub(crate) policy: HedgingPolicy,
    pub(crate) call_guard: CallGuard,
    pub(crate) owned_labels: Option<Box<OwnedCallLabels>>,
    pub(crate) observer: Option<Arc<dyn LifecycleObserver>>,
    pub(crate) permit: Option<OwnedSemaphorePermit>,
    pub(crate) binlog: Option<crate::binlog::CallLogger>,
}

impl HedgeUnary {
    // Committed responses log at the wire boundary. A trailers-only failure
    // is still eligible to lose until the coordinator selects its status.
    fn log_rejection(&self, status: &Status, peer: Option<SocketAddr>) {
        if let Some(tap) = &self.binlog {
            if status.is_peer_error() {
                tap.log_trailer_from(status.metadata(), status, || peer);
            }
        }
    }
}

/// Shared commitment state across concurrent attempts of one hedged RPC.
///
/// Per gRFC A6, receiving initial metadata (`HEADERS` without `END_STREAM`) on
/// any attempt commits that attempt: no further hedges may be sent, all other
/// in-flight hedges are cancelled (`RST_STREAM(CANCEL)`), and the winning
/// attempt's eventual outcome is returned even if its trailing status code is
/// listed in `non_fatal_status_codes`.
pub(crate) struct HedgeCommit {
    winner: std::sync::atomic::AtomicU32,
    stopped: std::sync::atomic::AtomicBool,
    notify: tokio::sync::Notify,
    throttle: Option<CallRetryThrottle>,
}

impl HedgeCommit {
    fn new(throttle: Option<CallRetryThrottle>) -> Self {
        Self {
            winner: std::sync::atomic::AtomicU32::new(0),
            stopped: std::sync::atomic::AtomicBool::new(false),
            notify: tokio::sync::Notify::new(),
            throttle,
        }
    }

    /// Try to commit `attempt` (1-based) upon receiving initial metadata.
    /// Returns `true` if `attempt` won (or had already won), `false` if a
    /// sibling attempt committed first or the hedge group was stopped.
    pub(crate) fn try_commit(&self, attempt: u32) -> bool {
        debug_assert!(attempt > 0);
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        match self.winner.compare_exchange(
            0,
            attempt,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        ) {
            Ok(_) => {
                if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
                    return false;
                }
                self.notify.notify_waiters();
                true
            }
            Err(existing) => existing == attempt,
        }
    }

    /// Returns `true` if `attempt` previously committed initial metadata.
    pub(crate) fn did_commit(&self, attempt: u32) -> bool {
        self.winner.load(std::sync::atomic::Ordering::Acquire) == attempt
    }

    /// Stop all in-flight attempts (for example after a fatal status or final
    /// response) without erasing which attempt committed initial metadata.
    fn stop_all(&self) {
        if !self.stopped.swap(true, std::sync::atomic::Ordering::AcqRel) {
            self.notify.notify_waiters();
        }
    }

    /// Returns `true` if `attempt` has lost to a committed sibling or a
    /// group-wide stop.
    pub(crate) fn has_lost(&self, attempt: u32) -> bool {
        if self.stopped.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        let w = self.winner.load(std::sync::atomic::Ordering::Acquire);
        w != 0 && w != attempt
    }

    /// Resolves as soon as `attempt` loses to a sibling commitment or stop.
    pub(crate) async fn wait_lost(&self, attempt: u32) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.has_lost(attempt) {
                return;
            }
            notified.await;
        }
    }

    /// Resolves as soon as any attempt commits initial metadata or stops.
    async fn wait_committed(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.stopped.load(std::sync::atomic::Ordering::Acquire)
                || self.winner.load(std::sync::atomic::Ordering::Acquire) != 0
            {
                return;
            }
            notified.await;
        }
    }
}

/// One physical send. A6 commitment is shared, but each sibling or redial
/// owns its own peer. The returned status already carries the A16 metadata.
pub(crate) struct HedgeAttempt<'a> {
    pub(crate) commit: &'a HedgeCommit,
    pub(crate) number: u32,
    pub(crate) trailer_peer: Option<SocketAddr>,
}

struct HedgeCompleted<Resp> {
    trailer_peer: Option<SocketAddr>,
    outcome: Result<Response<Resp>, Status>,
    committed_headers: bool,
    /// This attempt's debit reached or crossed half of the selected budget.
    throttled: bool,
}

/// A finished hedged attempt: its 1-based index plus `Some` on completion or
/// `None` when a sibling already won commitment.
type HedgeOutcome<Resp> = (u32, Option<HedgeCompleted<Resp>>);

// A started stream is a separate channelz event even when a task is aborted
// or unwinds before run_unary_frame returns. A transparent redial creates
// a new guard for the replacement stream.
struct HedgeStreamAccounting {
    entry: Option<Arc<crate::channelz::SocketEntry>>,
}

impl HedgeStreamAccounting {
    fn start(socket: Option<crate::channelz::SocketId>) -> Self {
        let entry = socket.and_then(crate::channelz::socket_entry);
        if let Some(entry) = &entry {
            entry.add_local_stream_start();
        }
        Self { entry }
    }

    fn finish(&mut self, ok: bool) {
        if let Some(entry) = self.entry.take() {
            entry.add_stream_end(ok);
            if ok {
                entry.add_messages(true, 1);
                entry.add_messages(false, 1);
            }
        }
    }
}

impl Drop for HedgeStreamAccounting {
    fn drop(&mut self) {
        self.finish(false);
    }
}

/// Run one hedged attempt: grab, send, transparent-redial once on a raced
/// connection death, then report exactly one outcome.
fn spawn_hedge_attempt<Resp>(
    handles: &mut JoinSet<HedgeOutcome<Resp>>,
    channel: Channel,
    req: &HedgeUnary,
    attempt: u32,
    commit: Arc<HedgeCommit>,
) where
    Resp: CodecMessage + Send + 'static,
{
    let path = req.path;
    let md = req.md.clone();
    let req_timeout = req.req_timeout;
    let deadline = req.deadline;
    let wait = req.wait;
    let compress = req.compress;
    let frame = req.frame.clone();
    let cancel_rx = req.cancel_rx.clone();
    let wire = req.wire;
    let ua = req.ua.clone();
    let observer = req.observer.clone();
    let owned_labels = req.owned_labels.clone();
    let tap = req.binlog.clone();
    drop(handles.spawn(async move {
        if commit.has_lost(attempt) {
            return (attempt, None);
        }
        let mut attempt_guard = AttemptGuard::new(
            observer.clone(),
            owned_labels.clone(),
            attempt,
            std::time::Instant::now(),
        );
        if let (Some(obs), Some(call)) = (&observer, &owned_labels) {
            let borrowed = call.as_borrowed();
            obs.on_attempt_start(&AttemptLabels::new(borrowed, attempt));
        }
        let mut redialed = false;
        let outcome: Option<HedgeCompleted<Resp>> = loop {
            if commit.has_lost(attempt) {
                break None;
            }
            let queue_start = tokio::time::Instant::now();
            let grab_res = tokio::select! {
                biased;
                () = commit.wait_lost(attempt) => {
                    break None;
                }
                res = channel.grab(&cancel_rx, deadline, wait, Some(&md)) => res,
            };
            let live = match grab_res {
                Ok(live) => {
                    if let (Some(obs), Some(call)) = (&observer, &owned_labels) {
                        obs.on_queue_wait(&call.as_borrowed(), queue_start.elapsed());
                    }
                    live
                }
                Err(status) => {
                    break Some(HedgeCompleted {
                        trailer_peer: None,
                        outcome: Err(status),
                        committed_headers: false,
                        throttled: false,
                    });
                }
            };
            let (slot, r#gen, route) = (live.slot, live.r#gen, live.route);
            let live_socket = live.channelz_socket;
            let _load = live.load;
            // A48 least-request: RAII in-flight count for this
            // attempt; drops (releasing) on every exit path and
            // on hedged-task abort.
            let _lr = super::pool::track_least_request(route.resolved()).await;
            let byte_permit = match channel.local.byte_budget.acquire(frame.total_len()) {
                Ok(permit) => permit,
                Err(status) => {
                    break Some(HedgeCompleted {
                        trailer_peer: None,
                        outcome: Err(status),
                        committed_headers: false,
                        throttled: false,
                    });
                }
            };
            if let (Some(obs), Some(call)) = (&observer, &owned_labels) {
                obs.on_bytes_sent(&call.as_borrowed(), frame.total_len());
            }
            // Channelz: the hedged attempt's stream starts here
            // (past setup rejects, so every start pairs with an end).
            let mut stream_accounting = HedgeStreamAccounting::start(live_socket);
            let routing = channel.local.for_attempt(route.balanced());
            let mut hedge = HedgeAttempt {
                commit: &commit,
                number: attempt,
                trailer_peer: None,
            };
            match run_unary_frame(
                live.send,
                &routing,
                path,
                &md,
                req_timeout,
                deadline,
                compress,
                frame.clone(),
                cancel_rx.clone(),
                wire,
                ua.clone(),
                byte_permit,
                tap.as_ref(),
                attempt - 1,
                None,
                Some(&mut hedge),
            )
            .await
            {
                Err(UnaryFailure {
                    sibling_aborted: true,
                    ..
                }) => {
                    stream_accounting.finish(false);
                    break None;
                }
                Err(UnaryFailure {
                    status,
                    response_committed: false,
                    sibling_aborted: false,
                }) if !redialed
                    && !commit.has_lost(attempt)
                    && status.is_transparent_retryable()
                    && channel.inner.endpoint.can_redial() =>
                {
                    redialed = true;
                    channel.local.retry_stats.record_transparent_retry();
                    stream_accounting.finish(false);
                    channel
                        .inner
                        .discard_conn(slot, r#gen, route.resolved())
                        .await;
                }
                result => {
                    let committed_headers = match &result {
                        Ok(_) => true,
                        Err(failure) => failure.response_committed,
                    };
                    let result = result.map_err(|failure| failure.status);
                    // Settle the attempt before yielding or publishing its outcome.
                    // Several failures can arrive before the coordinator selects one.
                    let throttled = result.as_ref().err().is_some_and(|status| {
                        charge_hedge_failure(commit.throttle.as_ref(), status, &cancel_rx, deadline)
                    });
                    // Channelz: the hedged attempt's stream ends here
                    // (completed unaries claim one message each way).
                    stream_accounting.finish(result.is_ok());
                    // A58 per-call ORCA: every hedged attempt's trailers
                    // feed weights, including failed attempts.
                    let trailers = match &result {
                        Ok(response) => response.trailers(),
                        Err(status) => status.metadata(),
                    };
                    super::pool::ingest_orca_report(route.resolved(), trailers).await;
                    // A50 outlier detection: every hedged attempt's
                    // outcome feeds the detectors.
                    match &result {
                        Ok(_) => super::pool::ingest_call_status(route.resolved(), &Status::ok()),
                        Err(status) => super::pool::ingest_call_status(route.resolved(), status),
                    }
                    if let Err(status) = &result {
                        if status.is_transport() {
                            channel
                                .inner
                                .discard_conn(slot, r#gen, route.resolved())
                                .await;
                        }
                    }
                    break Some(HedgeCompleted {
                        trailer_peer: hedge.trailer_peer,
                        outcome: result,
                        committed_headers,
                        throttled,
                    });
                }
            }
        };
        match &outcome {
            Some(HedgeCompleted { outcome: Ok(_), .. }) => attempt_guard.finish(&Status::ok()),
            Some(HedgeCompleted {
                outcome: Err(status),
                ..
            }) => attempt_guard.finish(status),
            None => {
                // Leave attempt_guard unfinished so its Drop reports
                // CallerCancelled, matching abort_hedges().
            }
        }
        // On a current-thread test runtime this synchronous notification is
        // immediately followed by task completion, before the waiting test
        // can resume and release its held throttle lock.
        #[cfg(test)]
        super::hedge_contention_tests::record_enqueue(attempt);
        (attempt, outcome)
    }));
}

/// Abort every outstanding hedged attempt. Aborted attempts report
/// cancellation through their guard's `Drop`, matching a dropped [`Call`].
fn abort_hedges<Resp: 'static>(handles: &mut JoinSet<HedgeOutcome<Resp>>) {
    handles.abort_all();
}

/// Sleep until `at`, or forever when there is no deadline.
async fn sleep_until_or_pending(at: Option<tokio::time::Instant>) {
    match at {
        Some(instant) => tokio::time::sleep_until(instant).await,
        None => std::future::pending().await,
    }
}

/// Complete when the call's cancel flag is set.
async fn cancel_fired(cancel_rx: crate::rpc_cancel::RpcCancel) {
    cancel_rx.wait().await;
}

/// Pending sends and their timer for a single hedged call.
struct HedgeSchedule {
    at: Option<tokio::time::Instant>,
    pending: u32,
    stopped: bool,
}

impl HedgeSchedule {
    fn new(max: u32, delay: Option<Duration>, now: tokio::time::Instant) -> Self {
        match delay {
            Some(delay) => Self {
                at: (max > 1).then_some(now + delay),
                pending: 0,
                stopped: false,
            },
            None => Self {
                at: None,
                pending: max.saturating_sub(1),
                stopped: false,
            },
        }
    }

    fn stop(&mut self) {
        self.at = None;
        self.pending = 0;
        self.stopped = true;
    }

    fn nonfatal(
        &mut self,
        pushback: Option<crate::status::Pushback>,
        remaining: u32,
        now: tokio::time::Instant,
    ) {
        if self.stopped {
            return;
        }
        match pushback {
            Some(crate::status::Pushback::DoNotRetry) => self.stop(),
            Some(crate::status::Pushback::Delay(delay)) => {
                self.at = None;
                self.pending = 0;
                if remaining > 0 {
                    if delay.is_zero() {
                        self.pending = 1;
                    } else {
                        self.at = Some(now + delay);
                    }
                }
            }
            None => {
                self.at = None;
                self.pending = self.pending.saturating_add(1).min(remaining);
            }
        }
    }

    fn timer_elapsed(&mut self) {
        self.at = None;
        self.pending = 1;
    }

    fn sent(&mut self, remaining: u32, delay: Option<Duration>, now: tokio::time::Instant) {
        self.pending -= 1;
        if self.pending == 0 && remaining > 0 {
            match delay {
                Some(delay) => self.at = Some(now + delay),
                None => self.pending = remaining,
            }
        }
    }
}

enum HedgeEvent<T> {
    Cancelled,
    Deadline,
    Outcome(Option<T>),
    Permission(bool),
    Timer,
}

struct HedgeReadiness {
    attempts: bool,
    pending: bool,
    timer: bool,
}

/// A completed attempt takes precedence over a send whose throttle check is
/// simultaneously ready. Cancellation and the deadline take precedence over
/// both. Disabled attempt, permit, and timer futures are not polled.
#[cfg(test)]
async fn next_hedge_event<T>(
    cancel_rx: crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    hedge_at: Option<tokio::time::Instant>,
    outcome: impl std::future::Future<Output = Option<T>>,
    ready: HedgeReadiness,
    allowed: impl std::future::Future<Output = bool>,
) -> HedgeEvent<T> {
    tokio::select! {
        biased;
        () = cancel_fired(cancel_rx) => HedgeEvent::Cancelled,
        () = sleep_until_or_pending(deadline) => HedgeEvent::Deadline,
        result = outcome, if ready.attempts => HedgeEvent::Outcome(result),
        permission = allowed, if ready.pending => HedgeEvent::Permission(permission),
        () = sleep_until_or_pending(hedge_at), if ready.timer => HedgeEvent::Timer,
    }
}

enum HedgeEventOrCommit<T> {
    Event(HedgeEvent<T>),
    Committed,
}

async fn next_hedge_event_or_commit<T>(
    cancel_rx: crate::rpc_cancel::RpcCancel,
    deadline: Option<tokio::time::Instant>,
    hedge_at: Option<tokio::time::Instant>,
    outcome: impl std::future::Future<Output = Option<T>>,
    ready: HedgeReadiness,
    commit_watch: Option<&HedgeCommit>,
    allowed: impl std::future::Future<Output = bool>,
) -> HedgeEventOrCommit<T> {
    let wait_committed = async {
        match commit_watch {
            Some(commit) => commit.wait_committed().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        () = cancel_fired(cancel_rx) => HedgeEventOrCommit::Event(HedgeEvent::Cancelled),
        () = sleep_until_or_pending(deadline) => HedgeEventOrCommit::Event(HedgeEvent::Deadline),
        result = outcome, if ready.attempts => HedgeEventOrCommit::Event(HedgeEvent::Outcome(result)),
        () = wait_committed, if commit_watch.is_some() => HedgeEventOrCommit::Committed,
        permission = allowed, if ready.pending => HedgeEventOrCommit::Event(HedgeEvent::Permission(permission)),
        () = sleep_until_or_pending(hedge_at), if ready.timer => HedgeEventOrCommit::Event(HedgeEvent::Timer),
    }
}

impl super::Channel {
    /// Run a unary call under an A6 hedging policy.
    ///
    /// The first attempt goes out immediately and is never throttled. When it
    /// has not finished after `hedgingDelay`, the next attempt goes out, up to
    /// `maxAttempts`; an unset delay makes all remaining sends immediately
    /// eligible. Sends past the first need a throttling token and stop on a
    /// `DoNotRetry` pushback. Receiving initial response metadata (`HEADERS`
    /// without `END_STREAM`) or a status outside `nonFatalStatusCodes` commits
    /// that attempt immediately, stops further hedges, and resets all other
    /// in-flight hedges. A pre-commit non-fatal status advances the next send,
    /// unless pushback specifies a delay or stops future sends. When attempts
    /// are exhausted the last non-fatal error fails the call. Every attempt
    /// may transparently redial once on a safe pre-commit transport failure.
    #[allow(
        clippy::too_many_lines,
        reason = "one select loop over cancel, deadline, hedge timer, and completions"
    )]
    pub(crate) async fn execute_hedged<Resp>(
        &self,
        mut req: HedgeUnary,
        throttle: Option<CallRetryThrottle>,
    ) -> Result<Response<Resp>, Status>
    where
        Resp: CodecMessage + Send + 'static,
    {
        let _held = req.permit.take();
        let max = req.policy.max_attempts.max(1);
        let commit = Arc::new(HedgeCommit::new(throttle));
        let mut commit_observed = false;
        let mut handles = JoinSet::new();
        let mut sent = 1u32;
        let mut outstanding = 1u32;
        let mut last_err = None;
        let mut schedule =
            HedgeSchedule::new(max, req.policy.hedging_delay, tokio::time::Instant::now());
        spawn_hedge_attempt(&mut handles, self.clone(), &req, 1, Arc::clone(&commit));
        loop {
            if !commit_observed && commit.winner.load(std::sync::atomic::Ordering::Acquire) != 0 {
                commit_observed = true;
                schedule.stop();
            }
            let pending = schedule.pending > 0 && !schedule.stopped && sent < max;
            let timer =
                schedule.at.is_some() && schedule.pending == 0 && !schedule.stopped && sent < max;
            let has_attempts = !handles.is_empty();
            let event = next_hedge_event_or_commit(
                req.cancel_rx.clone(),
                req.deadline,
                schedule.at,
                handles.join_next(),
                HedgeReadiness {
                    attempts: has_attempts,
                    pending,
                    timer,
                },
                (!commit_observed).then_some(commit.as_ref()),
                async {
                    match &commit.throttle {
                        Some(bucket) => bucket.retry_allowed().await,
                        None => true,
                    }
                },
            )
            .await;
            let event = match event {
                HedgeEventOrCommit::Committed => {
                    commit_observed = true;
                    schedule.stop();
                    continue;
                }
                HedgeEventOrCommit::Event(ev) => ev,
            };
            match event {
                HedgeEvent::Cancelled => {
                    commit.stop_all();
                    abort_hedges(&mut handles);
                    req.call_guard.cancel(CancellationReason::CallerCancelled);
                    let status = Status::cancelled();
                    req.call_guard.finish(&status);
                    self.local.retry_stats.record_committed(false);
                    return Err(status);
                }
                HedgeEvent::Deadline => {
                    commit.stop_all();
                    abort_hedges(&mut handles);
                    req.call_guard.cancel(CancellationReason::DeadlineExceeded);
                    let status = Status::deadline_exceeded();
                    req.call_guard.finish(&status);
                    self.local.retry_stats.record_committed(false);
                    return Err(status);
                }
                HedgeEvent::Outcome(Some(Err(error))) if error.is_panic() => {
                    std::panic::resume_unwind(error.into_panic());
                }
                HedgeEvent::Outcome(Some(Err(_)) | None) => {
                    commit.stop_all();
                    abort_hedges(&mut handles);
                    let status = Status::internal("hedged attempt ended unexpectedly");
                    req.call_guard.finish(&status);
                    self.local.retry_stats.record_committed(false);
                    return Err(status);
                }
                HedgeEvent::Outcome(Some(Ok((attempt, end)))) => {
                    outstanding = outstanding.saturating_sub(1);
                    match end {
                        None => {}
                        Some(HedgeCompleted {
                            outcome: Ok(response),
                            ..
                        }) => {
                            commit.stop_all();
                            abort_hedges(&mut handles);
                            let final_result: Result<Response<Resp>, Status> =
                                self.apply_response_hooks(req.path, response);
                            match &final_result {
                                Ok(_) => {
                                    req.call_guard.finish(&Status::ok());
                                    if let Some(bucket) = &commit.throttle {
                                        bucket.success();
                                    }
                                }
                                Err(status) => {
                                    req.call_guard.finish(status);
                                }
                            }
                            self.local
                                .retry_stats
                                .record_committed(final_result.is_ok());
                            return final_result;
                        }
                        Some(HedgeCompleted {
                            outcome: Err(status),
                            trailer_peer,
                            committed_headers,
                            throttled,
                        }) => {
                            if commit.has_lost(attempt) {
                                commit_observed = true;
                                schedule.stop();
                            } else {
                                let committed_this_attempt =
                                    committed_headers && commit.did_commit(attempt);
                                let fatal_uncommitted = !committed_this_attempt
                                    && !req.policy.non_fatal_status_codes.contains(&status.code())
                                    && commit.try_commit(attempt);
                                if committed_this_attempt || fatal_uncommitted {
                                    commit.stop_all();
                                    abort_hedges(&mut handles);
                                    if fatal_uncommitted {
                                        req.log_rejection(&status, trailer_peer);
                                    }
                                    req.call_guard.finish(&status);
                                    self.local.retry_stats.record_committed(false);
                                    return Err(status);
                                }
                                if commit.has_lost(attempt) {
                                    commit_observed = true;
                                    schedule.stop();
                                } else {
                                    if throttled
                                        && !schedule.stopped
                                        && sent < max
                                        && !matches!(
                                            status.retry_pushback(),
                                            Some(crate::Pushback::DoNotRetry)
                                        )
                                    {
                                        self.local.retry_stats.record_throttled();
                                        schedule.stop();
                                    } else {
                                        schedule.nonfatal(
                                            status.retry_pushback(),
                                            max.saturating_sub(sent),
                                            tokio::time::Instant::now(),
                                        );
                                    }
                                    last_err = Some((status, trailer_peer));
                                }
                            }
                        }
                    }
                }
                HedgeEvent::Timer => schedule.timer_elapsed(),
                HedgeEvent::Permission(allowed) => {
                    if commit.winner.load(std::sync::atomic::Ordering::Acquire) != 0 {
                        commit_observed = true;
                        schedule.stop();
                    } else if allowed {
                        sent += 1;
                        self.local.retry_stats.record_hedged_send();
                        spawn_hedge_attempt(
                            &mut handles,
                            self.clone(),
                            &req,
                            sent,
                            Arc::clone(&commit),
                        );
                        outstanding += 1;
                        schedule.sent(
                            max.saturating_sub(sent),
                            req.policy.hedging_delay,
                            tokio::time::Instant::now(),
                        );
                    } else {
                        self.local.retry_stats.record_throttled();
                        schedule.stop();
                    }
                }
            }
            if outstanding == 0 && (schedule.stopped || sent >= max) {
                let (status, peer) = last_err
                    .take()
                    .unwrap_or_else(|| (Status::unknown("hedging ended without an outcome"), None));
                req.log_rejection(&status, peer);
                req.call_guard.finish(&status);
                self.local.retry_stats.record_committed(false);
                return Err(status);
            }
        }
    }
}

#[cfg(test)]
fn retry_fixture() -> (crate::service_config::RetryThrottler, RetryPolicy, Status) {
    use crate::service_config::{RetryThrottler, RetryThrottling};
    let bucket = RetryThrottler::new(&RetryThrottling {
        max_tokens: 6.0,
        token_ratio: 1.0,
    });
    let policy = RetryPolicy {
        max_attempts: 3,
        initial_backoff: Duration::ZERO,
        max_backoff: Duration::ZERO,
        backoff_multiplier: 1.0,
        per_attempt_recv_timeout: None,
        retryable_status_codes: [crate::Code::Unavailable, crate::Code::DeadlineExceeded].into(),
    };
    let mut peer = Status::unavailable("scripted");
    peer.set_peer_metadata(crate::metadata::Metadata::default());
    (bucket, policy, peer)
}

#[tokio::test]
async fn committed_unary_charges_its_own_peer_and_never_replays() {
    let (bucket, policy, peer) = retry_fixture();
    let mut backoff = 0;
    for (status, tokens) in [
        (Status::unavailable("local"), 6.0),
        (Status::stream_closed(), 6.0),
        (peer.clone().into_application_error(), 6.0),
        (peer, 5.0),
    ] {
        let decision = policy_retry_delay(
            Some(&bucket),
            Some(&policy),
            &status,
            PolicyAttempt::Committed,
            &mut backoff,
            false,
            RetryWindow::Open,
        )
        .await;
        assert!(matches!(decision, PolicyDecision::Declined));
        assert_eq!(bucket.tokens().await, tokens);
        assert_eq!(backoff, 0);
    }
}

#[tokio::test]
async fn cancelled_upload_charges_only_a_returned_error_from_its_peer() {
    let (bucket, policy, peer) = retry_fixture();
    let bucket = Arc::new(bucket);
    let throttle = CallRetryThrottle::new(&bucket, Some(&policy.retryable_status_codes));
    let cancel = crate::rpc_cancel::RpcCancel::new();
    cancel.signal();
    for status in [
        Status::cancelled(),
        Status::unavailable("local"),
        Status::stream_closed(),
        peer.clone().into_application_error(),
    ] {
        charge_upload_failure(Some(&throttle), &status, &cancel, None);
        assert_eq!(bucket.tokens().await, 6.0);
    }
    charge_upload_failure(Some(&throttle), &peer, &cancel, None);
    assert_eq!(bucket.tokens().await, 5.0);
}

#[tokio::test]
async fn expired_peer_error_charges_without_scheduling_another_attempt() {
    let (bucket, policy, peer) = retry_fixture();
    for (status, window, tokens) in [
        (Status::unavailable("local"), RetryWindow::Expired, 6.0),
        (Status::stream_closed(), RetryWindow::Expired, 6.0),
        (Status::deadline_exceeded(), RetryWindow::Expired, 6.0),
        (
            peer.clone().into_application_error(),
            RetryWindow::Expired,
            6.0,
        ),
        (peer.clone(), RetryWindow::Cancelled, 6.0),
        (peer, RetryWindow::Expired, 5.0),
    ] {
        let mut backoff = 0;
        let decision = policy_retry_delay(
            Some(&bucket),
            Some(&policy),
            &status,
            PolicyAttempt::Retained(1),
            &mut backoff,
            false,
            window,
        )
        .await;
        assert!(matches!(decision, PolicyDecision::Declined));
        assert_eq!(bucket.tokens().await, tokens);
        assert_eq!(backoff, 0);
    }
}

#[tokio::test]
async fn cancellation_preserves_only_a_direct_peer_refusal() {
    let (bucket, policy, peer) = retry_fixture();
    let refusal = peer
        .clone()
        .with_retry_pushback(crate::Pushback::DoNotRetry);
    for (policy, status, tokens) in [
        (None, peer, 6.0),
        (None, refusal.clone().into_application_error(), 6.0),
        (Some(&policy), refusal.clone(), 6.0),
        (None, refusal, 5.0),
    ] {
        let mut backoff = 0;
        let decision = policy_retry_delay(
            Some(&bucket),
            policy,
            &status,
            PolicyAttempt::Retained(1),
            &mut backoff,
            false,
            RetryWindow::Cancelled,
        )
        .await;
        assert!(matches!(decision, PolicyDecision::Declined));
        assert_eq!(bucket.tokens().await, tokens);
        assert_eq!(backoff, 0);
    }
}

#[tokio::test]
async fn replay_overflow_ignores_local_transport_and_cancelled_failures() {
    let (bucket, policy, peer) = retry_fixture();
    for (status, window) in [
        (Status::unavailable("local"), RetryWindow::Open),
        (Status::stream_closed(), RetryWindow::Open),
        (peer, RetryWindow::Cancelled),
    ] {
        let mut backoff = 0;
        let decision = policy_retry_delay(
            Some(&bucket),
            Some(&policy),
            &status,
            PolicyAttempt::ReplayOverflow,
            &mut backoff,
            false,
            window,
        )
        .await;
        assert!(matches!(decision, PolicyDecision::Declined));
        assert_eq!(bucket.tokens().await, 6.0);
        assert_eq!(backoff, 0);
    }
}

#[test]
fn peer_deadline_processed_after_the_attempt_timer_remains_a_peer_status() {
    let now = tokio::time::Instant::now();
    let mut status = Status::deadline_exceeded();
    assert!(attempt_timed_out(&status, Some(now), None));
    assert!(!attempt_timed_out(&status, Some(now), Some(now)));
    // Processing can be delayed past the timer, even for a prompt rejection.
    status.set_peer_metadata(crate::metadata::Metadata::default());
    assert!(!attempt_timed_out(&status, Some(now), None));
}

#[cfg(test)]
mod hedge_schedule_tests {
    #![allow(clippy::expect_used, clippy::panic, reason = "hedge test assertions")]

    use super::{HedgeEvent, HedgeReadiness, HedgeSchedule, next_hedge_event};
    use crate::rpc_cancel::RpcCancel;
    use crate::status::Pushback;
    use std::time::Duration;
    use tokio::sync::{Mutex, mpsc};

    #[test]
    fn queued_nonfatal_responses_keep_separate_sends() {
        let now = tokio::time::Instant::now();
        let mut schedule = HedgeSchedule::new(5, Some(Duration::from_secs(10)), now);
        schedule.nonfatal(None, 2, now);
        schedule.nonfatal(None, 2, now);
        schedule.nonfatal(None, 2, now);
        assert_eq!(schedule.pending, 2);
        assert_eq!(schedule.at, None);
        schedule.sent(1, Some(Duration::from_secs(10)), now);
        assert_eq!(schedule.pending, 1);
        assert_eq!(schedule.at, None);
        schedule.sent(0, Some(Duration::from_secs(10)), now);
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, None);
    }

    #[test]
    fn delay_replaces_pending_and_refusal_stays_sticky() {
        let now = tokio::time::Instant::now();
        let mut schedule = HedgeSchedule::new(5, Some(Duration::from_secs(10)), now);
        schedule.nonfatal(None, 3, now);
        schedule.nonfatal(None, 3, now);
        assert_eq!(schedule.pending, 2);
        schedule.nonfatal(Some(Pushback::Delay(Duration::from_secs(3))), 3, now);
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, Some(now + Duration::from_secs(3)));
        schedule.nonfatal(Some(Pushback::DoNotRetry), 3, now);
        assert!(schedule.stopped);
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, None);
        schedule.nonfatal(None, 3, now);
        assert!(schedule.stopped);
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, None);
    }

    #[test]
    fn delayed_pushback_replaces_pending_then_restores_normal_delay() {
        let now = tokio::time::Instant::now();
        let mut schedule = HedgeSchedule::new(5, Some(Duration::from_secs(10)), now);
        schedule.nonfatal(None, 3, now);
        schedule.nonfatal(None, 3, now);
        assert_eq!(schedule.pending, 2);
        schedule.nonfatal(Some(Pushback::Delay(Duration::from_secs(3))), 3, now);
        assert_eq!(schedule.pending, 0, "pushback must replace pending sends");
        assert_eq!(schedule.at, Some(now + Duration::from_secs(3)));
        schedule.timer_elapsed();
        assert_eq!(schedule.pending, 1);
        schedule.sent(
            2,
            Some(Duration::from_secs(10)),
            now + Duration::from_secs(3),
        );
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, Some(now + Duration::from_secs(13)));
    }

    #[test]
    fn zero_pushback_and_unset_delay_resume_immediately() {
        let now = tokio::time::Instant::now();
        let mut schedule = HedgeSchedule::new(5, None, now);
        assert_eq!(schedule.pending, 4);
        schedule.nonfatal(Some(Pushback::Delay(Duration::ZERO)), 4, now);
        assert_eq!(schedule.pending, 1);
        schedule.sent(3, None, now);
        assert_eq!(schedule.pending, 3);
        assert_eq!(schedule.at, None);
    }

    #[tokio::test(start_paused = true)]
    async fn held_throttle_does_not_hide_a_completed_outcome() {
        let gate = Mutex::new(());
        let held = gate.lock().await;
        let (tx, mut rx) = mpsc::channel::<u8>(2);
        let permit = async {
            let _held = gate.lock().await;
            true
        };
        let cancel = RpcCancel::new();
        let wait = next_hedge_event(
            cancel,
            None,
            None,
            rx.recv(),
            HedgeReadiness {
                attempts: true,
                pending: true,
                timer: false,
            },
            permit,
        );
        tokio::pin!(wait);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), &mut wait)
                .await
                .is_err()
        );
        tx.send(7).await.expect("queue outcome");
        let event = tokio::time::timeout(Duration::from_secs(1), &mut wait)
            .await
            .expect("outcome must interrupt the held throttle");
        assert!(matches!(event, HedgeEvent::Outcome(Some(7))));
        drop(held);
    }

    #[tokio::test]
    async fn queued_outcome_precedes_a_ready_throttle() {
        let gate = Mutex::new(());
        let held = gate.lock().await;
        let (tx, mut rx) = mpsc::channel::<u8>(2);
        tx.send(7).await.expect("queue outcome");
        drop(held);
        let permit = async {
            let _held = gate.lock().await;
            true
        };
        let event = next_hedge_event(
            RpcCancel::new(),
            None,
            None,
            rx.recv(),
            HedgeReadiness {
                attempts: true,
                pending: true,
                timer: false,
            },
            permit,
        )
        .await;
        assert!(
            matches!(event, HedgeEvent::Outcome(Some(7))),
            "queued outcome must precede ready permission"
        );
    }

    #[tokio::test]
    async fn held_throttle_processes_refusal_before_dispatch() {
        let now = tokio::time::Instant::now();
        let gate = Mutex::new(());
        let held = gate.lock().await;
        let (tx, mut rx) = mpsc::channel(2);
        let mut schedule = HedgeSchedule::new(3, Some(Duration::from_secs(10)), now);
        schedule.nonfatal(None, 1, now);
        assert_eq!(schedule.pending, 1);
        tx.send(Pushback::DoNotRetry).await.expect("queue refusal");
        let permit = async {
            let _held = gate.lock().await;
            true
        };
        let event = next_hedge_event(
            RpcCancel::new(),
            None,
            None,
            rx.recv(),
            HedgeReadiness {
                attempts: true,
                pending: true,
                timer: false,
            },
            permit,
        )
        .await;
        let HedgeEvent::Outcome(Some(pushback)) = event else {
            panic!("refusal must precede a blocked send");
        };
        schedule.nonfatal(Some(pushback), 1, now);
        assert!(schedule.stopped);
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, None);
        drop(held);
    }

    #[tokio::test]
    async fn held_throttle_processes_delay_before_dispatch() {
        let now = tokio::time::Instant::now();
        let gate = Mutex::new(());
        let held = gate.lock().await;
        let (tx, mut rx) = mpsc::channel(2);
        let mut schedule = HedgeSchedule::new(4, Some(Duration::from_secs(10)), now);
        schedule.nonfatal(None, 2, now);
        schedule.nonfatal(None, 2, now);
        assert_eq!(schedule.pending, 2);
        tx.send(Pushback::Delay(Duration::from_secs(3)))
            .await
            .expect("queue delay");
        let permit = async {
            let _held = gate.lock().await;
            true
        };
        let event = next_hedge_event(
            RpcCancel::new(),
            None,
            None,
            rx.recv(),
            HedgeReadiness {
                attempts: true,
                pending: true,
                timer: false,
            },
            permit,
        )
        .await;
        let HedgeEvent::Outcome(Some(pushback)) = event else {
            panic!("delay must precede a blocked send");
        };
        schedule.nonfatal(Some(pushback), 2, now);
        assert_eq!(schedule.pending, 0);
        assert_eq!(schedule.at, Some(now + Duration::from_secs(3)));
        drop(held);
    }

    #[tokio::test]
    async fn held_throttle_keeps_multiple_nonfatal_sends_separate() {
        let now = tokio::time::Instant::now();
        let gate = Mutex::new(());
        let held = gate.lock().await;
        let (tx, mut rx) = mpsc::channel::<()>(2);
        let mut schedule = HedgeSchedule::new(5, Some(Duration::from_secs(10)), now);
        tx.send(()).await.expect("first outcome");
        tx.send(()).await.expect("second outcome");
        for _ in 0..2 {
            let permit = async {
                let _held = gate.lock().await;
                true
            };
            let event = next_hedge_event(
                RpcCancel::new(),
                None,
                None,
                rx.recv(),
                HedgeReadiness {
                    attempts: true,
                    pending: true,
                    timer: false,
                },
                permit,
            )
            .await;
            assert!(matches!(event, HedgeEvent::Outcome(Some(()))));
            schedule.nonfatal(None, 2, now);
        }
        assert_eq!(schedule.pending, 2);
        drop(held);
        for remaining in [1, 0] {
            let permit = async {
                let _held = gate.lock().await;
                true
            };
            let event = next_hedge_event(
                RpcCancel::new(),
                None,
                None,
                rx.recv(),
                HedgeReadiness {
                    attempts: true,
                    pending: true,
                    timer: false,
                },
                permit,
            )
            .await;
            assert!(matches!(event, HedgeEvent::Permission(true)));
            schedule.sent(remaining, Some(Duration::from_secs(10)), now);
        }
        assert_eq!(schedule.pending, 0);
    }

    #[tokio::test]
    async fn cancellation_and_deadline_precede_a_held_throttle() {
        for cancelled in [true, false] {
            let gate = Mutex::new(());
            let held = gate.lock().await;
            let (_tx, mut rx) = mpsc::channel::<u8>(1);
            let cancel = RpcCancel::new();
            if cancelled {
                cancel.signal();
            }
            let deadline = (!cancelled).then(tokio::time::Instant::now);
            let permit = async {
                let _held = gate.lock().await;
                true
            };
            let event = next_hedge_event(
                cancel,
                deadline,
                None,
                rx.recv(),
                HedgeReadiness {
                    attempts: true,
                    pending: true,
                    timer: false,
                },
                permit,
            )
            .await;
            assert!(if cancelled {
                matches!(event, HedgeEvent::Cancelled)
            } else {
                matches!(event, HedgeEvent::Deadline)
            });
            drop(held);
        }
    }
}

#[cfg(test)]
mod hedge_stream_accounting_tests {
    use super::HedgeStreamAccounting;
    use crate::channelz::{Registry, SocketParent, SocketSecurity};

    #[test]
    fn failed_stream_then_success_counts_each_stream_once() {
        let registry = Registry::global_shared();
        let channel = registry.register_channel("hedge accounting test", "hedge accounting");
        let socket = registry.register_socket(
            SocketParent::Channel(channel.id()),
            None,
            None,
            None,
            SocketSecurity::None,
            false,
        );
        let entry = registry.socket(socket.id()).expect("registered socket");
        {
            let mut first = HedgeStreamAccounting::start(Some(socket.id()));
            first.finish(false);
        }
        {
            let mut second = HedgeStreamAccounting::start(Some(socket.id()));
            second.finish(true);
        }
        assert_eq!(entry.streams_started(), 2);
        assert_eq!(entry.streams_failed(), 1);
        assert_eq!(entry.streams_succeeded(), 1);
        assert_eq!(entry.messages_sent(), 1);
        assert_eq!(entry.messages_received(), 1);
    }
}

#[cfg(test)]
mod hedge_panic_priority_tests {
    #![allow(clippy::expect_used, clippy::panic, reason = "hedge priority tests")]

    use super::{HedgeEvent, HedgeReadiness, next_hedge_event};
    use crate::rpc_cancel::RpcCancel;
    use std::time::Duration;
    use tokio::task::JoinSet;

    async fn panicked_task() -> JoinSet<()> {
        let mut tasks = JoinSet::new();
        let handle = tasks.spawn(async { panic!("completed hedge panic") });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !handle.is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("child task completed");
        tasks
    }

    fn ready() -> HedgeReadiness {
        HedgeReadiness {
            attempts: true,
            pending: true,
            timer: false,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn ready_cancel_deadline_and_panic_follow_priority() {
        let mut tasks = panicked_task().await;
        let cancel = RpcCancel::new();
        cancel.signal();
        let event = next_hedge_event(
            cancel,
            None,
            None,
            tasks.join_next(),
            ready(),
            std::future::ready(true),
        )
        .await;
        assert!(
            matches!(event, HedgeEvent::Cancelled),
            "ready cancellation must beat child panic"
        );

        let mut tasks = panicked_task().await;
        let event = next_hedge_event(
            RpcCancel::new(),
            Some(tokio::time::Instant::now() - Duration::from_secs(1)),
            None,
            tasks.join_next(),
            ready(),
            std::future::ready(true),
        )
        .await;
        assert!(
            matches!(event, HedgeEvent::Deadline),
            "ready deadline must beat child panic"
        );

        let mut tasks = panicked_task().await;
        let event = next_hedge_event(
            RpcCancel::new(),
            None,
            None,
            tasks.join_next(),
            ready(),
            std::future::ready(true),
        )
        .await;
        assert!(
            matches!(event, HedgeEvent::Outcome(Some(Err(error))) if error.is_panic()),
            "ready child panic must beat throttle permission"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn selected_success_aborts_a_later_panicking_attempt() {
        let mut tasks = JoinSet::<u8>::new();
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let pending = tasks.spawn(async move {
            let _released = wait.await.is_ok();
            panic!("the later attempt must be aborted");
        });
        let winner = tasks.spawn(async { 7_u8 });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !winner.is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("winner finished");
        let event = next_hedge_event(
            RpcCancel::new(),
            None,
            None,
            tasks.join_next(),
            HedgeReadiness {
                attempts: true,
                pending: false,
                timer: false,
            },
            std::future::ready(true),
        )
        .await;
        assert!(matches!(event, HedgeEvent::Outcome(Some(Ok(7)))));
        drop(tasks);
        tokio::time::timeout(Duration::from_secs(5), async {
            while !pending.is_finished() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("losing attempt aborted");
        assert!(release.send(()).is_err(), "losing future was dropped");
    }
}

#[cfg(test)]
mod retained_hedge_socket_tests {
    use super::HedgeStreamAccounting;
    use crate::channelz::{Registry, SocketParent, SocketSecurity};
    use std::sync::Arc;

    #[test]
    fn retains_one_owner_until_terminal_accounting() {
        for unregister in [false, true] {
            let registry = Registry::global_shared();
            let channel = registry.register_channel("retained hedge socket", "test");
            let subchannel = registry.register_subchannel(channel.id(), "test child");
            let sub = registry.subchannel(subchannel.id()).expect("subchannel");
            let mut socket = Some(registry.register_socket(
                SocketParent::Subchannel(subchannel.id()),
                None,
                None,
                None,
                SocketSecurity::None,
                false,
            ));
            let id = socket.as_ref().expect("socket").id();
            let entry = registry.socket(id).expect("socket entry");
            let weak = Arc::downgrade(&entry);
            let before = Arc::strong_count(&entry);
            let guard = HedgeStreamAccounting::start(Some(id));
            assert_eq!(Arc::strong_count(&entry), before + 1);
            assert_eq!(sub.calls_started(), 1);
            drop(entry);
            if unregister {
                drop(socket.take());
                assert!(registry.socket(id).is_none());
            }
            assert!(weak.upgrade().is_some(), "guard retains socket entry");
            std::thread::spawn(move || drop(guard))
                .join()
                .expect("finish on fresh thread");
            assert_eq!(sub.calls_failed(), 1);
            if !unregister {
                assert!(weak.upgrade().is_some(), "registry retains live socket");
                drop(socket.take());
            }
            assert!(weak.upgrade().is_none(), "terminal guard releases entry");
        }
    }

    #[test]
    fn unregister_before_cross_thread_drop_still_balances_subchannel() {
        let registry = Registry::global_shared();
        let channel = registry.register_channel("cross-thread hedge", "test");
        let subchannel = registry.register_subchannel(channel.id(), "test child");
        let sub = registry.subchannel(subchannel.id()).expect("subchannel");
        let socket = registry.register_socket(
            SocketParent::Subchannel(subchannel.id()),
            None,
            None,
            None,
            SocketSecurity::None,
            false,
        );
        let guard = HedgeStreamAccounting::start(Some(socket.id()));
        drop(socket);
        std::thread::spawn(move || drop(guard))
            .join()
            .expect("finish on fresh thread");
        assert_eq!(sub.calls_started(), 1);
        assert_eq!(sub.calls_failed(), 1, "unregistered socket still ends");
    }

    #[test]
    fn registered_cross_thread_drop_balances_subchannel() {
        let registry = Registry::global_shared();
        let channel = registry.register_channel("registered hedge socket", "test");
        let subchannel = registry.register_subchannel(channel.id(), "test child");
        let sub = registry.subchannel(subchannel.id()).expect("subchannel");
        let socket = registry.register_socket(
            SocketParent::Subchannel(subchannel.id()),
            None,
            None,
            None,
            SocketSecurity::None,
            false,
        );
        let guard = HedgeStreamAccounting::start(Some(socket.id()));
        std::thread::spawn(move || drop(guard))
            .join()
            .expect("finish on fresh thread");
        assert_eq!(sub.calls_started(), 1);
        assert_eq!(sub.calls_failed(), 1, "registered socket still ends");
        drop(socket);
    }

    #[test]
    fn starting_after_unregister_does_not_record_a_phantom_stream() {
        let registry = Registry::global_shared();
        let channel = registry.register_channel("gone hedge socket", "test");
        let subchannel = registry.register_subchannel(channel.id(), "test child");
        let sub = registry.subchannel(subchannel.id()).expect("subchannel");
        let socket = registry.register_socket(
            SocketParent::Subchannel(subchannel.id()),
            None,
            None,
            None,
            SocketSecurity::None,
            false,
        );
        let id = socket.id();
        drop(socket);
        drop(HedgeStreamAccounting::start(Some(id)));
        drop(HedgeStreamAccounting::start(None));
        assert_eq!(sub.calls_started(), 0);
        assert_eq!(sub.calls_failed(), 0);
    }
}
