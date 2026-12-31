//! JSON service config: method config, retry/hedging policy, throttling, LB selection.
//!
//! Implements the client-side service-config schema from gRPC A6 (retry,
//! hedging, throttling), A21 (error handling), and A24 (LB policy config).
//! Parse with [`ServiceConfig::parse`], attach with
//! [`crate::Channel::service_config`], and look up the per-method entry with
//! [`ServiceConfig::method_config`].
//!
//! Unknown top-level and per-method fields are ignored so newer configs keep
//! working. A config that fails validation is [`Code::InvalidArgument`]; per
//! A21 a method whose own entry is invalid fails when it is called, which is
//! why [`ServiceConfig::parse`] validates eagerly and reports the first bad
//! entry.

use crate::status::{Code, Status};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// A parsed gRPC service config document.
///
/// Distinct from [`crate::ChannelConfig`]: that is typed `Copy` handshake
/// fields; this is the JSON document a resolver (or the application) supplies.
#[derive(Clone, Debug)]
pub struct ServiceConfig {
    methods: Vec<MethodConfigEntry>,
    lb_policies: Vec<LbPolicyConfig>,
    throttling: Option<RetryThrottling>,
    health_service_name: Option<String>,
    health_check_config: bool,
    max_connections: Option<std::num::NonZeroU32>,
}

/// One `methodConfig` entry plus the names it covers.
#[derive(Clone, Debug)]
struct MethodConfigEntry {
    names: Vec<MethodName>,
    config: MethodConfig,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PolicyValidation {
    All,
    FirstRegistered,
}

impl ServiceConfig {
    /// One entry that covers every method (an xDS route).
    #[cfg(feature = "xds")]
    pub(crate) fn for_every_method(config: MethodConfig) -> Self {
        Self {
            methods: vec![MethodConfigEntry {
                names: vec![MethodName::default()],
                config,
            }],
            lb_policies: Vec::new(),
            throttling: None,
            health_service_name: None,
            health_check_config: false,
            max_connections: None,
        }
    }

    /// Parse a JSON service-config document.
    ///
    /// Returns [`Code::InvalidArgument`] naming the first invalid entry.
    /// Unknown fields are ignored. Duplicate method names are rejected.
    pub fn parse(json: &str) -> Result<Self, Status> {
        Self::parse_json(json, PolicyValidation::All)
    }

    /// Resolve policy preference after the channel has registered its factories.
    pub(crate) fn parse_for_resolver(json: &str) -> Result<Self, Status> {
        Self::parse_json(json, PolicyValidation::FirstRegistered)
    }

    fn parse_json(json: &str, validation: PolicyValidation) -> Result<Self, Status> {
        let value: serde_json::Value = serde_json::from_str(json).map_err(|e| {
            Status::invalid_argument(format!("service config is not valid JSON: {e}"))
        })?;
        Self::from_value(&value, validation)
    }

    /// Parse an already-decoded JSON value (for resolvers that merge documents).
    ///
    /// Distinct from [`Self::parse`]: that takes the raw document text; this
    /// takes a decoded value so a resolver can overlay DNS-TXT and bootstrap
    /// fragments before validating once.
    pub fn parse_value(value: &serde_json::Value) -> Result<Self, Status> {
        Self::from_value(value, PolicyValidation::All)
    }

    fn from_value(value: &serde_json::Value, validation: PolicyValidation) -> Result<Self, Status> {
        let obj = value
            .as_object()
            .ok_or_else(|| Status::invalid_argument("service config must be a JSON object"))?;
        let mut methods = Vec::new();
        if let Some(list) = obj.get("methodConfig") {
            let list = list.as_array().ok_or_else(|| {
                Status::invalid_argument("service config methodConfig must be an array")
            })?;
            for (index, entry) in list.iter().enumerate() {
                methods.push(parse_method_entry(index, entry)?);
            }
        }
        check_duplicate_names(&methods)?;
        let lb_policies = if let Some(list) = obj.get("loadBalancingConfig") {
            parse_lb_list(list, validation)?
        } else if let Some(legacy) = obj.get("loadBalancingPolicy") {
            // A2's original DNS example uses a policy name. A24 gives the
            // modern ordered list precedence whenever it is present.
            let name = legacy
                .as_str()
                .ok_or_else(|| Status::invalid_argument("loadBalancingPolicy must be a string"))?;
            vec![parse_named_lb(
                &name.to_ascii_lowercase(),
                &serde_json::json!({}),
            )?]
        } else {
            Vec::new()
        };
        let throttling = obj
            .get("retryThrottling")
            .map(parse_throttling)
            .transpose()?;
        let max_connections = parse_connection_scaling(obj.get("connectionScaling"))?;
        let health = match obj.get("healthCheckConfig") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Object(config)) => Some(config),
            Some(_) => {
                return Err(Status::invalid_argument(
                    "healthCheckConfig must be an object or null",
                ));
            }
        };
        let health_service_name = health
            .and_then(|hc| hc.get("serviceName"))
            .filter(|value| !value.is_null())
            .map(|v| {
                parse_json_string(v).map_err(|e| at("healthCheckConfig.serviceName".to_owned(), e))
            })
            .transpose()?
            .filter(|name| !name.is_empty());
        Ok(Self {
            methods,
            lb_policies,
            throttling,
            health_service_name,
            health_check_config: health.is_some(),
            max_connections,
        })
    }

    /// The method config covering `service`/`method`, most specific first.
    ///
    /// An entry naming both service and method wins over a service-only entry,
    /// which wins over the empty default entry. Returns `None` when no entry
    /// covers the call.
    #[must_use]
    pub fn method_config(&self, service: &str, method: &str) -> Option<&MethodConfig> {
        // Specificity wins over document order: exact, then service-wide,
        // then global. Duplicates are rejected at parse, so each rank holds
        // at most one entry covering a call and the pick is deterministic.
        let mut best: Option<(u8, &MethodConfig)> = None;
        for entry in &self.methods {
            for name in &entry.names {
                if name.matches(service, method) {
                    let rank = name.specificity();
                    if best.is_none_or(|(r, _)| rank > r) {
                        best = Some((rank, &entry.config));
                    }
                }
            }
        }
        best.map(|(_, config)| config)
    }

    /// The `loadBalancingConfig` list in preference order (first is preferred).
    ///
    /// The channel uses the first entry it supports and skips the rest, per
    /// A24. Resolver documents keep valid alternatives in order and omit
    /// unparseable payloads after that selection. Empty when no LB config is set.
    #[must_use]
    pub fn lb_policies(&self) -> &[LbPolicyConfig] {
        &self.lb_policies
    }

    /// The `retryThrottling` budget, if the document sets one.
    #[must_use]
    pub fn retry_throttling(&self) -> Option<&RetryThrottling> {
        self.throttling.as_ref()
    }

    /// `connectionScaling.maxConnectionsPerSubchannel` (gRFC A105), if set.
    ///
    /// [`crate::ChannelConfig::max_connections_per_subchannel_limit`] bounds
    /// the value that a channel uses.
    pub fn max_connections_per_subchannel(&self) -> Option<u32> {
        self.max_connections.map(std::num::NonZeroU32::get)
    }

    /// The nonempty `healthCheckConfig.serviceName`, if set.
    ///
    /// An omitted, null or empty name selects server-wide health when
    /// [health checking](Self::health_check_config) is enabled.
    #[must_use]
    pub fn health_service_name(&self) -> Option<&str> {
        self.health_service_name.as_deref()
    }

    /// Whether the document opts in to health checking with an object (A17).
    /// An empty object enables server-wide checking. A missing or null
    /// `healthCheckConfig` disables it. [`crate::ChannelConfig`] can still
    /// turn checking off.
    #[must_use]
    pub fn health_check_config(&self) -> bool {
        self.health_check_config
    }

    /// Whether the document carries any method entries, LB config, or throttling.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.methods.is_empty() && self.lb_policies.is_empty() && self.throttling.is_none()
    }
}

/// A `methodConfig.name` selector: empty service/method fields are wildcards.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MethodName {
    /// Service name, or empty for all services.
    pub service: String,
    /// Method name, or empty for all methods of the service.
    pub method: String,
}

impl MethodName {
    /// Whether this selector names one exact method.
    #[must_use]
    fn is_exact(&self) -> bool {
        !self.service.is_empty() && !self.method.is_empty()
    }

    /// Whether this selector is a service-wide default.
    #[must_use]
    fn is_service_default(&self) -> bool {
        !self.service.is_empty() && self.method.is_empty()
    }

    /// Whether this selector covers the call.
    #[must_use]
    fn matches(&self, service: &str, method: &str) -> bool {
        (self.service.is_empty() || self.service == service)
            && (self.method.is_empty() || self.method == method)
    }

    /// Match rank: exact (2) beats service-wide (1) beats global (0).
    #[must_use]
    fn specificity(&self) -> u8 {
        u8::from(self.is_exact()) * 2 + u8::from(self.is_service_default())
    }
}

/// Per-method behavior: timeouts, caps, and retry/hedging policy.
///
/// A method carries at most one of [`Self::retry_policy`] and
/// [`Self::hedging_policy`]; a document setting both on one method is invalid.
#[derive(Clone, Debug, Default)]
pub struct MethodConfig {
    /// Names this entry covers, in document order.
    pub names: Vec<MethodName>,
    /// Default `waitForReady` for calls without an explicit overlay.
    pub wait_for_ready: Option<bool>,
    /// Default call timeout for calls without an explicit overlay.
    pub timeout: Option<Duration>,
    /// `maxRequestMessageBytes`, if set.
    pub max_request_message_bytes: Option<usize>,
    /// `maxResponseMessageBytes`, if set.
    pub max_response_message_bytes: Option<usize>,
    /// A6 retry policy, if set.
    pub retry_policy: Option<RetryPolicy>,
    /// A6 hedging policy, if set.
    pub hedging_policy: Option<HedgingPolicy>,
}

/// A6 retry policy for one method.
#[derive(Clone, Debug)]
pub struct RetryPolicy {
    /// Maximum attempts including the first. Parsed values above 5 are
    /// treated as 5, per A6.
    pub max_attempts: u32,
    /// First backoff delay.
    pub initial_backoff: Duration,
    /// Backoff cap.
    pub max_backoff: Duration,
    /// Backoff multiplier, always positive.
    pub backoff_multiplier: f64,
    /// Per-attempt receive timeout, if set.
    pub per_attempt_recv_timeout: Option<Duration>,
    /// Status codes eligible for retry. An empty set requires a per-attempt
    /// receive timeout and permits retries only when that timer expires.
    pub retryable_status_codes: BTreeSet<Code>,
}

/// A6 hedging policy for one method.
#[derive(Clone, Debug)]
pub struct HedgingPolicy {
    /// Maximum attempts including the first. Parsed values above 5 are
    /// treated as 5, per A6.
    pub max_attempts: u32,
    /// Delay before issuing the next hedged attempt, if set. `None` means
    /// hedging is effectively immediate once the previous attempt is sent.
    pub hedging_delay: Option<Duration>,
    /// Statuses that do not commit the call: the client keeps waiting for a
    /// better outcome from an outstanding attempt. Empty means every
    /// non-OK status commits.
    pub non_fatal_status_codes: BTreeSet<Code>,
}

/// A6 retry-throttling budget shared by every method on the channel.
#[derive(Clone, Debug)]
pub struct RetryThrottling {
    /// Token bucket capacity. Service config JSON accepts values greater than zero and at most 1000.
    pub max_tokens: f64,
    /// Tokens refunded per successful call.
    pub token_ratio: f64,
}

