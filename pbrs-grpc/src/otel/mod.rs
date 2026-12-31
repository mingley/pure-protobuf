//! Optional OpenTelemetry metrics bridge (A66/A79/A94/A108 subset).
//!
//! [`Metrics`] is a [`LifecycleObserver`] that
//! records gRFC-named instruments. Install it with the existing
//! observer builders ([`Channel::observer`](crate::Channel::observer),
//! [`Server::observer`](crate::server::Server::observer),
//! [`Router::observer`](crate::Router::observer)); observers stack, so
//! it composes with logging or channelz-side observers.
//!
//! The module compiles out without the `otel` feature. With the
//! feature enabled but no observer installed, the pre-existing
//! `Option` checks keep the overhead at zero (see the dev-loop
//! evidence in GF-01).
//!
//! ## Implemented instruments (names per the gRFCs)
//!
//! | Instrument | Type | Unit | Labels |
//! |---|---|---|---|
//! | `grpc.client.attempt.started` (A66) | Counter | `{attempt}` | method, target |
//! | `grpc.client.attempt.duration` (A66) | Histogram | `s` | method, target, status |
//! | `grpc.client.call.duration` (A66) | Histogram | `s` | method, target, status |
//! | `grpc.server.call.started` (A66) | Counter | `{call}` | method |
//! | `grpc.server.call.duration` (A66) | Histogram | `s` | method, status |
//! | `grpc.client.attempt.sent_total_compressed_message_size` (A66) | Histogram | `By` | method, target, status |
//! | `grpc.client.attempt.rcvd_total_compressed_message_size` (A66) | Histogram | `By` | method, target, status |
//! | `grpc.server.call.sent_total_compressed_message_size` (A66) | Histogram | `By` | method, status |
//! | `grpc.server.call.rcvd_total_compressed_message_size` (A66) | Histogram | `By` | method, status |
//! | `grpc.client.call.retries` (A96) | Histogram | `{retry}` | method, target |
//! | `grpc.client.call.transparent_retries` (A96) | Histogram | `{transparent_retry}` | method, target |
//! | `grpc.client.call.hedges` (A96) | Histogram | `{hedge}` | method, target |
//! | `grpc.client.call.retry_delay` (A96) | Histogram | `s` | method, target |
//! | `grpc.subchannel.connection_attempts_succeeded` (A94) | Counter | `{attempt}` | target |
//! | `grpc.subchannel.connection_attempts_failed` (A94) | Counter | `{attempt}` | target |
//! | `grpc.client.tls.handshakes` (A118) | Counter | `{handshake}` | target, result |
//! | `grpc.server.tls.handshakes` (A118) | Counter | `{handshake}` | result |
//!
//! The TLS counters need [`Metrics::count_client_handshakes`] and
//! [`Metrics::count_server_handshakes`], because a channel can connect before
//! it has an observer. [`Metrics::with_optional_labels`] adds more labels.
//!
//! `grpc.method` is the full `service/Method` path; `grpc.target` is
//! the channel authority or dial target; `grpc.status` is the
//! canonical code name (`OK`, `CANCELLED`, ...). Static custom
//! attributes ([`Metrics::with_custom_attributes`]) ride every
//! per-call instrument (A108, channel-level values).
//!
//! With the `xds` feature, `otel::xds::observe` adds the
//! `grpc.xds_client.*` instruments of A78.
//!
//! Durations and sizes suggest the bucket boundaries of A66. SDK views can
//! override them. A call or attempt with a response stream ends when the
//! stream does. The A96 instruments record only calls that sent another
//! attempt of that kind. A resend inside one hedged attempt shows only in
//! [`Channel::retry_stats`](crate::Channel::retry_stats).
//!
//! ## Not implemented yet
//!
//! - A94 `disconnections` / `open_connections`: need transport
//!   close/disconnect hooks in the pool.
//! - A78 weighted round robin instruments: need LB-policy hooks.
//! - A108 per-RPC dynamic label values: need a tags channel from the
//!   call site to the observer.
//! - Server `grpc.method` collapsing unregistered methods to
//!   `other`: needs dispatch registration knowledge at the hook.

