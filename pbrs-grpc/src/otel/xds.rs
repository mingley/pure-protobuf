//! Instruments for xDS clients (A78).

use super::label;
use crate::xds::metrics;
use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;

/// Attribute keys of the xDS client instruments (A78).
pub mod key {
    /// URI of the control plane.
    pub const SERVER: &str = "grpc.xds.server";
    /// Authority in the resource name, or `#old` for a name without one.
    pub const AUTHORITY: &str = "grpc.xds.authority";
    /// `requested`, `does_not_exist`, `acked`, `nacked` or `nacked_but_cached`.
    pub const CACHE_STATE: &str = "grpc.xds.cache_state";
    /// Such as `envoy.config.listener.v3.Listener`.
    pub const RESOURCE_TYPE: &str = "grpc.xds.resource_type";
}

/// Names of the xDS client instruments (A78).
pub mod instrument {
    /// Whether the stream to a control plane works, as 1 or 0 (Gauge).
    pub const CONNECTED: &str = "grpc.xds_client.connected";
    /// Times that a working control plane became unusable (Counter).
    pub const SERVER_FAILURE: &str = "grpc.xds_client.server_failure";
    /// Valid resources received, changed or not (Counter).
    pub const UPDATES_VALID: &str = "grpc.xds_client.resource_updates_valid";
    /// Refused resources received (Counter).
    pub const UPDATES_INVALID: &str = "grpc.xds_client.resource_updates_invalid";
    /// Resources asked for, by what is known about them (Gauge).
    pub const RESOURCES: &str = "grpc.xds_client.resources";
}

/// Record the xDS clients of this process with `meter`.
///
/// Call it once for each meter provider. It covers every `xds:` channel and
/// xDS server, including those that already exist, for as long as the
/// provider collects. `grpc.target` is the channel's target, or `#server`.
///
/// Each channel has an xDS client of its own. Channels with the same target
/// share one set of values: resources and counts add up, and
/// `grpc.xds_client.connected` is 0 if any of them has a failing stream.
///
/// ```
/// use opentelemetry::global;
///
/// pbrs_grpc::otel::xds::observe(&global::meter("my-service"));
/// ```
pub fn observe(meter: &Meter) {
    let _connected = meter
        .u64_observable_gauge(instrument::CONNECTED)
        .with_unit("{bool}")
        .with_description("Whether the xDS client has a working stream to the server (A78).")
        .with_callback(|observer| {
            metrics::each_connection(|target, server, works| {
                let attributes = attributes([label::TARGET, key::SERVER], [target, server]);
                observer.observe(works.into(), &attributes);
            });
        })
        .build();
    let _resources = meter
        .u64_observable_gauge(instrument::RESOURCES)
        .with_unit("{resource}")
        .with_description("Number of xDS resources (A78).")
        .with_callback(|observer| {
            metrics::each_resource(|labels, count| {
                let keys = [
                    label::TARGET,
                    key::AUTHORITY,
                    key::CACHE_STATE,
                    key::RESOURCE_TYPE,
                ];
                observer.observe(count, &attributes(keys, labels));
            });
        })
        .build();
    let _failures = meter
        .u64_observable_counter(instrument::SERVER_FAILURE)
        .with_unit("{failure}")
        .with_description("xDS servers going from healthy to unhealthy (A78).")
        .with_callback(|observer| {
            metrics::each_failure(|labels, count| {
                observer.observe(count, &attributes([label::TARGET, key::SERVER], labels));
            });
        })
        .build();
    updates(
        meter,
        instrument::UPDATES_VALID,
        "Valid xDS resources received (A78).",
        |[valid, _]| valid,
    );
    updates(
        meter,
        instrument::UPDATES_INVALID,
        "Invalid xDS resources received (A78).",
        |[_, invalid]| invalid,
    );
}

fn updates(
    meter: &Meter,
    name: &'static str,
    description: &'static str,
    select: fn([u64; 2]) -> u64,
) {
    let _counter = meter
        .u64_observable_counter(name)
        .with_unit("{resource}")
        .with_description(description)
        .with_callback(move |observer| {
            metrics::each_update(|labels, counts| {
                let keys = [label::TARGET, key::SERVER, key::RESOURCE_TYPE];
                observer.observe(select(counts), &attributes(keys, labels));
            });
        })
        .build();
}

fn attributes<const N: usize>(keys: [&'static str; N], values: [&str; N]) -> Vec<KeyValue> {
    keys.into_iter()
        .zip(values)
        .map(|(key, value)| KeyValue::new(key, value.to_owned()))
        .collect()
}