/// Runtime token bucket for [`RetryThrottling`].
///
/// Starts full at `max_tokens`. Each qualifying failure removes one token.
/// Each successful call refunds `token_ratio`, capped at `max_tokens`. A retry (or
/// a hedged send past the first) is allowed only while more than half the
/// bucket remains.
///
/// Retained as a public API for consumers of the published alpha release.
/// Channel-level observations are also available through
/// [`crate::Channel::retry_stats`].
#[derive(Debug)]
pub struct RetryThrottler {
    initial: TokenUnits,
    // Lets a test suspend these operations. Outside tests they never wait: a
    // call that its caller stopped polling could be handed a fair lock and
    // block every other call on the channel.
    #[cfg(test)]
    gate: tokio::sync::Mutex<()>,
    tokens: AtomicU64,
    // Serializes resolver changes and stores balances with finer precision.
    #[allow(
        clippy::disallowed_types,
        reason = "short synchronous arithmetic only; never held across await"
    )]
    guarded: std::sync::Mutex<TokenBalance>,
}

#[derive(Clone, Copy, Debug)]
struct TokenUnits {
    capacity_units: f64,
    refill_units: f64,
    units_per_token: f64,
}

impl TokenUnits {
    fn new(config: &RetryThrottling) -> Self {
        // All integral milli-token counts in a service-config bucket (at most
        // one million) are exactly representable in f64. Round-trip the value:
        // a decimal like 1.001 need not multiply to an exact integer in binary.
        fn milli_tokens(value: f64) -> Option<f64> {
            let milli = (value * 1000.0).round();
            (value > 0.0 && value <= 1000.0 && milli / 1000.0 == value).then_some(milli)
        }

        // A single credit cannot refill beyond capacity. Keep the prior
        // arithmetic for finer precision or unchecked public constructor inputs.
        let credit = if config.token_ratio.is_finite() {
            config.token_ratio.min(config.max_tokens)
        } else {
            config.token_ratio
        };
        let milli = milli_tokens(config.max_tokens).zip(milli_tokens(credit));
        let (capacity_units, refill_units, units_per_token) = match milli {
            Some((capacity, credit)) => (capacity, credit, 1000.0),
            None => (config.max_tokens, config.token_ratio, 1.0),
        };
        Self {
            capacity_units,
            refill_units,
            units_per_token,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct TokenBalance {
    rules: TokenUnits,
    remaining: f64,
}

impl TokenBalance {
    fn tokens(self) -> f64 {
        self.remaining / self.rules.units_per_token
    }

    fn allows_retry(self) -> bool {
        // Halving a subnormal capacity can round the strict boundary upwards.
        self.remaining * 2.0 > self.rules.capacity_units
    }

    fn rescale(self, rules: TokenUnits) -> Self {
        let remaining = if self.remaining == self.rules.capacity_units {
            rules.capacity_units
        } else if rules.units_per_token == 1000.0 {
            self.rescaled_milli_tokens(rules.capacity_units)
        } else {
            let ratio = rules.capacity_units / self.rules.capacity_units;
            if ratio.is_normal() {
                self.remaining * ratio
            } else {
                // The ratio may overflow or underflow even when the result is finite.
                (self.remaining / self.rules.capacity_units) * rules.capacity_units
            }
        };
        Self {
            rules,
            remaining: remaining.clamp(0.0, rules.capacity_units),
        }
    }

    /// Floor the surviving fraction to whole milli-tokens, including when
    /// the old bucket used the finer public floating-point representation.
    fn rescaled_milli_tokens(self, capacity: f64) -> f64 {
        let old_capacity = self.rules.capacity_units;
        let numerator = self.remaining * capacity;
        let estimate = (numerator / old_capacity).floor();
        let at_least = |count| {
            let threshold = old_capacity * count;
            if numerator == threshold {
                // Integer multipliers and bounded capacities keep both products
                // finite. FMA recovers their rounding errors, even at subnormal
                // boundaries, so a balance just below a milli-token stays below.
                self.remaining.mul_add(capacity, -numerator)
                    >= old_capacity.mul_add(count, -threshold)
            } else {
                numerator > threshold
            }
        };
        // At most 1,000,000 milli-tokens: rounding can cross one integer.
        if at_least(estimate + 1.0) {
            estimate + 1.0
        } else if at_least(estimate) {
            estimate
        } else {
            estimate - 1.0
        }
    }
}

// Validated capacities and effective credits fit in one million milli-tokens.
// Pack the rules and balance together for ordinary decimal service configs so
// a completion never debits one generation against another generation's limit.
const CONFIGURED: u64 = 1 << 63;
const GUARDED: u64 = u64::MAX;
const UNIT_BITS: u32 = 20;
const UNIT_MASK: u64 = (1 << UNIT_BITS) - 1;

impl TokenBalance {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "milli-token capacity, effective credit and balance are nonnegative whole counts <= 1,000,000"
    )]
    fn encoded(self) -> u64 {
        if self.rules.units_per_token != 1000.0 {
            return GUARDED;
        }
        CONFIGURED
            | ((self.rules.capacity_units as u64) << (2 * UNIT_BITS))
            | ((self.rules.refill_units as u64) << UNIT_BITS)
            | self.remaining as u64
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "each extracted count fits in 20 bits"
    )]
    fn decode(bits: u64, initial: TokenUnits) -> Self {
        if bits & CONFIGURED == 0 {
            return Self {
                rules: initial,
                remaining: f64::from_bits(bits),
            };
        }
        debug_assert_ne!(bits, GUARDED);
        Self {
            rules: TokenUnits {
                capacity_units: ((bits >> (2 * UNIT_BITS)) & UNIT_MASK) as f64,
                refill_units: ((bits >> UNIT_BITS) & UNIT_MASK) as f64,
                units_per_token: 1000.0,
            },
            remaining: (bits & UNIT_MASK) as f64,
        }
    }
}

#[derive(Clone, Copy)]
enum TokenChange {
    Debit,
    Credit,
    Read,
}

impl TokenChange {
    fn apply(self, balance: TokenBalance) -> TokenBalance {
        let rules = balance.rules;
        let remaining = match self {
            Self::Debit => (balance.remaining - rules.units_per_token).max(0.0),
            Self::Credit => (balance.remaining + rules.refill_units).min(rules.capacity_units),
            Self::Read => balance.remaining,
        };
        TokenBalance { rules, remaining }
    }

    fn apply_configured(self, bits: u64) -> u64 {
        let previous = bits & UNIT_MASK;
        let remaining = match self {
            Self::Debit => previous.saturating_sub(1000),
            Self::Credit => {
                let credit = (bits >> UNIT_BITS) & UNIT_MASK;
                let capacity = (bits >> (2 * UNIT_BITS)) & UNIT_MASK;
                (previous + credit).min(capacity)
            }
            Self::Read => previous,
        };
        (bits & !UNIT_MASK) | remaining
    }
}

impl RetryThrottler {
    /// Build a full bucket from the config.
    #[must_use]
    pub fn new(config: &RetryThrottling) -> Self {
        let rules = TokenUnits::new(config);
        let full = TokenBalance {
            rules,
            remaining: rules.capacity_units,
        };
        // Unchecked public inputs may produce a signed or non-finite balance.
        // Reserve the sign bit for encoded rules only on validated inputs.
        let bits = if rules.units_per_token == 1000.0 {
            full.encoded()
        } else if rules.capacity_units.is_finite()
            && rules.capacity_units > 0.0
            && rules.refill_units.is_finite()
            && rules.refill_units > 0.0
        {
            full.remaining.to_bits()
        } else {
            GUARDED
        };
        Self {
            initial: rules,
            #[cfg(test)]
            gate: tokio::sync::Mutex::new(()),
            tokens: AtomicU64::new(bits),
            guarded: full.into(),
        }
    }

    /// Preserve the fraction remaining under new rules and every racing
    /// settlement. Calls that captured older policies keep this same bucket.
    fn reconfigure(&self, config: &RetryThrottling) {
        let rules = TokenUnits::new(config);
        let mut guarded = self.guarded.lock().unwrap_or_else(|e| e.into_inner());
        let mut bits = self.tokens.load(Ordering::Relaxed);
        loop {
            let previous = if bits == GUARDED {
                *guarded
            } else {
                TokenBalance::decode(bits, self.initial)
            };
            let next = previous.rescale(rules);
            let next_bits = next.encoded();
            if next_bits == GUARDED {
                *guarded = next;
            }
            match self.tokens.compare_exchange_weak(
                bits,
                next_bits,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(current) => bits = current,
            }
        }
    }

    // Specialize Debit, Credit and Read at their call sites on the settlement path.
    #[inline(always)]
    fn update_tokens(&self, change: TokenChange) -> TokenBalance {
        let mut previous = self.tokens.load(Ordering::Relaxed);
        loop {
            let next = if previous & CONFIGURED == 0 {
                change
                    .apply(TokenBalance::decode(previous, self.initial))
                    .remaining
                    .to_bits()
            } else if previous != GUARDED {
                change.apply_configured(previous)
            } else {
                let mut balance = self.guarded.lock().unwrap_or_else(|e| e.into_inner());
                previous = self.tokens.load(Ordering::Relaxed);
                if previous != GUARDED {
                    continue;
                }
                *balance = change.apply(*balance);
                return *balance;
            };
            if next == previous {
                return TokenBalance::decode(next, self.initial);
            }
            match self.tokens.compare_exchange_weak(
                previous,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return TokenBalance::decode(next, self.initial),
                Err(current) => previous = current,
            }
        }
    }

    fn debit_units(&self) -> TokenBalance {
        self.update_tokens(TokenChange::Debit)
    }

    fn credit_units(&self) -> TokenBalance {
        self.update_tokens(TokenChange::Credit)
    }

    /// Credit an accepted response before returning it to the caller.
    /// Awaiting admission here could yield after the response hooks ran.
    pub(crate) fn success(&self) {
        self.credit_units();
    }

    /// Record a qualifying failure. Returns the remaining tokens.
    pub async fn on_failure(&self) -> f64 {
        #[cfg(test)]
        let _guard = self.gate.lock().await;
        self.debit_units().tokens()
    }

    /// Settle before another poll can drop the call and lose a peer refusal.
    /// Decide from this debit's balance, before a later credit or resolver
    /// update can change what a separate read would see.
    pub(crate) fn debit_allows_retry(&self) -> bool {
        self.debit_units().allows_retry()
    }

    /// Record a successful call. Returns the remaining tokens.
    pub async fn on_success(&self) -> f64 {
        #[cfg(test)]
        let _guard = self.gate.lock().await;
        self.credit_units().tokens()
    }

    /// Whether another retry or hedged send is allowed right now.
    pub async fn retry_allowed(&self) -> bool {
        #[cfg(test)]
        let _guard = self.gate.lock().await;
        self.update_tokens(TokenChange::Read).allows_retry()
    }

    /// Hold the token mutex for deterministic internal contention tests.
    #[cfg(test)]
    pub(crate) async fn hold_tokens_for_test(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.gate.lock().await
    }

    /// Current token balance, for tests and telemetry.
    pub async fn tokens(&self) -> f64 {
        #[cfg(test)]
        let _guard = self.gate.lock().await;
        self.update_tokens(TokenChange::Read).tokens()
    }
}

/// The bucket and failure codes selected when a streaming or hedged call starts.
pub(crate) struct CallRetryThrottle {
    bucket: Arc<RetryThrottler>,
    retryable_codes: u32,
}