use crate::telemetry::{
    AttemptLabels, CallLabels, CallRetries, LifecycleObserver, MessageBytes, ReconnectEvent,
};
use crate::{ClientTls, ServerTls, Status, TlsHandshakeEvent};
use opentelemetry::metrics::{Counter, Histogram, Meter};
use opentelemetry::{KeyValue, global};
use std::sync::Arc;

/// W3C propagation plus server spans (GF-02, A72).
pub mod trace;

/// Metrics about xDS clients (A78).
#[cfg(feature = "xds")]
pub mod xds;

/// Attribute keys per A66/A79/A94.
pub mod label {
    /// Full `service/Method` name.
    pub const METHOD: &str = "grpc.method";
    /// Canonical dial target / authority.
    pub const TARGET: &str = "grpc.target";
    /// Canonical status code name.
    pub const STATUS: &str = "grpc.status";
    /// How a TLS handshake ended (A118).
    pub const TLS_RESULT: &str = "grpc.tls.handshake.result";
    /// `FULL_HANDSHAKE` or `RESUMED_HANDSHAKE` (A118, optional).
    pub const TLS_RESUMED: &str = "grpc.tls.handshake.resumed";
    /// xDS cluster that the traffic is for (A89, optional).
    pub const BACKEND_SERVICE: &str = "grpc.lb.backend_service";
}

/// gRFC instrument names (A66/A94).
pub mod instrument {
    /// Total number of client RPC attempts started (A66 Counter).
    pub const CLIENT_ATTEMPT_STARTED: &str = "grpc.client.attempt.started";
    /// End-to-end time to complete a client RPC attempt (A66 Histogram).
    pub const CLIENT_ATTEMPT_DURATION: &str = "grpc.client.attempt.duration";
    /// End-to-end time to complete a client RPC (A66 Histogram).
    pub const CLIENT_CALL_DURATION: &str = "grpc.client.call.duration";
    /// Total number of server RPCs started (A66 Counter).
    pub const SERVER_CALL_STARTED: &str = "grpc.server.call.started";
    /// End-to-end time of a server RPC (A66 Histogram).
    pub const SERVER_CALL_DURATION: &str = "grpc.server.call.duration";
    /// Message bytes sent by a client attempt (A66 Histogram).
    pub const CLIENT_ATTEMPT_SENT_SIZE: &str =
        "grpc.client.attempt.sent_total_compressed_message_size";
    /// Message bytes received by a client attempt (A66 Histogram).
    pub const CLIENT_ATTEMPT_RECEIVED_SIZE: &str =
        "grpc.client.attempt.rcvd_total_compressed_message_size";
    /// Message bytes sent by a server call (A66 Histogram).
    pub const SERVER_CALL_SENT_SIZE: &str = "grpc.server.call.sent_total_compressed_message_size";
    /// Message bytes received by a server call (A66 Histogram).
    pub const SERVER_CALL_RECEIVED_SIZE: &str =
        "grpc.server.call.rcvd_total_compressed_message_size";
    /// Policy retries of a client call (A96 Histogram).
    pub const CLIENT_CALL_RETRIES: &str = "grpc.client.call.retries";
    /// Transparent retries of a client call (A96 Histogram).
    pub const CLIENT_CALL_TRANSPARENT_RETRIES: &str = "grpc.client.call.transparent_retries";
    /// Hedged attempts of a client call (A96 Histogram).
    pub const CLIENT_CALL_HEDGES: &str = "grpc.client.call.hedges";
    /// Backoff between the attempts of a client call (A96 Histogram).
    pub const CLIENT_CALL_RETRY_DELAY: &str = "grpc.client.call.retry_delay";
    /// Successful subchannel connection attempts (A94 Counter).
    pub const SUBCHANNEL_CONN_SUCCEEDED: &str = "grpc.subchannel.connection_attempts_succeeded";
    /// Failed subchannel connection attempts (A94 Counter).
    pub const SUBCHANNEL_CONN_FAILED: &str = "grpc.subchannel.connection_attempts_failed";
    /// TLS handshakes of clients, successful or not (A118 Counter).
    pub const CLIENT_TLS_HANDSHAKES: &str = "grpc.client.tls.handshakes";
    /// TLS handshakes of servers, successful or not (A118 Counter).
    pub const SERVER_TLS_HANDSHAKES: &str = "grpc.server.tls.handshakes";
}