impl CallRetryThrottle {
    pub(crate) fn new(bucket: &Arc<RetryThrottler>, codes: Option<&BTreeSet<Code>>) -> Self {
        let retryable_codes = codes.map_or(0, |codes| {
            codes
                .iter()
                .fold(0, |mask, &code| mask | (1 << code as u32))
        });
        Self {
            bucket: Arc::clone(bucket),
            retryable_codes,
        }
    }

    pub(crate) fn success(&self) {
        self.bucket.success();
    }

    pub(crate) async fn retry_allowed(&self) -> bool {
        self.bucket.retry_allowed().await
    }

    /// Charge a qualifying failure synchronously. An attempt can finish while
    /// the coordinator is waiting for admission to send a different hedge.
    pub(crate) fn failure_allows_retry(&self, status: &Status) -> bool {
        if self.retryable_codes & (1 << status.code() as u32) != 0
            || matches!(status.retry_pushback(), Some(crate::Pushback::DoNotRetry))
        {
            return self.bucket.debit_allows_retry();
        }
        true
    }
}

/// An `loadBalancingConfig` entry: one policy plus its config object.
///
/// Unknown policy names parse as [`Self::Unknown`] so selection can skip them
/// per A24 instead of failing the whole document.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum LbPolicyConfig {
    /// `pick_first` with optional address-list shuffling (A62/A113).
    PickFirst {
        /// Shuffle the address list before connecting.
        shuffle_address_list: bool,
    },
    /// `round_robin`.
    RoundRobin,
    /// Client-side weighted round robin (A58).
    WeightedRoundRobin(WeightedRoundRobinConfig),
    /// Request-hash ring (A42/A76).
    RingHash(RingHashConfig),
    /// Power-of-N-choices least-loaded pick (A48).
    LeastRequest(LeastRequestConfig),
    /// Rendezvous subsetting over a child policy (A68).
    RandomSubsetting(RandomSubsettingConfig),
    /// Priority failover across localities (A56).
    Priority(PriorityConfig),
    /// Heuristic ejection over a child policy (A50).
    OutlierDetection(OutlierDetectionConfig),
    /// A policy from a registered [`LbPolicyFactory`](crate::lb::LbPolicyFactory)
    /// outside this crate.
    Custom(CustomLbConfig),
    /// A policy name this kernel does not implement. Selection skips it.
    Unknown(String),
}

/// The `loadBalancingConfig` entry of a custom policy.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CustomLbConfig {
    /// Registered policy name.
    pub name: String,
    /// The options object, as JSON.
    pub options: String,
}

impl LbPolicyConfig {
    /// Policy name as it appears in `loadBalancingConfig`, for
    /// registry selection (A24).
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::PickFirst { .. } => "pick_first",
            Self::RoundRobin => "round_robin",
            Self::WeightedRoundRobin(_) => "weighted_round_robin",
            Self::RingHash(_) => "ring_hash",
            Self::LeastRequest(_) => "least_request",
            Self::RandomSubsetting(_) => "random_subsetting_experimental",
            Self::Priority(_) => "priority",
            Self::OutlierDetection(_) => "outlier_detection",
            Self::Custom(config) => &config.name,
            Self::Unknown(name) => name,
        }
    }

    /// Whether this entry's subtree contains a ring that consumes
    /// request hashes. Wrappers recurse into their child lists; a
    /// ring entry always counts (its `pick_hash` uses whatever hash
    /// the channel derived, even when its own header is unset).
    #[must_use]
    pub fn uses_request_hash(&self) -> bool {
        match self {
            Self::RingHash(_) => true,
            Self::RandomSubsetting(config) => {
                config.child_policy.iter().any(Self::uses_request_hash)
            }
            Self::Priority(config) => config
                .children
                .values()
                .flat_map(|child| child.config.iter())
                .any(Self::uses_request_hash),
            Self::OutlierDetection(config) => {
                config.child_policy.iter().any(Self::uses_request_hash)
            }
            Self::PickFirst { .. }
            | Self::RoundRobin
            | Self::WeightedRoundRobin(_)
            | Self::LeastRequest(_)
            | Self::Custom(_)
            | Self::Unknown(_) => false,
        }
    }

    /// First non-empty `request_hash_header` in the subtree, for
    /// wrappers that must derive a hash synchronously without
    /// consulting their (possibly lazy) children. Ring picks use the
    /// derived hash regardless of which entry named the header.
    #[must_use]
    pub fn first_hash_header(&self) -> Option<&str> {
        match self {
            Self::RingHash(config) if !config.request_hash_header.is_empty() => {
                Some(config.request_hash_header.as_str())
            }
            Self::RandomSubsetting(config) => {
                config.child_policy.iter().find_map(Self::first_hash_header)
            }
            Self::Priority(config) => config
                .children
                .values()
                .flat_map(|child| child.config.iter())
                .find_map(Self::first_hash_header),
            Self::OutlierDetection(config) => {
                config.child_policy.iter().find_map(Self::first_hash_header)
            }
            Self::RingHash(_)
            | Self::PickFirst { .. }
            | Self::RoundRobin
            | Self::WeightedRoundRobin(_)
            | Self::LeastRequest(_)
            | Self::Custom(_)
            | Self::Unknown(_) => None,
        }
    }
}

/// A58 client-side weighted-round-robin tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedRoundRobinConfig {
    /// Enable out-of-band ORCA utilization reports.
    pub enable_oob_load_report: bool,
    /// How often OOB reports are sampled. Default 10s.
    pub oob_reporting_period: Duration,
    /// New endpoints get the average weight during this window. Default 10s.
    pub blackout_period: Duration,
    /// How often weights are recomputed. Default 1s.
    pub weight_update_period: Duration,
    /// Weights older than this expire. Default 3m.
    pub weight_expiration_period: Duration,
    /// Penalty added to the utilization of endpoints with errors.
    pub error_utilization_penalty: f64,
    /// ORCA metric names for computing utilization (A114). Empty means
    /// the A58 `application_utilization`-then-`cpu_utilization` fallback.
    pub metric_names_for_computing_utilization: Vec<String>,
}

impl Default for WeightedRoundRobinConfig {
    fn default() -> Self {
        Self {
            enable_oob_load_report: false,
            oob_reporting_period: Duration::from_secs(10),
            blackout_period: Duration::from_secs(10),
            weight_update_period: Duration::from_secs(1),
            weight_expiration_period: Duration::from_secs(180),
            error_utilization_penalty: 1.0,
            metric_names_for_computing_utilization: Vec::new(),
        }
    }
}

/// A48 least-request tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct LeastRequestConfig {
    /// Candidates sampled per pick. Default 2, clamped to [2, 10]
    /// at parse (below 2 rejects, above 10 clamps).
    pub choice_count: u32,
}

impl Default for LeastRequestConfig {
    fn default() -> Self {
        Self { choice_count: 2 }
    }
}

/// A68 rendezvous-subsetting tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct RandomSubsettingConfig {
    /// Subset size; required, must be > 0. Larger than the address
    /// list keeps every address.
    pub subset_size: u64,
    /// Child policy list (a `loadBalancingConfig`-shaped array);
    /// required, first registered entry wins. Nested subsetting is
    /// rejected.
    pub child_policy: Vec<LbPolicyConfig>,
}

/// A56 priority-failover tunables.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PriorityConfig {
    /// Named children; names decouple children from priority slots so
    /// updates can move a child across priorities without recreating
    /// it. Sorted for deterministic iteration.
    pub children: BTreeMap<String, PriorityChildConfig>,
    /// Child names in decreasing priority order (first is highest).
    /// May be empty; the runtime then reports TRANSIENT_FAILURE.
    pub priorities: Vec<String>,
}

/// One A56 priority child entry.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PriorityChildConfig {
    /// Child policy list; the first registered entry wins at build.
    pub config: Vec<LbPolicyConfig>,
    /// Ignore reresolution requests from this child (A37). Parsed;
    /// inert until children can request reresolution.
    pub ignore_reresolution_requests: bool,
}

/// A50 outlier-detection tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct OutlierDetectionConfig {
    /// Sweep interval; ejections, unejections, and multiplier decay
    /// all happen on this cadence. Default 10s.
    pub interval: Duration,
    /// Base ejection duration, multiplied by the per-address ejection
    /// count. Default 30s.
    pub base_ejection_time: Duration,
    /// Ejection duration cap. Default: 300s or base, whichever larger.
    pub max_ejection_time: Option<Duration>,
    /// Ejection cap in percent of the address list. Default 10.
    pub max_ejection_percent: u32,
    /// Success-rate detector; absent disables it.
    pub success_rate_ejection: Option<SuccessRateEjectionConfig>,
    /// Failure-percentage detector; absent disables it.
    pub failure_percentage_ejection: Option<FailurePercentageEjectionConfig>,
    /// Child policy list; the first registered entry wins at build.
    pub child_policy: Vec<LbPolicyConfig>,
}

impl Default for OutlierDetectionConfig {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(10),
            base_ejection_time: Duration::from_secs(30),
            max_ejection_time: None,
            max_ejection_percent: 10,
            success_rate_ejection: None,
            failure_percentage_ejection: None,
            child_policy: Vec::new(),
        }
    }
}

/// A50 success-rate ejection tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct SuccessRateEjectionConfig {
    /// Stdev factor in per-mille: an address ejects when its success
    /// rate is below `mean - stdev * factor / 1000`. Default 1900.
    pub stdev_factor: u32,
    /// Percent chance an outlier is actually ejected. Default 100.
    pub enforcement_percentage: u32,
    /// Minimum qualifying addresses to run the detector. Default 5.
    pub minimum_hosts: u32,
    /// Minimum per-address requests in the interval to qualify it.
    /// Default 100.
    pub request_volume: u32,
}

impl Default for SuccessRateEjectionConfig {
    fn default() -> Self {
        Self {
            stdev_factor: 1900,
            enforcement_percentage: 100,
            minimum_hosts: 5,
            request_volume: 100,
        }
    }
}

/// A50 failure-percentage ejection tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct FailurePercentageEjectionConfig {
    /// Eject when failures * 100 / total strictly exceeds this.
    /// Default 85.
    pub threshold: u32,
    /// Percent chance an outlier is actually ejected. Default 100.
    pub enforcement_percentage: u32,
    /// Minimum qualifying addresses to run the detector. Default 5.
    pub minimum_hosts: u32,
    /// Minimum per-address requests in the interval to qualify it.
    /// Default 50.
    pub request_volume: u32,
}

impl Default for FailurePercentageEjectionConfig {
    fn default() -> Self {
        Self {
            threshold: 85,
            enforcement_percentage: 100,
            minimum_hosts: 5,
            request_volume: 50,
        }
    }
}

/// A42/A76 ring-hash tunables.
#[derive(Clone, Debug, PartialEq)]
pub struct RingHashConfig {
    /// Minimum ring entries. Default 1024.
    pub min_ring_size: u64,
    /// Maximum ring entries. Default 4096.
    pub max_ring_size: u64,
    /// Request header to hash for non-xDS picks (A76). Empty means
    /// the xDS hash policy, which fails picks without xDS.
    pub request_hash_header: String,
}

impl Default for RingHashConfig {
    fn default() -> Self {
        Self {
            min_ring_size: 1024,
            max_ring_size: 4096,
            request_hash_header: String::new(),
        }
    }
}

/// Re-exported for call sites that only name this module.
pub use crate::status::Pushback;