/// Latency boundaries from A66, in seconds.
pub(crate) const LATENCY_BOUNDS: [f64; 41] = [
    0.0, 0.00001, 0.00005, 0.0001, 0.0003, 0.0006, 0.0008, 0.001, 0.002, 0.003, 0.004, 0.005,
    0.006, 0.008, 0.01, 0.013, 0.016, 0.02, 0.025, 0.03, 0.04, 0.05, 0.065, 0.08, 0.1, 0.13, 0.16,
    0.2, 0.25, 0.3, 0.4, 0.5, 0.65, 0.8, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0,
];

/// Size boundaries from A66, in bytes.
const SIZE_BOUNDS: [f64; 14] = [
    0.0,
    1024.0,
    2048.0,
    4096.0,
    16384.0,
    65536.0,
    262_144.0,
    1_048_576.0,
    4_194_304.0,
    16_777_216.0,
    67_108_864.0,
    268_435_456.0,
    1_073_741_824.0,
    4_294_967_296.0,
];

fn size(meter: &Meter, name: &'static str, description: &'static str) -> Histogram<u64> {
    meter
        .u64_histogram(name)
        .with_unit("By")
        .with_description(description)
        .with_boundaries(SIZE_BOUNDS.to_vec())
        .build()
}

fn attempts(
    meter: &Meter,
    name: &'static str,
    unit: &'static str,
    description: &'static str,
    boundaries: &[f64],
) -> Histogram<u64> {
    meter
        .u64_histogram(name)
        .with_unit(unit)
        .with_description(description)
        .with_boundaries(boundaries.to_vec())
        .build()
}

#[derive(Clone)]
struct Instruments {
    attempt_started: Counter<u64>,
    attempt_duration: Histogram<f64>,
    call_duration: Histogram<f64>,
    server_call_started: Counter<u64>,
    server_call_duration: Histogram<f64>,
    conn_succeeded: Counter<u64>,
    conn_failed: Counter<u64>,
    attempt_sent: Histogram<u64>,
    attempt_received: Histogram<u64>,
    server_sent: Histogram<u64>,
    server_received: Histogram<u64>,
    retries: Histogram<u64>,
    transparent_retries: Histogram<u64>,
    hedges: Histogram<u64>,
    retry_delay: Histogram<f64>,
    client_handshakes: Counter<u64>,
    server_handshakes: Counter<u64>,
}