/// Read A6 pushback from a received status.
///
/// The wire layer parses `grpc-retry-pushback-ms` into
/// [`Status::retry_pushback`] on receipt (`grpc-*` keys are never user
/// metadata, so there is nothing to read from [`crate::Metadata`]).
/// Returns `None` when the peer sent no pushback.
#[must_use]
pub fn pushback_delay(status: &Status) -> Option<Pushback> {
    status.retry_pushback()
}

/// A6 backoff for the `n`th retry (`n = 0` is the first retry).
///
/// `initial * multiplier^n`, capped at `max`, with ±20% uniform jitter.
/// The jitter source is a process-mixed splitmix64: unpredictable enough for
/// backoff decorrelation, not a cryptographic secret.
#[must_use]
pub fn retry_backoff(
    initial: Duration,
    max: Duration,
    multiplier: f64,
    retry_index: u32,
) -> Duration {
    let exp = i32::try_from(retry_index).unwrap_or(i32::MAX);
    let base = initial.as_secs_f64() * multiplier.powi(exp);
    let capped = base.min(max.as_secs_f64()).max(0.0);
    let jitter = 0.8 + 0.4 * jitter_unit(retry_index);
    Duration::from_secs_f64(capped * jitter)
}

fn jitter_unit(salt: u32) -> f64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0x1234_5678);
    let count = COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    let mut z = nanos
        .wrapping_add(count)
        .wrapping_add(u64::from(salt).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    // Top 53 bits as a unit fraction.
    #[allow(clippy::cast_precision_loss, reason = "u64>>11 fits in f64 exactly")]
    let unit = ((z >> 11) as f64) / ((1u64 << 53) as f64);
    unit
}

// --- parsing ---------------------------------------------------------------

/// Attach the JSON path to a parse error so every `InvalidArgument`
/// names the offending entry/field.
fn at(path: String, err: Status) -> Status {
    Status::invalid_argument(format!("{path}: {}", err.message()))
}

fn parse_method_entry(
    index: usize,
    entry: &serde_json::Value,
) -> Result<MethodConfigEntry, Status> {
    let obj = entry.as_object().ok_or_else(|| {
        Status::invalid_argument(format!("methodConfig[{index}] must be an object"))
    })?;
    let names = match obj.get("name") {
        None => vec![MethodName::default()],
        Some(names) => {
            let names = names.as_array().ok_or_else(|| {
                Status::invalid_argument(format!("methodConfig[{index}].name must be an array"))
            })?;
            if names.is_empty() {
                // An empty selector list covers everything, like a missing one.
                vec![MethodName::default()]
            } else {
                names
                    .iter()
                    .enumerate()
                    .map(|(ni, n)| parse_method_name(index, ni, n))
                    .collect::<Result<Vec<_>, _>>()?
            }
        }
    };
    let ctx = |field: &str| format!("methodConfig[{index}].{field}");
    let wait_for_ready = obj
        .get("waitForReady")
        .map(|v| parse_json_bool(v).map_err(|e| at(ctx("waitForReady"), e)))
        .transpose()?;
    let timeout = obj
        .get("timeout")
        .map(|v| parse_json_duration(v).map_err(|e| at(ctx("timeout"), e)))
        .transpose()?;
    let max_request_message_bytes = obj
        .get("maxRequestMessageBytes")
        .map(|v| parse_byte_limit(v).map_err(|e| at(ctx("maxRequestMessageBytes"), e)))
        .transpose()?;
    let max_response_message_bytes = obj
        .get("maxResponseMessageBytes")
        .map(|v| parse_byte_limit(v).map_err(|e| at(ctx("maxResponseMessageBytes"), e)))
        .transpose()?;
    let retry_policy = obj
        .get("retryPolicy")
        .map(|v| parse_retry_policy(index, v))
        .transpose()?;
    let hedging_policy = obj
        .get("hedgingPolicy")
        .map(|v| parse_hedging_policy(index, v))
        .transpose()?;
    if retry_policy.is_some() && hedging_policy.is_some() {
        return Err(Status::invalid_argument(format!(
            "methodConfig[{index}] sets both retryPolicy and hedgingPolicy"
        )));
    }
    Ok(MethodConfigEntry {
        names: names.clone(),
        config: MethodConfig {
            names,
            wait_for_ready,
            timeout,
            max_request_message_bytes,
            max_response_message_bytes,
            retry_policy,
            hedging_policy,
        },
    })
}

fn parse_method_name(
    index: usize,
    ni: usize,
    value: &serde_json::Value,
) -> Result<MethodName, Status> {
    let obj = value.as_object().ok_or_else(|| {
        Status::invalid_argument(format!(
            "methodConfig[{index}].name[{ni}] must be an object"
        ))
    })?;
    let service = obj
        .get("service")
        .map(|v| {
            parse_json_string(v)
                .map_err(|e| at(format!("methodConfig[{index}].name[{ni}].service"), e))
        })
        .transpose()?
        .unwrap_or_default();
    let method = obj
        .get("method")
        .map(|v| {
            parse_json_string(v)
                .map_err(|e| at(format!("methodConfig[{index}].name[{ni}].method"), e))
        })
        .transpose()?
        .unwrap_or_default();
    if service.is_empty() && !method.is_empty() {
        return Err(Status::invalid_argument(format!(
            "methodConfig[{index}].name[{ni}] sets method without service"
        )));
    }
    Ok(MethodName { service, method })
}

fn check_duplicate_names(methods: &[MethodConfigEntry]) -> Result<(), Status> {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for entry in methods {
        for name in &entry.names {
            let key = (name.service.clone(), name.method.clone());
            if !seen.insert(key) {
                return Err(Status::invalid_argument(format!(
                    "duplicate methodConfig name {}/{}",
                    name.service, name.method
                )));
            }
        }
    }
    Ok(())
}

fn parse_retry_policy(index: usize, value: &serde_json::Value) -> Result<RetryPolicy, Status> {
    let obj = value.as_object().ok_or_else(|| {
        Status::invalid_argument(format!(
            "methodConfig[{index}].retryPolicy must be an object"
        ))
    })?;
    let max_attempts = parse_max_attempts(index, obj, "retryPolicy")?;
    let initial_backoff = parse_required_duration(index, obj, "retryPolicy", "initialBackoff")?;
    let max_backoff = parse_required_duration(index, obj, "retryPolicy", "maxBackoff")?;
    let multiplier_path = format!("methodConfig[{index}].retryPolicy.backoffMultiplier");
    let Some(multiplier_raw) = obj.get("backoffMultiplier") else {
        return Err(Status::invalid_argument(format!(
            "{multiplier_path} is required"
        )));
    };
    let Some(backoff_multiplier) = multiplier_raw.as_f64() else {
        return Err(Status::invalid_argument(format!(
            "{multiplier_path} must be a number, found {multiplier_raw}"
        )));
    };
    if !backoff_multiplier.is_finite() || backoff_multiplier <= 0.0 {
        return Err(Status::invalid_argument(format!(
            "{multiplier_path} must be a positive finite number, found {multiplier_raw}"
        )));
    }
    let per_attempt_recv_timeout = obj
        .get("perAttemptRecvTimeout")
        .map(|v| {
            parse_json_duration(v).map_err(|e| {
                at(
                    format!("methodConfig[{index}].retryPolicy.perAttemptRecvTimeout"),
                    e,
                )
            })
        })
        .transpose()?;
    let codes_path = format!("methodConfig[{index}].retryPolicy.retryableStatusCodes");
    let codes = obj
        .get("retryableStatusCodes")
        .ok_or_else(|| Status::invalid_argument(format!("{codes_path} is required")))?;
    let retryable_status_codes = parse_status_codes(codes, &codes_path)?;
    if retryable_status_codes.is_empty() && per_attempt_recv_timeout.is_none() {
        return Err(Status::invalid_argument(format!(
            "{codes_path} must not be empty without perAttemptRecvTimeout"
        )));
    }
    Ok(RetryPolicy {
        max_attempts,
        initial_backoff,
        max_backoff,
        backoff_multiplier,
        per_attempt_recv_timeout,
        retryable_status_codes,
    })
}

fn parse_hedging_policy(index: usize, value: &serde_json::Value) -> Result<HedgingPolicy, Status> {
    let obj = value.as_object().ok_or_else(|| {
        Status::invalid_argument(format!(
            "methodConfig[{index}].hedgingPolicy must be an object"
        ))
    })?;
    let max_attempts = parse_max_attempts(index, obj, "hedgingPolicy")?;
    let hedging_delay = obj
        .get("hedgingDelay")
        .map(|v| {
            parse_json_duration(v).map_err(|e| {
                at(
                    format!("methodConfig[{index}].hedgingPolicy.hedgingDelay"),
                    e,
                )
            })
        })
        .transpose()?;
    let non_fatal_status_codes = match obj.get("nonFatalStatusCodes") {
        Some(codes) => parse_status_codes(
            codes,
            &format!("methodConfig[{index}].hedgingPolicy.nonFatalStatusCodes"),
        )?,
        None => BTreeSet::new(),
    };
    Ok(HedgingPolicy {
        max_attempts,
        hedging_delay,
        non_fatal_status_codes,
    })
}

fn parse_status_codes(value: &serde_json::Value, path: &str) -> Result<BTreeSet<Code>, Status> {
    let items = value
        .as_array()
        .ok_or_else(|| Status::invalid_argument(format!("{path} must be an array")))?;
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            // The wire API maps unrecognized numbers to UNKNOWN. A service config
            // must reject them so it cannot silently enable retries for another code.
            let code = match item {
                serde_json::Value::String(name) => Code::from_str(name)
                    .or_else(|_| Code::from_str(&name.to_ascii_uppercase()))
                    .ok(),
                serde_json::Value::Number(n) => n
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .and_then(|n| {
                        let code = Code::from_i32(n);
                        (code.to_i32() == n).then_some(code)
                    }),
                _ => None,
            };
            code.ok_or_else(|| {
                Status::invalid_argument(format!("{path}[{index}]: unknown status {item}"))
            })
        })
        .collect()
}

fn parse_max_attempts(
    index: usize,
    obj: &serde_json::Map<String, serde_json::Value>,
    policy: &str,
) -> Result<u32, Status> {
    let path = format!("methodConfig[{index}].{policy}.maxAttempts");
    let Some(raw) = obj.get("maxAttempts") else {
        return Err(Status::invalid_argument(format!("{path} is required")));
    };
    let Some(attempts) = raw.as_u64() else {
        return Err(Status::invalid_argument(format!(
            "{path} must be an integer, found {raw}"
        )));
    };
    if attempts < 2 {
        return Err(Status::invalid_argument(format!(
            "{path} must be at least 2, found {attempts}"
        )));
    }
    Ok(u32::try_from(attempts.min(5)).unwrap_or(5))
}

fn parse_required_duration(
    index: usize,
    obj: &serde_json::Map<String, serde_json::Value>,
    policy: &str,
    field: &str,
) -> Result<Duration, Status> {
    let path = format!("methodConfig[{index}].{policy}.{field}");
    let Some(raw) = obj.get(field) else {
        return Err(Status::invalid_argument(format!("{path} is required")));
    };
    parse_json_duration(raw).map_err(|e| at(path, e))
}

/// Zero is the proto default, so it means that the field is not set.
fn parse_connection_scaling(
    value: Option<&serde_json::Value>,
) -> Result<Option<std::num::NonZeroU32>, Status> {
    let invalid = |what| Status::invalid_argument(format!("connectionScaling{what}"));
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let value = value
        .as_object()
        .ok_or_else(|| invalid(" must be an object"))?
        .get("maxConnectionsPerSubchannel");
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let n = value.as_u64().and_then(|n| u32::try_from(n).ok());
    let n = n.ok_or_else(|| invalid(".maxConnectionsPerSubchannel must be a uint32"))?;
    Ok(std::num::NonZeroU32::new(n))
}

fn parse_throttling(value: &serde_json::Value) -> Result<RetryThrottling, Status> {
    let obj = value
        .as_object()
        .ok_or_else(|| Status::invalid_argument("retryThrottling must be an object"))?;
    let max_tokens = parse_throttle_field(obj, "maxTokens")?;
    if max_tokens > 1000.0 {
        return Err(Status::invalid_argument(
            "retryThrottling.maxTokens must be at most 1000",
        ));
    }
    let token_ratio = parse_throttle_field(obj, "tokenRatio")?;
    Ok(RetryThrottling {
        max_tokens,
        token_ratio,
    })
}

fn parse_throttle_field(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<f64, Status> {
    let path = format!("retryThrottling.{field}");
    let Some(raw) = obj.get(field) else {
        return Err(Status::invalid_argument(format!("{path} is required")));
    };
    let Some(n) = raw.as_f64() else {
        return Err(Status::invalid_argument(format!(
            "{path} must be a number, found {raw}"
        )));
    };
    if !n.is_finite() || n <= 0.0 {
        return Err(Status::invalid_argument(format!(
            "{path} must be a positive finite number, found {raw}"
        )));
    }
    Ok(n)
}

fn parse_lb_list(
    value: &serde_json::Value,
    validation: PolicyValidation,
) -> Result<Vec<LbPolicyConfig>, Status> {
    let list = value
        .as_array()
        .ok_or_else(|| Status::invalid_argument("loadBalancingConfig must be an array"))?;
    if list.is_empty() {
        return Err(Status::invalid_argument(
            "loadBalancingConfig must not be empty",
        ));
    }
    parse_lb_entries(list, validation)
}

fn parse_lb_entries(
    list: &[serde_json::Value],
    validation: PolicyValidation,
) -> Result<Vec<LbPolicyConfig>, Status> {
    let mut policies = Vec::new();
    let mut ignore_unused_errors = false;
    for value in list {
        let (name, options) = lb_entry_parts(value)?;
        match parse_named_lb(name, options) {
            Ok(policy) => policies.push(policy),
            Err(err) if !ignore_unused_errors => {
                // Only a previous registered policy can make this payload
                // irrelevant. Fully valid documents need no registry lookup here.
                if validation == PolicyValidation::All
                    || crate::lb::first_registered_policy(&policies).is_none()
                {
                    return Err(err);
                }
                ignore_unused_errors = true;
            }
            Err(_) => {}
        }
    }
    Ok(policies)
}

fn lb_entry_parts(value: &serde_json::Value) -> Result<(&str, &serde_json::Value), Status> {
    let obj = value
        .as_object()
        .ok_or_else(|| Status::invalid_argument("loadBalancingConfig entries must be objects"))?;
    if obj.len() != 1 {
        return Err(Status::invalid_argument(
            "loadBalancingConfig entries must hold exactly one policy",
        ));
    }
    let (name, config) = obj
        .iter()
        .next()
        .ok_or_else(|| Status::invalid_argument("loadBalancingConfig entry is empty"))?;
    Ok((name, config))
}

fn parse_named_lb(name: &str, config: &serde_json::Value) -> Result<LbPolicyConfig, Status> {
    match name {
        "pick_first" => {
            let shuffle_address_list = match config {
                serde_json::Value::Null => false,
                serde_json::Value::Object(options) => options
                    .get("shuffleAddressList")
                    .map(parse_json_bool)
                    .transpose()?
                    .unwrap_or(false),
                _ => {
                    return Err(Status::invalid_argument(
                        "pick_first config must be an object or null",
                    ));
                }
            };
            Ok(LbPolicyConfig::PickFirst {
                shuffle_address_list,
            })
        }
        "round_robin" => Ok(LbPolicyConfig::RoundRobin),
        "weighted_round_robin" => Ok(LbPolicyConfig::WeightedRoundRobin(parse_wrr(config)?)),
        // `ring_hash_experimental` is the A42/grpc-go/grpc-C++ spelling;
        // it normalizes to the same config as this repo's `ring_hash`.
        "ring_hash" | "ring_hash_experimental" => {
            Ok(LbPolicyConfig::RingHash(parse_ring_hash(config)?))
        }
        // Same experimental alias for A48's `least_request_experimental`.
        "least_request" | "least_request_experimental" => {
            Ok(LbPolicyConfig::LeastRequest(parse_least_request(config)?))
        }
        "random_subsetting_experimental" => Ok(LbPolicyConfig::RandomSubsetting(
            parse_random_subsetting(config)?,
        )),
        // A56's `priority_experimental` normalizes to `priority`.
        "priority" | "priority_experimental" => {
            Ok(LbPolicyConfig::Priority(parse_priority(config)?))
        }
        "outlier_detection" => Ok(LbPolicyConfig::OutlierDetection(parse_outlier_detection(
            config,
        )?)),
        other => {
            let options = config.to_string();
            match crate::lb::build_custom(other, &options) {
                Some(built) => {
                    // Built only to validate the options.
                    built?;
                    Ok(LbPolicyConfig::Custom(CustomLbConfig {
                        name: other.to_owned(),
                        options,
                    }))
                }
                None => Ok(LbPolicyConfig::Unknown(other.to_owned())),
            }
        }
    }
}

fn parse_wrr(value: &serde_json::Value) -> Result<WeightedRoundRobinConfig, Status> {
    let mut out = WeightedRoundRobinConfig::default();
    let Some(obj) = value.as_object() else {
        return Ok(out);
    };
    if let Some(v) = obj.get("enableOobLoadReport") {
        out.enable_oob_load_report = parse_json_bool(v)?;
    }
    if let Some(v) = obj.get("oobReportingPeriod") {
        out.oob_reporting_period = parse_json_duration(v)?;
    }
    if let Some(v) = obj.get("blackoutPeriod") {
        out.blackout_period = parse_json_duration(v)?;
    }
    if let Some(v) = obj.get("weightUpdatePeriod") {
        out.weight_update_period = parse_json_duration(v)?;
    }
    if let Some(v) = obj.get("weightExpirationPeriod") {
        out.weight_expiration_period = parse_json_duration(v)?;
    }
    if let Some(v) = obj.get("errorUtilizationPenalty") {
        out.error_utilization_penalty = v.as_f64().ok_or_else(|| {
            Status::invalid_argument(
                "weighted_round_robin.errorUtilizationPenalty must be a number",
            )
        })?;
        if out.error_utilization_penalty < 0.0 {
            return Err(Status::invalid_argument(
                "weighted_round_robin.errorUtilizationPenalty must not be negative",
            ));
        }
    }
    if let Some(v) = obj.get("metricNamesForComputingUtilization") {
        let names = v.as_array().ok_or_else(|| {
            Status::invalid_argument(
                "weighted_round_robin.metricNamesForComputingUtilization must be an array of strings",
            )
        })?;
        for name in names {
            out.metric_names_for_computing_utilization.push(
                name.as_str()
                    .ok_or_else(|| {
                        Status::invalid_argument(
                            "weighted_round_robin.metricNamesForComputingUtilization must be an array of strings",
                        )
                    })?
                    .to_owned(),
            );
        }
    }
    Ok(out)
}

fn parse_ring_hash(value: &serde_json::Value) -> Result<RingHashConfig, Status> {
    let mut out = RingHashConfig::default();
    let Some(obj) = value.as_object() else {
        return Ok(out);
    };
    if let Some(v) = obj.get("minRingSize") {
        out.min_ring_size = v.as_u64().ok_or_else(|| {
            Status::invalid_argument("ring_hash.minRingSize must be an unsigned integer")
        })?;
    }
    if let Some(v) = obj.get("maxRingSize") {
        out.max_ring_size = v.as_u64().ok_or_else(|| {
            Status::invalid_argument("ring_hash.maxRingSize must be an unsigned integer")
        })?;
    }
    if out.min_ring_size == 0 || out.max_ring_size < out.min_ring_size {
        return Err(Status::invalid_argument(
            "ring_hash requires 0 < minRingSize <= maxRingSize",
        ));
    }
    if let Some(v) = obj.get("requestHashHeader") {
        let header = v.as_str().ok_or_else(|| {
            Status::invalid_argument("ring_hash.requestHashHeader must be a string")
        })?;
        if http::HeaderName::from_str(header).is_err() {
            return Err(Status::invalid_argument(
                "ring_hash.requestHashHeader must be a valid header name",
            ));
        }
        if header.to_ascii_lowercase().ends_with("-bin") {
            return Err(Status::invalid_argument(
                "ring_hash.requestHashHeader must not be a binary header",
            ));
        }
        out.request_hash_header = header.to_owned();
    }
    Ok(out)
}

fn parse_least_request(value: &serde_json::Value) -> Result<LeastRequestConfig, Status> {
    let mut out = LeastRequestConfig::default();
    let Some(obj) = value.as_object() else {
        return Ok(out);
    };
    if let Some(v) = obj.get("choiceCount") {
        let count = v.as_u64().ok_or_else(|| {
            Status::invalid_argument("least_request.choiceCount must be an unsigned integer")
        })?;
        if count < 2 {
            return Err(Status::invalid_argument(
                "least_request.choiceCount must be at least 2",
            ));
        }
        out.choice_count = u32::try_from(count.min(10)).unwrap_or(10);
    }
    Ok(out)
}

fn parse_random_subsetting(value: &serde_json::Value) -> Result<RandomSubsettingConfig, Status> {
    let obj = value.as_object().ok_or_else(|| {
        Status::invalid_argument(
            "random_subsetting_experimental requires subsetSize and childPolicy",
        )
    })?;
    let subset_size = obj
        .get("subsetSize")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| {
            Status::invalid_argument(
                "random_subsetting_experimental.subsetSize must be an unsigned integer",
            )
        })?;
    if subset_size == 0 {
        return Err(Status::invalid_argument(
            "random_subsetting_experimental.subsetSize must be positive",
        ));
    }
    let child_policy: Vec<LbPolicyConfig> = obj
        .get("childPolicy")
        .ok_or_else(|| {
            Status::invalid_argument("random_subsetting_experimental requires childPolicy")
        })
        .and_then(|v| {
            let list = v.as_array().ok_or_else(|| {
                Status::invalid_argument(
                    "random_subsetting_experimental.childPolicy must be an array",
                )
            })?;
            if list.is_empty() {
                return Err(Status::invalid_argument(
                    "random_subsetting_experimental.childPolicy must not be empty",
                ));
            }
            parse_lb_entries(list, PolicyValidation::All)
        })?;
    if child_policy
        .iter()
        .any(|entry| matches!(entry, LbPolicyConfig::RandomSubsetting(_)))
    {
        return Err(Status::invalid_argument(
            "random_subsetting_experimental.childPolicy must not nest subsetting",
        ));
    }
    Ok(RandomSubsettingConfig {
        subset_size,
        child_policy,
    })
}