impl Instruments {
    fn new(meter: Meter) -> Self {
        Self {
            attempt_started: meter
                .u64_counter(instrument::CLIENT_ATTEMPT_STARTED)
                .with_unit("{attempt}")
                .with_description("Total number of RPC attempts started (A66).")
                .build(),
            attempt_duration: meter
                .f64_histogram(instrument::CLIENT_ATTEMPT_DURATION)
                .with_unit("s")
                .with_boundaries(LATENCY_BOUNDS.to_vec())
                .with_description("End-to-end time to complete an RPC attempt (A66).")
                .build(),
            call_duration: meter
                .f64_histogram(instrument::CLIENT_CALL_DURATION)
                .with_unit("s")
                .with_boundaries(LATENCY_BOUNDS.to_vec())
                .with_description("End-to-end time to complete an RPC from the app view (A66).")
                .build(),
            server_call_started: meter
                .u64_counter(instrument::SERVER_CALL_STARTED)
                .with_unit("{call}")
                .with_description("Total number of server RPCs started (A66).")
                .build(),
            server_call_duration: meter
                .f64_histogram(instrument::SERVER_CALL_DURATION)
                .with_unit("s")
                .with_boundaries(LATENCY_BOUNDS.to_vec())
                .with_description("End-to-end time of a server RPC (A66).")
                .build(),
            conn_succeeded: meter
                .u64_counter(instrument::SUBCHANNEL_CONN_SUCCEEDED)
                .with_unit("{attempt}")
                .with_description("Successful subchannel connection attempts (A94).")
                .build(),
            conn_failed: meter
                .u64_counter(instrument::SUBCHANNEL_CONN_FAILED)
                .with_unit("{attempt}")
                .with_description("Failed subchannel connection attempts (A94).")
                .build(),
            attempt_sent: size(
                &meter,
                instrument::CLIENT_ATTEMPT_SENT_SIZE,
                "Compressed message bytes sent per client attempt (A66).",
            ),
            attempt_received: size(
                &meter,
                instrument::CLIENT_ATTEMPT_RECEIVED_SIZE,
                "Compressed message bytes received per client attempt (A66).",
            ),
            server_sent: size(
                &meter,
                instrument::SERVER_CALL_SENT_SIZE,
                "Compressed message bytes sent per server call (A66).",
            ),
            server_received: size(
                &meter,
                instrument::SERVER_CALL_RECEIVED_SIZE,
                "Compressed message bytes received per server call (A66).",
            ),
            retries: attempts(
                &meter,
                instrument::CLIENT_CALL_RETRIES,
                "{retry}",
                "Policy retries during a client call (A96).",
                &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            ),
            transparent_retries: attempts(
                &meter,
                instrument::CLIENT_CALL_TRANSPARENT_RETRIES,
                "{transparent_retry}",
                "Transparent retries during a client call (A96).",
                &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 10.0],
            ),
            hedges: attempts(
                &meter,
                instrument::CLIENT_CALL_HEDGES,
                "{hedge}",
                "Hedged attempts during a client call (A96).",
                &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
            ),
            retry_delay: meter
                .f64_histogram(instrument::CLIENT_CALL_RETRY_DELAY)
                .with_unit("s")
                .with_boundaries(LATENCY_BOUNDS.to_vec())
                .with_description("Time with no active attempt during a client call (A96).")
                .build(),
            client_handshakes: meter
                .u64_counter(instrument::CLIENT_TLS_HANDSHAKES)
                .with_unit("{handshake}")
                .with_description("TLS handshakes performed on the client side (A118).")
                .build(),
            server_handshakes: meter
                .u64_counter(instrument::SERVER_TLS_HANDSHAKES)
                .with_unit("{handshake}")
                .with_description("TLS handshakes performed on the server side (A118).")
                .build(),
        }
    }
}

/// OpenTelemetry metrics recorder. Cheap to clone; install with
/// `.observer(Metrics::new())` on channels and servers.
#[derive(Clone)]
pub struct Metrics {
    inner: Arc<Inner>,
}

#[derive(Clone)]
struct Inner {
    instruments: Instruments,
    /// Static custom attributes (A108, channel level) attached to
    /// every per-call measurement.
    custom: Vec<KeyValue>,
    /// Labels that the gRFCs call optional (A79).
    optional: Vec<&'static str>,
}

impl Metrics {
    /// Record through the global meter provider.
    #[must_use]
    pub fn new() -> Self {
        Self::with_meter(global::meter_provider().meter("pbrs-grpc"))
    }

    /// Record through an explicit meter (tests, custom providers).
    #[must_use]
    pub fn with_meter(meter: Meter) -> Self {
        Self {
            inner: Arc::new(Inner {
                instruments: Instruments::new(meter),
                custom: Vec::new(),
                optional: Vec::new(),
            }),
        }
    }

    /// Attach static custom attributes to every per-call measurement
    /// (A108, channel-level values; per-RPC dynamic values need a
    /// tags channel and ride GF-01b).
    #[must_use]
    pub fn with_custom_attributes(self, attrs: Vec<KeyValue>) -> Self {
        let mut inner = Arc::unwrap_or_clone(self.inner);
        inner.custom = attrs;
        Self {
            inner: Arc::new(inner),
        }
    }