fn parse_priority(value: &serde_json::Value) -> Result<PriorityConfig, Status> {
    let mut out = PriorityConfig::default();
    let Some(obj) = value.as_object() else {
        return Ok(out);
    };
    if let Some(v) = obj.get("children") {
        let map = v
            .as_object()
            .ok_or_else(|| Status::invalid_argument("priority.children must be an object"))?;
        for (name, child) in map {
            let entry = child.as_object().ok_or_else(|| {
                Status::invalid_argument("priority.children entries must be objects")
            })?;
            let config = entry
                .get("config")
                .ok_or_else(|| {
                    Status::invalid_argument(format!("priority.children[{name}] requires config"))
                })
                .and_then(|v| parse_lb_list(v, PolicyValidation::All))?;
            let ignore = entry
                .get("ignoreReresolutionRequests")
                .map(parse_json_bool)
                .transpose()?
                .unwrap_or(false);
            out.children.insert(
                name.clone(),
                PriorityChildConfig {
                    config,
                    ignore_reresolution_requests: ignore,
                },
            );
        }
    }
    if let Some(v) = obj.get("priorities") {
        let list = v.as_array().ok_or_else(|| {
            Status::invalid_argument("priority.priorities must be an array of strings")
        })?;
        for name in list {
            let name = name.as_str().ok_or_else(|| {
                Status::invalid_argument("priority.priorities must be an array of strings")
            })?;
            if !out.children.contains_key(name) {
                return Err(Status::invalid_argument(format!(
                    "priority.priorities references unknown child {name:?}"
                )));
            }
            out.priorities.push(name.to_owned());
        }
    }
    Ok(out)
}

fn parse_percent_field(value: &serde_json::Value, field: &str) -> Result<u32, Status> {
    let n = value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| Status::invalid_argument(format!("{field} must be an unsigned integer")))?;
    if n > 100 {
        return Err(Status::invalid_argument(format!(
            "{field} must be at most 100"
        )));
    }
    Ok(n)
}

fn parse_u32_field(value: &serde_json::Value, field: &str) -> Result<u32, Status> {
    value
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| Status::invalid_argument(format!("{field} must be an unsigned integer")))
}

fn parse_success_rate_ejection(
    value: &serde_json::Value,
) -> Result<SuccessRateEjectionConfig, Status> {
    let mut out = SuccessRateEjectionConfig::default();
    let Some(obj) = value.as_object() else {
        return Err(Status::invalid_argument(
            "outlier_detection.successRateEjection must be an object",
        ));
    };
    if let Some(v) = obj.get("stdevFactor") {
        out.stdev_factor = parse_u32_field(v, "outlier_detection.successRateEjection.stdevFactor")?;
    }
    if let Some(v) = obj.get("enforcementPercentage") {
        out.enforcement_percentage = parse_percent_field(
            v,
            "outlier_detection.successRateEjection.enforcementPercentage",
        )?;
    }
    if let Some(v) = obj.get("minimumHosts") {
        out.minimum_hosts =
            parse_u32_field(v, "outlier_detection.successRateEjection.minimumHosts")?;
    }
    if let Some(v) = obj.get("requestVolume") {
        out.request_volume =
            parse_u32_field(v, "outlier_detection.successRateEjection.requestVolume")?;
    }
    Ok(out)
}

fn parse_failure_percentage_ejection(
    value: &serde_json::Value,
) -> Result<FailurePercentageEjectionConfig, Status> {
    let mut out = FailurePercentageEjectionConfig::default();
    let Some(obj) = value.as_object() else {
        return Err(Status::invalid_argument(
            "outlier_detection.failurePercentageEjection must be an object",
        ));
    };
    if let Some(v) = obj.get("threshold") {
        out.threshold =
            parse_percent_field(v, "outlier_detection.failurePercentageEjection.threshold")?;
    }
    if let Some(v) = obj.get("enforcementPercentage") {
        out.enforcement_percentage = parse_percent_field(
            v,
            "outlier_detection.failurePercentageEjection.enforcementPercentage",
        )?;
    }
    if let Some(v) = obj.get("minimumHosts") {
        out.minimum_hosts = parse_u32_field(
            v,
            "outlier_detection.failurePercentageEjection.minimumHosts",
        )?;
    }
    if let Some(v) = obj.get("requestVolume") {
        out.request_volume = parse_u32_field(
            v,
            "outlier_detection.failurePercentageEjection.requestVolume",
        )?;
    }
    Ok(out)
}

fn parse_outlier_detection(value: &serde_json::Value) -> Result<OutlierDetectionConfig, Status> {
    let mut out = OutlierDetectionConfig::default();
    let Some(obj) = value.as_object() else {
        return Err(Status::invalid_argument(
            "outlier_detection requires a config object with childPolicy",
        ));
    };
    if let Some(v) = obj.get("interval") {
        out.interval = parse_json_duration(v)?;
    }
    if let Some(v) = obj.get("baseEjectionTime") {
        out.base_ejection_time = parse_json_duration(v)?;
    }
    if let Some(v) = obj.get("maxEjectionTime") {
        out.max_ejection_time = Some(parse_json_duration(v)?);
    }
    if let Some(v) = obj.get("maxEjectionPercent") {
        out.max_ejection_percent = parse_percent_field(v, "outlier_detection.maxEjectionPercent")?;
    }
    if let Some(v) = obj.get("successRateEjection") {
        out.success_rate_ejection = Some(parse_success_rate_ejection(v)?);
    }
    if let Some(v) = obj.get("failurePercentageEjection") {
        out.failure_percentage_ejection = Some(parse_failure_percentage_ejection(v)?);
    }
    out.child_policy = obj
        .get("childPolicy")
        .ok_or_else(|| Status::invalid_argument("outlier_detection requires childPolicy"))
        .and_then(|v| parse_lb_list(v, PolicyValidation::All))?;
    Ok(out)
}

fn parse_json_bool(value: &serde_json::Value) -> Result<bool, Status> {
    value
        .as_bool()
        .ok_or_else(|| Status::invalid_argument(format!("expected a JSON boolean, found {value}")))
}

fn parse_json_string(value: &serde_json::Value) -> Result<String, Status> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| Status::invalid_argument(format!("expected a JSON string, found {value}")))
}

fn parse_byte_limit(value: &serde_json::Value) -> Result<usize, Status> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| {
            Status::invalid_argument(format!(
                "message byte limit must be an unsigned integer, found {value}"
            ))
        })
}

/// Parse a protobuf-JSON duration (`"3.2s"`).
fn parse_json_duration(value: &serde_json::Value) -> Result<Duration, Status> {
    let raw = parse_json_string(value)?;
    parse_duration_str(&raw)
        .ok_or_else(|| Status::invalid_argument(format!("invalid duration {raw:?}")))
}

pub(crate) fn parse_duration_str(raw: &str) -> Option<Duration> {
    let digits = raw.strip_suffix('s')?;
    if digits.is_empty() || digits.starts_with('-') {
        return None;
    }
    let (secs, frac) = match digits.split_once('.') {
        Some((s, f)) => (s, f),
        None => (digits, ""),
    };
    if frac.len() > 9 {
        return None;
    }
    let secs: u64 = if secs.is_empty() {
        0
    } else {
        secs.parse().ok()?
    };
    let mut nanos: u32 = if frac.is_empty() {
        0
    } else {
        frac.parse().ok()?
    };
    for _ in frac.len()..9 {
        nanos = nanos.checked_mul(10)?;
    }
    secs.checked_mul(1_000_000_000)
        .and_then(|ns| ns.checked_add(u64::from(nanos)))
        .map(Duration::from_nanos)
}

/// Shared, cloneable service-config handle for [`crate::Channel`].
///
/// Clones share one cell, so a resolver-delivered update adopted on the
/// lineage is visible to every clone. Manual
/// [`Channel::service_config`](crate::Channel::service_config) instead
/// replaces the handle, affecting only that clone, as before.
#[derive(Clone, Debug, Default)]
pub(crate) struct SharedServiceConfig {
    inner: Arc<SharedCell>,
}

#[derive(Debug, Default)]
struct SharedCell {
    #[allow(
        clippy::disallowed_types,
        reason = "short RwLock held only across an Arc clone or swap; never across await"
    )]
    state: std::sync::RwLock<Option<Arc<ServiceConfigState>>>,
    /// The connections that each backend may have, or 0. The pool reads this
    /// for every call.
    connections: Arc<std::sync::atomic::AtomicUsize>,
}

#[derive(Debug)]
pub(crate) struct ServiceConfigState {
    /// The parsed document.
    pub(crate) config: ServiceConfig,
    /// Channel-wide throttling bucket, if the document sets one.
    pub(crate) throttler: Option<Arc<RetryThrottler>>,
    /// This document belongs to one channel with immutable transport limits.
    pub(crate) health_frame: std::sync::OnceLock<Result<Arc<crate::wire::SegFrame>, Status>>,
}

impl SharedServiceConfig {
    /// Attach a parsed document, building its throttling bucket.
    pub(crate) fn new(config: ServiceConfig) -> Self {
        let shared = Self::default();
        shared.set(config);
        shared
    }

    /// Adopt a resolver document while preserving the continuously enabled retry budget.
    pub(crate) fn set(&self, config: ServiceConfig) {
        let mut state = self
            .inner
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let throttler = config.retry_throttling().map(|params| {
            if let Some((bucket, old)) = state.as_ref().and_then(|state| {
                state
                    .throttler
                    .as_ref()
                    .zip(state.config.retry_throttling())
            }) {
                if old.max_tokens != params.max_tokens || old.token_ratio != params.token_ratio {
                    bucket.reconfigure(params);
                }
                Arc::clone(bucket)
            } else {
                Arc::new(RetryThrottler::new(params))
            }
        });
        let connections = config.max_connections_per_subchannel().unwrap_or(0);
        self.inner.connections.store(
            usize::try_from(connections).unwrap_or(usize::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
        *state = Some(Arc::new(ServiceConfigState {
            config,
            throttler,
            health_frame: std::sync::OnceLock::new(),
        }));
    }

    pub(crate) fn connections(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        Arc::clone(&self.inner.connections)
    }

    /// The attached state, if any.
    pub(crate) fn get(&self) -> Option<Arc<ServiceConfigState>> {
        match self.inner.state.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_scaling_is_a_number_of_connections() {
        let max = |doc: &str| {
            ServiceConfig::parse(doc).map(|config| config.max_connections_per_subchannel())
        };
        assert_eq!(max("{}").unwrap(), None);
        assert_eq!(max(r#"{"connectionScaling":{}}"#).unwrap(), None);
        let four = r#"{"connectionScaling":{"maxConnectionsPerSubchannel":4}}"#;
        assert_eq!(max(four).unwrap(), Some(4));
        let zero = r#"{"connectionScaling":{"maxConnectionsPerSubchannel":0}}"#;
        assert_eq!(max(zero).unwrap(), None);
        for bad in ["-1", "1.5", "4294967296", "\"x\"", "[]"] {
            let doc = format!(r#"{{"connectionScaling":{{"maxConnectionsPerSubchannel":{bad}}}}}"#);
            assert!(max(&doc).is_err(), "{bad}");
        }
        assert!(max(r#"{"connectionScaling":4}"#).is_err());
    }

    #[test]
    fn health_check_config_requires_an_object_for_opt_in() {
        for json in [r#"{}"#, r#"{"healthCheckConfig":null}"#] {
            let config = ServiceConfig::parse(json).unwrap();
            assert!(!config.health_check_config());
            assert_eq!(config.health_service_name(), None);
        }
        for (payload, name) in [
            ("{}", None),
            (r#"{"serviceName":""}"#, None),
            (r#"{"serviceName":null}"#, None),
            (r#"{"serviceName":"ready","future":true}"#, Some("ready")),
        ] {
            let json = format!(r#"{{"healthCheckConfig":{payload}}}"#);
            let config = ServiceConfig::parse(&json).unwrap();
            assert!(config.health_check_config());
            assert_eq!(config.health_service_name(), name);
        }
        for payload in [r#""ready""#, "false", "7", "[]", r#"{"serviceName":7}"#] {
            let json = format!(r#"{{"healthCheckConfig":{payload}}}"#);
            let err = ServiceConfig::parse(&json).unwrap_err();
            assert_eq!(err.code(), Code::InvalidArgument, "{payload}");
            assert!(err.message().contains("healthCheckConfig"));
        }
    }

    #[test]
    fn pick_first_payload_shape() {
        for payload in [r#""wrong""#, "true", "7", "[]"] {
            let json = format!(r#"{{"loadBalancingConfig":[{{"pick_first":{payload}}}]}}"#);
            assert_eq!(
                ServiceConfig::parse(&json).unwrap_err().code(),
                Code::InvalidArgument,
                "{payload}"
            );
        }
        for (payload, shuffle) in [
            ("null", false),
            ("{}", false),
            (r#"{"shuffleAddressList":true}"#, true),
        ] {
            let json = format!(r#"{{"loadBalancingConfig":[{{"pick_first":{payload}}}]}}"#);
            let config = ServiceConfig::parse(&json).unwrap();
            assert!(matches!(
                config.lb_policies(),
                [LbPolicyConfig::PickFirst { shuffle_address_list }] if *shuffle_address_list == shuffle
            ));
        }
    }

    #[test]
    fn resolver_keeps_typed_alternatives_after_an_invalid_unused_payload() {
        crate::lb::ensure_default_policies_registered();
        let json = r#"{"loadBalancingConfig":[
            {"unknown_one":{}}, {"ring_hash_experimental":{}},
            {"pick_first":{"shuffleAddressList":"wrong"}},
            {"pick_first":"wrong"},
            {"pick_first":{"shuffleAddressList":true}}
        ]}"#;
        let doc = ServiceConfig::parse_for_resolver(json).unwrap();
        assert!(matches!(
            doc.lb_policies(),
            [
                LbPolicyConfig::Unknown(name),
                LbPolicyConfig::RingHash(_),
                LbPolicyConfig::PickFirst { shuffle_address_list: true }
            ] if name == "unknown_one"
        ));
        // Direct document parsing validates all supplied alternatives.
        assert!(ServiceConfig::parse(json).is_err());
        assert!(ServiceConfig::parse_value(&serde_json::from_str(json).unwrap()).is_err());
    }

    #[test]
    fn resolver_requires_single_policy_objects_even_after_selection() {
        crate::lb::ensure_default_policies_registered();
        for tail in [r#""malformed entry""#, "null", "{}", r#"{"a":{},"b":{}}"#] {
            let json = format!(r#"{{"loadBalancingConfig":[{{"pick_first":{{}}}},{tail}]}}"#);
            assert_eq!(
                ServiceConfig::parse_for_resolver(&json).unwrap_err().code(),
                Code::InvalidArgument
            );
        }
    }

    const FULL: &str = r#"{
        "loadBalancingConfig": [{"round_robin": {}}, {"pick_first": {"shuffleAddressList": true}}],
        "methodConfig": [
            {"name": [], "waitForReady": true},
            {"name": [{"service": "a.B"}], "timeout": "3s"},
            {"name": [{"service": "a.B", "method": "C"}],
             "retryPolicy": {
                 "maxAttempts": 3,
                 "initialBackoff": "0.1s",
                 "maxBackoff": "1s",
                 "backoffMultiplier": 2.0,
                 "retryableStatusCodes": ["UNAVAILABLE"]
             }},
            {"name": [{"service": "x.Y", "method": "Z"}],
             "hedgingPolicy": {"maxAttempts": 2, "nonFatalStatusCodes": ["UNAVAILABLE"]}}
        ],
        "retryThrottling": {"maxTokens": 10, "tokenRatio": 0.5},
        "healthCheckConfig": {"serviceName": "hc"},
        "unknownFutureField": {"ignored": true}
    }"#;

    #[test]
    fn parses_full_document() {
        let config = ServiceConfig::parse(FULL).unwrap();
        assert_eq!(config.lb_policies().len(), 2);
        assert!(matches!(
            config.lb_policies()[0],
            LbPolicyConfig::RoundRobin
        ));
        assert_eq!(config.health_service_name(), Some("hc"));
        assert!(!config.is_empty());
        let exact = config.method_config("a.B", "C").unwrap();
        assert!(exact.retry_policy.is_some());
        assert_eq!(exact.retry_policy.as_ref().unwrap().max_attempts, 3);
        let service = config.method_config("a.B", "Other").unwrap();
        assert_eq!(service.timeout, Some(Duration::from_secs(3)));
        assert!(service.retry_policy.is_none());
        let global = config.method_config("nope.Nope", "Nope").unwrap();
        assert_eq!(global.wait_for_ready, Some(true));
    }

    #[test]
    fn wrr_parses_a114_names_and_rejects_negative_penalty() {
        let doc = r#"{"loadBalancingConfig": [{"weighted_round_robin": {
            "metricNamesForComputingUtilization": ["named_metrics.queue", "cpu_utilization"]
        }}]}"#;
        let config = ServiceConfig::parse(doc).unwrap();
        let [LbPolicyConfig::WeightedRoundRobin(wrr)] = config.lb_policies() else {
            panic!("expected WRR entry");
        };
        assert_eq!(
            wrr.metric_names_for_computing_utilization,
            vec!["named_metrics.queue", "cpu_utilization"]
        );
        assert_eq!(wrr.error_utilization_penalty, 1.0);
        let bad = r#"{"loadBalancingConfig": [{"weighted_round_robin": {
            "errorUtilizationPenalty": -1.0
        }}]}"#;
        assert!(ServiceConfig::parse(bad).is_err());
    }

    #[test]
    fn ring_hash_parses_header_and_alias() {
        let doc = r#"{"loadBalancingConfig": [{"ring_hash": {
            "minRingSize": 100, "maxRingSize": 1000,
            "requestHashHeader": "x-session"
        }}]}"#;
        let config = ServiceConfig::parse(doc).unwrap();
        let [LbPolicyConfig::RingHash(rh)] = config.lb_policies() else {
            panic!("expected ring_hash entry");
        };
        assert_eq!(rh.min_ring_size, 100);
        assert_eq!(rh.max_ring_size, 1000);
        assert_eq!(rh.request_hash_header, "x-session");
        // The A42 experimental spelling normalizes to the same config.
        let alias = r#"{"loadBalancingConfig": [{"ring_hash_experimental": {}}]}"#;
        let config = ServiceConfig::parse(alias).unwrap();
        assert!(matches!(
            config.lb_policies()[0],
            LbPolicyConfig::RingHash(_)
        ));
        // Binary and invalid header names are rejected.
        let bad_bin = r#"{"loadBalancingConfig": [{"ring_hash": {
            "requestHashHeader": "x-id-bin"}}]}"#;
        assert!(ServiceConfig::parse(bad_bin).is_err());
        let bad_name = r#"{"loadBalancingConfig": [{"ring_hash": {
            "requestHashHeader": "not a header"}}]}"#;
        assert!(ServiceConfig::parse(bad_name).is_err());
    }

    #[test]
    fn least_request_clamps_rejects_and_aliases() {
        let doc = r#"{"loadBalancingConfig": [{"least_request": {"choiceCount": 5}}]}"#;
        let config = ServiceConfig::parse(doc).unwrap();
        let [LbPolicyConfig::LeastRequest(lr)] = config.lb_policies() else {
            panic!("expected least_request entry");
        };
        assert_eq!(lr.choice_count, 5);
        let big = r#"{"loadBalancingConfig": [{"least_request": {"choiceCount": 99}}]}"#;
        let config = ServiceConfig::parse(big).unwrap();
        let [LbPolicyConfig::LeastRequest(lr)] = config.lb_policies() else {
            panic!("expected least_request entry");
        };
        assert_eq!(lr.choice_count, 10);
        let small = r#"{"loadBalancingConfig": [{"least_request": {"choiceCount": 1}}]}"#;
        assert!(ServiceConfig::parse(small).is_err());
        let alias = r#"{"loadBalancingConfig": [{"least_request_experimental": {}}]}"#;
        let config = ServiceConfig::parse(alias).unwrap();
        assert!(matches!(
            config.lb_policies()[0],
            LbPolicyConfig::LeastRequest(_)
        ));
    }

    #[test]
    fn subset_parses_child_and_rejects_nesting() {
        let doc = r#"{"loadBalancingConfig": [{"random_subsetting_experimental": {
            "subsetSize": 3,
            "childPolicy": [{"no_such_policy": {}}, {"round_robin": {}}]
        }}]}"#;
        let config = ServiceConfig::parse(doc).unwrap();
        let [LbPolicyConfig::RandomSubsetting(sub)] = config.lb_policies() else {
            panic!("expected subsetting entry");
        };
        assert_eq!(sub.subset_size, 3);
        assert_eq!(sub.child_policy.len(), 2);
        let nested = r#"{"loadBalancingConfig": [{"random_subsetting_experimental": {
            "subsetSize": 3,
            "childPolicy": [{"random_subsetting_experimental": {
                "subsetSize": 1, "childPolicy": [{"round_robin": {}}]}}]
        }}]}"#;
        assert!(ServiceConfig::parse(nested).is_err());
        let zero = r#"{"loadBalancingConfig": [{"random_subsetting_experimental": {
            "subsetSize": 0, "childPolicy": [{"round_robin": {}}]}}]}"#;
        assert!(ServiceConfig::parse(zero).is_err());
        let no_child = r#"{"loadBalancingConfig": [{"random_subsetting_experimental": {
            "subsetSize": 3}}]}"#;
        assert!(ServiceConfig::parse(no_child).is_err());
    }

    #[test]
    fn method_without_service_is_invalid() {
        let bad = r#"{"methodConfig": [{"name": [{"method": "C"}]}]}"#;
        assert!(ServiceConfig::parse(bad).is_err());
    }

    #[test]
    fn duplicate_names_are_invalid() {
        let bad = r#"{"methodConfig": [
            {"name": [{"service": "a.B"}]},
            {"name": [{"service": "a.B", "method": "C"}, {"service": "a.B"}]}
        ]}"#;
        assert!(ServiceConfig::parse(bad).is_err());
    }

    #[test]
    fn retry_and_hedging_are_exclusive() {
        let bad = r#"{"methodConfig": [{"name": [{}],
            "retryPolicy": {"maxAttempts": 2, "initialBackoff": "0.1s",
                "maxBackoff": "1s", "backoffMultiplier": 2.0,
                "retryableStatusCodes": ["UNAVAILABLE"]},
            "hedgingPolicy": {"maxAttempts": 2}}]}"#;
        assert!(ServiceConfig::parse(bad).is_err());
    }

    #[test]
    fn max_attempts_clamps_to_five() {
        let doc = r#"{"methodConfig": [{"name": [{}],
            "retryPolicy": {"maxAttempts": 9, "initialBackoff": "0.1s",
                "maxBackoff": "1s", "backoffMultiplier": 2.0,
                "retryableStatusCodes": ["UNAVAILABLE"]}}]}"#;
        let config = ServiceConfig::parse(doc).unwrap();
        let method = config.method_config("", "").unwrap();
        assert_eq!(method.retry_policy.as_ref().unwrap().max_attempts, 5);
    }

    #[test]
    fn unknown_lb_policy_parses_as_unknown() {
        let doc = r#"{"loadBalancingConfig": [{"fancy_future_lb": {}}, {"round_robin": {}}]}"#;
        let config = ServiceConfig::parse(doc).unwrap();
        assert!(matches!(
            config.lb_policies()[0],
            LbPolicyConfig::Unknown(_)
        ));
        assert!(matches!(
            config.lb_policies()[1],
            LbPolicyConfig::RoundRobin
        ));
    }

    #[test]
    fn durations_parse_fractional_seconds() {
        assert_eq!(parse_duration_str("3s"), Some(Duration::from_secs(3)));
        assert_eq!(parse_duration_str("0.1s"), Some(Duration::from_millis(100)));
        assert_eq!(
            parse_duration_str("1.000000001s"),
            Some(Duration::new(1, 1))
        );
        assert_eq!(parse_duration_str("0s"), Some(Duration::ZERO));
        assert_eq!(parse_duration_str("-1s"), None);
        assert_eq!(parse_duration_str("1"), None);
        assert_eq!(parse_duration_str(""), None);
        assert_eq!(parse_duration_str("1.0000000001s"), None);
        assert_eq!(parse_duration_str("99999999999999999999s"), None);
        assert_eq!(parse_duration_str("18446744073709551615s"), None);
    }

    #[test]
    fn pushback_reads_status_slot() {
        let plain = Status::unavailable("down");
        assert_eq!(pushback_delay(&plain), None);
        let delayed = Status::unavailable("slow")
            .with_retry_pushback(Pushback::Delay(Duration::from_millis(250)));
        assert_eq!(
            pushback_delay(&delayed),
            Some(Pushback::Delay(Duration::from_millis(250)))
        );
        let stop = Status::unavailable("stop").with_retry_pushback(Pushback::DoNotRetry);
        assert_eq!(pushback_delay(&stop), Some(Pushback::DoNotRetry));
    }

    #[test]
    fn pushback_values_parse() {
        use crate::status::parse_pushback_value;
        assert_eq!(
            parse_pushback_value("250"),
            Pushback::Delay(Duration::from_millis(250))
        );
        for raw in ["-1", "bogus", "-2", "", "2147483648"] {
            assert_eq!(parse_pushback_value(raw), Pushback::DoNotRetry, "{raw:?}");
        }
    }

    #[test]
    fn backoff_stays_within_jitter_band() {
        for n in 0..6 {
            let delay = retry_backoff(Duration::from_millis(100), Duration::from_secs(10), 2.0, n);
            let nominal = 100.0 * 2.0f64.powi(i32::try_from(n).unwrap_or(i32::MAX)) / 1000.0;
            let capped = nominal.min(10.0);
            let secs = delay.as_secs_f64();
            assert!(secs >= capped * 0.79, "attempt {n}: {secs} vs {capped}");
            assert!(secs <= capped * 1.21, "attempt {n}: {secs} vs {capped}");
        }
    }

    #[tokio::test]
    async fn resolver_keeps_one_budget_until_throttling_is_disabled() {
        fn config(capacity: u32, ratio: f64) -> ServiceConfig {
            ServiceConfig::parse_value(&serde_json::json!({
                "retryThrottling": {"maxTokens": capacity, "tokenRatio": ratio}
            }))
            .unwrap()
        }

        let shared = SharedServiceConfig::new(config(4, 0.5));
        let bucket = || shared.get().unwrap().throttler.clone().unwrap();
        let initial = bucket();
        assert_eq!(initial.on_failure().await, 3.0);
        shared.set(config(4, 0.5));
        let adopted = bucket();
        assert!(Arc::ptr_eq(&initial, &adopted));
        assert_eq!(initial.on_success().await, 3.5);
        assert_eq!(adopted.tokens().await, 3.5);

        for (capacity, ratio, expected) in [
            (4, 0.25, 3.5),
            (6, 0.25, 5.25),
            (6, 7.0, 5.25),
            (6, 8.0, 5.25),
        ] {
            shared.set(config(capacity, ratio));
            let changed = bucket();
            assert!(Arc::ptr_eq(&initial, &changed));
            assert_eq!(changed.tokens().await, expected);
        }
        shared.set(ServiceConfig::parse("{}").unwrap());
        assert!(shared.get().unwrap().throttler.is_none());
        shared.set(config(6, 8.0));
        let fresh = bucket();
        assert!(!Arc::ptr_eq(&initial, &fresh));
        assert_eq!(initial.on_failure().await, 4.25);
        assert_eq!(fresh.tokens().await, 6.0);
    }

    #[tokio::test]
    async fn reconfigured_bucket_preserves_fraction_across_precisions() {
        let config = |max_tokens, token_ratio| RetryThrottling {
            max_tokens,
            token_ratio,
        };
        let bucket = RetryThrottler::new(&config(3.0, 0.001));
        assert_eq!(bucket.on_failure().await, 2.0);
        bucket.reconfigure(&config(5.0, 0.25));
        assert_eq!(bucket.tokens().await, 3.333);
        assert_eq!(bucket.on_success().await, 3.583);
        bucket.reconfigure(&config(2.0004, 0.0004));
        let fine = 3583.0 * (2.0004 / 5000.0);
        assert_eq!(bucket.tokens().await, fine);
        assert_eq!(bucket.on_success().await, fine + 0.0004);
        bucket.reconfigure(&config(4.0, 0.125));
        assert_eq!(bucket.tokens().await, 2.867);
        assert_eq!(bucket.on_failure().await, 1.867);
        assert!(!bucket.retry_allowed().await);

        let tiny = f64::from_bits(1);
        bucket.reconfigure(&config(tiny, tiny));
        assert_eq!(bucket.tokens().await, 0.0);
        assert_eq!(bucket.on_success().await, tiny);
        bucket.reconfigure(&config(1000.0, 1000.0));
        assert_eq!(bucket.tokens().await, 1000.0);
    }

    #[tokio::test]
    async fn fine_balances_survive_exact_milli_boundaries_and_subnormal_updates() {
        let config = |max_tokens, token_ratio| RetryThrottling {
            max_tokens,
            token_ratio,
        };
        for (old_cap, debits, new_cap, expected) in [(10.0, 3, 11.0, 7.7), (22.0, 7, 22.0, 15.0)] {
            let bucket = RetryThrottler::new(&config(old_cap, 0.0004));
            for _ in 0..debits {
                bucket.on_failure().await;
            }
            bucket.reconfigure(&config(new_cap, 0.1));
            assert_eq!(bucket.tokens().await, expected);
        }
        // Twice this fine credit is stored just below nine milli-tokens.
        // Multiplication by 1000 rounds to 9.0, but the exact floor is 8.
        let fractional = RetryThrottler::new(&config(1.0, 0.0045));
        fractional.on_failure().await;
        fractional.on_success().await;
        assert_eq!(fractional.on_success().await, 0.009);
        fractional.reconfigure(&config(1.0, 0.125));
        assert_eq!(fractional.tokens().await, 0.008);
        let tiny = f64::from_bits(1);
        let bucket = RetryThrottler::new(&config(4.0, tiny));
        for _ in 0..4 {
            bucket.on_failure().await;
        }
        assert_eq!(bucket.on_success().await, tiny);
        bucket.reconfigure(&config(8.0, tiny));
        assert_eq!(bucket.tokens().await, f64::from_bits(2));
        let subnormal = RetryThrottler::new(&config(f64::from_bits(3), f64::from_bits(2)));
        subnormal.on_failure().await;
        subnormal.on_success().await;
        assert!(subnormal.retry_allowed().await);
    }

    #[tokio::test]
    async fn resolver_updates_do_not_lose_concurrent_settlements() {
        let config = |token_ratio| RetryThrottling {
            max_tokens: 1000.0,
            token_ratio,
        };
        let bucket = RetryThrottler::new(&config(0.25));
        let start = std::sync::Barrier::new(5);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    for _ in 0..100 {
                        bucket.debit_units();
                    }
                });
            }
            start.wait();
            for _ in 0..128 {
                bucket.reconfigure(&config(0.5));
                bucket.reconfigure(&config(0.0004));
            }
        });
        bucket.reconfigure(&config(0.125));
        assert_eq!(bucket.tokens().await, 600.0);
        assert_eq!(bucket.on_success().await, 600.125);
    }

    #[tokio::test]
    async fn throttler_round_trips_decimal_units_and_preserves_extension_inputs() {
        let bucket = |max_tokens, token_ratio| {
            RetryThrottler::new(&RetryThrottling {
                max_tokens,
                token_ratio,
            })
        };
        // Multiplication by 1000 alone does not produce an exact integer.
        let decimal = bucket(1.001, 0.001);
        assert_eq!(decimal.on_failure().await, 0.001);
        assert_eq!(decimal.on_success().await, 0.002);
        let refill = bucket(5.0, 1.001);
        for _ in 0..5 {
            refill.on_failure().await;
        }
        assert_eq!(refill.on_success().await, 1.001);
        assert_eq!(refill.on_success().await, 2.002);
        assert_eq!(refill.on_success().await, 3.003);

        // A legal finite refund larger than the capacity always fills the bucket.
        let capped = bucket(1.001, f64::MAX);
        assert_eq!(capped.on_failure().await, 0.001);
        assert_eq!(capped.on_success().await, 1.001);

        let fine_capacity = bucket(2.0004, 0.5);
        assert!(fine_capacity.debit_allows_retry());
        let fine_credit = bucket(2.0, 0.0004);
        assert_eq!(fine_credit.on_failure().await, 1.0);
        assert!(fine_credit.on_success().await > 1.0);
        assert!(fine_credit.retry_allowed().await);

        // Public struct literals can bypass service-config validation.
        let unchecked = bucket(f64::INFINITY, -1.0);
        assert_eq!(unchecked.on_failure().await, f64::INFINITY);
        assert_eq!(unchecked.on_success().await, f64::INFINITY);
        assert!(!unchecked.retry_allowed().await);
        assert!(bucket(f64::NAN, 1.0).tokens().await.is_nan());
        assert_eq!(bucket(0.0, f64::INFINITY).on_success().await, 0.0);
    }

    #[tokio::test]
    async fn concurrent_throttler_updates_keep_decimal_units_exact() {
        let bucket = RetryThrottler::new(&RetryThrottling {
            max_tokens: 400.0,
            token_ratio: 0.1,
        });
        for _ in 0..100 {
            bucket.on_failure().await;
        }
        // Even if all debits or credits win first, neither bound is reached.
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    start.wait();
                    for _ in 0..50 {
                        bucket.debit_units();
                        bucket.credit_units();
                    }
                });
            }
        });
        assert_eq!(bucket.tokens().await, 120.0);
    }

    #[tokio::test]
    async fn throttler_gates_at_half_bucket() {
        let config = RetryThrottling {
            max_tokens: 10.0,
            token_ratio: 1.0,
        };
        let throttler = RetryThrottler::new(&config);
        assert!(throttler.retry_allowed().await);
        assert_eq!(throttler.tokens().await, 10.0);
        for _ in 0..5 {
            throttler.on_failure().await;
        }
        assert_eq!(throttler.tokens().await, 5.0);
        assert!(!throttler.retry_allowed().await);
        throttler.on_success().await;
        assert_eq!(throttler.tokens().await, 6.0);
        assert!(throttler.retry_allowed().await);
    }
}