    /// Also record these labels, which the gRFCs leave out by default (A79):
    /// [`label::TLS_RESUMED`] and [`label::BACKEND_SERVICE`], both for the TLS
    /// counters only. A label whose value is unknown is empty.
    #[must_use]
    pub fn with_optional_labels(self, labels: impl IntoIterator<Item = &'static str>) -> Self {
        let mut inner = Arc::unwrap_or_clone(self.inner);
        inner.optional = labels.into_iter().collect();
        Self {
            inner: Arc::new(inner),
        }
    }

    /// Count the handshakes of `tls` in `grpc.client.tls.handshakes` (A118).
    /// Do this before connecting with it.
    ///
    /// ```
    /// # fn example(tls: pbrs_grpc::ClientTls) -> Result<(), pbrs_grpc::Status> {
    /// use pbrs_grpc::{Channel, otel::Metrics};
    ///
    /// let metrics = Metrics::new();
    /// let tls = metrics.count_client_handshakes(tls);
    /// let channel = Channel::connect_tls_lazy("example.org:443", tls)?.observer(metrics);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn count_client_handshakes(&self, tls: ClientTls) -> ClientTls {
        let inner = Arc::clone(&self.inner);
        tls.observe_handshakes(move |event| {
            let mut attrs = inner.handshake_attrs(event);
            attrs.push(KeyValue::new(
                label::TARGET,
                event.target.clone().unwrap_or_default(),
            ));
            if inner.optional.contains(&label::BACKEND_SERVICE) {
                attrs.push(KeyValue::new(
                    label::BACKEND_SERVICE,
                    event.backend_service.clone().unwrap_or_default(),
                ));
            }
            inner.instruments.client_handshakes.add(1, &attrs);
        })
    }

    /// Count the handshakes of `tls` in `grpc.server.tls.handshakes` (A118).
    #[must_use]
    pub fn count_server_handshakes(&self, tls: ServerTls) -> ServerTls {
        let inner = Arc::clone(&self.inner);
        tls.observe_handshakes(move |event| {
            let attrs = inner.handshake_attrs(event);
            inner.instruments.server_handshakes.add(1, &attrs);
        })
    }

    fn method_of(call: &CallLabels<'_>) -> KeyValue {
        KeyValue::new(
            label::METHOD,
            call.path.strip_prefix('/').unwrap_or(call.path).to_owned(),
        )
    }

    fn target_of(call: &CallLabels<'_>) -> Option<KeyValue> {
        call.authority
            .map(|a| KeyValue::new(label::TARGET, a.to_owned()))
    }

    fn status_of(status: &Status) -> KeyValue {
        KeyValue::new(label::STATUS, status.code().name())
    }
}

impl Inner {
    fn handshake_attrs(&self, event: &TlsHandshakeEvent) -> Vec<KeyValue> {
        let mut attrs = Vec::with_capacity(4);
        attrs.push(KeyValue::new(label::TLS_RESULT, event.result.as_str()));
        if self.optional.contains(&label::TLS_RESUMED) {
            let kind = match event.resumed {
                Some(true) => "RESUMED_HANDSHAKE",
                Some(false) => "FULL_HANDSHAKE",
                None => "",
            };
            attrs.push(KeyValue::new(label::TLS_RESUMED, kind));
        }
        attrs
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}

impl LifecycleObserver for Metrics {
    fn counts_message_bytes(&self) -> bool {
        true
    }

    fn on_attempt_message_bytes(
        &self,
        attempt: &AttemptLabels<'_>,
        status: &Status,
        bytes: &MessageBytes,
    ) {
        let mut attrs = Vec::with_capacity(3 + self.inner.custom.len());
        attrs.push(Self::method_of(&attempt.call));
        attrs.extend(Self::target_of(&attempt.call));
        attrs.push(Self::status_of(status));
        attrs.extend(self.inner.custom.iter().cloned());
        let instruments = &self.inner.instruments;
        instruments.attempt_sent.record(bytes.sent, &attrs);
        instruments.attempt_received.record(bytes.received, &attrs);
    }

    fn on_server_message_bytes(
        &self,
        call: &CallLabels<'_>,
        status: &Status,
        bytes: &MessageBytes,
    ) {
        let mut attrs = Vec::with_capacity(2 + self.inner.custom.len());
        attrs.push(Self::method_of(call));
        attrs.push(Self::status_of(status));
        attrs.extend(self.inner.custom.iter().cloned());
        let instruments = &self.inner.instruments;
        instruments.server_sent.record(bytes.sent, &attrs);
        instruments.server_received.record(bytes.received, &attrs);
    }

    fn on_call_retries(&self, call: &CallLabels<'_>, retries: &CallRetries) {
        let mut attrs = Vec::with_capacity(2 + self.inner.custom.len());
        attrs.push(Self::method_of(call));
        attrs.extend(Self::target_of(call));
        attrs.extend(self.inner.custom.iter().cloned());
        let instruments = &self.inner.instruments;
        for (count, histogram) in [
            (retries.retries, &instruments.retries),
            (
                retries.transparent_retries,
                &instruments.transparent_retries,
            ),
            (retries.hedges, &instruments.hedges),
        ] {
            if count > 0 {
                histogram.record(u64::from(count), &attrs);
            }
        }
        if !retries.delay.is_zero() {
            instruments
                .retry_delay
                .record(retries.delay.as_secs_f64(), &attrs);
        }
    }

    fn on_attempt_start(&self, attempt: &AttemptLabels<'_>) {
        let mut attrs = Vec::with_capacity(3 + self.inner.custom.len());
        attrs.push(Self::method_of(&attempt.call));
        attrs.extend(Self::target_of(&attempt.call));
        attrs.extend(self.inner.custom.iter().cloned());
        self.inner.instruments.attempt_started.add(1, &attrs);
    }

    fn on_attempt_end(
        &self,
        attempt: &AttemptLabels<'_>,
        status: &Status,
        latency: std::time::Duration,
    ) {
        let mut attrs = Vec::with_capacity(4 + self.inner.custom.len());
        attrs.push(Self::method_of(&attempt.call));
        attrs.extend(Self::target_of(&attempt.call));
        attrs.push(Self::status_of(status));
        attrs.extend(self.inner.custom.iter().cloned());
        self.inner
            .instruments
            .attempt_duration
            .record(latency.as_secs_f64(), &attrs);
    }

    fn on_call_end(&self, call: &CallLabels<'_>, status: &Status, latency: std::time::Duration) {
        let mut attrs = Vec::with_capacity(4 + self.inner.custom.len());
        attrs.push(Self::method_of(call));
        attrs.extend(Self::target_of(call));
        attrs.push(Self::status_of(status));
        attrs.extend(self.inner.custom.iter().cloned());
        self.inner
            .instruments
            .call_duration
            .record(latency.as_secs_f64(), &attrs);
    }

    fn on_server_call_start(&self, call: &CallLabels<'_>) {
        let mut attrs = Vec::with_capacity(2 + self.inner.custom.len());
        attrs.push(Self::method_of(call));
        attrs.extend(self.inner.custom.iter().cloned());
        self.inner.instruments.server_call_started.add(1, &attrs);
    }

    fn on_server_call_end(
        &self,
        call: &CallLabels<'_>,
        status: &Status,
        latency: std::time::Duration,
    ) {
        let mut attrs = Vec::with_capacity(3 + self.inner.custom.len());
        attrs.push(Self::method_of(call));
        attrs.push(Self::status_of(status));
        attrs.extend(self.inner.custom.iter().cloned());
        self.inner
            .instruments
            .server_call_duration
            .record(latency.as_secs_f64(), &attrs);
    }

    fn on_reconnect(&self, event: &ReconnectEvent<'_>) {
        // A94 connection counters. Custom attributes stay off: A108
        // scopes custom labels to per-call instruments.
        let attrs = [KeyValue::new(label::TARGET, event.target.to_owned())];
        match event.status {
            None => self.inner.instruments.conn_succeeded.add(1, &attrs),
            Some(_) => self.inner.instruments.conn_failed.add(1, &attrs),
        }
    }
}
