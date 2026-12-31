//! Instruments for connections and load balancing (A78, A91, A94).

use super::label;
use crate::metrics::{self, Event, Place, Recorder};
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, Meter, UpDownCounter};
use std::sync::Arc;

/// Attribute keys of these instruments.
pub mod key {
    /// Why a connection ended, such as `GOAWAY NO_ERROR` (optional, A94).
    pub const DISCONNECT_ERROR: &str = "grpc.disconnect_error";
    /// `none` or `privacy_and_integrity` (optional, A94).
    pub const SECURITY_LEVEL: &str = "grpc.security_level";
    /// `success_rate` or `failure_percentage` (A91).
    pub const DETECTION_METHOD: &str = "grpc.lb.outlier_detection.detection_method";
    /// `enforcement_percentage` or `max_ejection_overflow` (A91).
    pub const UNENFORCED_REASON: &str = "grpc.lb.outlier_detection.unenforced_reason";
}

/// Names of these instruments.
pub mod instrument {
    pub use super::super::instrument::{SUBCHANNEL_CONN_FAILED, SUBCHANNEL_CONN_SUCCEEDED};

    /// Connections that ended (A94 Counter).
    pub const SUBCHANNEL_DISCONNECTIONS: &str = "grpc.subchannel.disconnections";
    /// Connections that are open now (A94 UpDownCounter).
    pub const SUBCHANNEL_OPEN: &str = "grpc.subchannel.open_connections";
    /// Schedules without enough weights to use them (A78 Counter).
    pub const WRR_FALLBACK: &str = "grpc.lb.wrr.rr_fallback";
    /// Endpoints without a usable weight yet, for each schedule (A78 Counter).
    pub const WRR_NOT_YET_USABLE: &str = "grpc.lb.wrr.endpoint_weight_not_yet_usable";
    /// Endpoints whose weight is too old, for each schedule (A78 Counter).
    pub const WRR_STALE: &str = "grpc.lb.wrr.endpoint_weight_stale";
    /// The weight of each endpoint, for each schedule (A78 Histogram).
    pub const WRR_WEIGHTS: &str = "grpc.lb.wrr.endpoint_weights";
    /// Endpoints that outlier detection ejected (A91 Counter).
    pub const EJECTIONS_ENFORCED: &str = "grpc.lb.outlier_detection.ejections_enforced";
    /// Outliers that were not ejected (A91 Counter).
    pub const EJECTIONS_UNENFORCED: &str = "grpc.lb.outlier_detection.ejections_unenforced";
}

/// Record the connections and the load balancing of this process with `meter`.
///
/// Call it once for each meter provider, before opening channels. It covers
/// every channel from then on, with the first connections of each. A
/// connection that is already open is not counted, and neither is its end.
///
/// The instruments carry `grpc.target`, which is the target that the channel
/// was opened with. `optional` turns on more labels, by key:
/// [`label::BACKEND_SERVICE`], [`label::LOCALITY`], [`key::DISCONNECT_ERROR`]
/// and [`key::SECURITY_LEVEL`]. The first two have values for `xds:` channels
/// and are empty for others.
///
/// [`Metrics`](super::Metrics) then leaves the two
/// `grpc.subchannel.connection_attempts_*` counters to these instruments. On
/// its own it only counts connections that replace an earlier one.
///
/// ```
/// use opentelemetry::global;
/// use pbrs_grpc::otel::{channel, label};
///
/// channel::observe(&global::meter("my-service"), &[label::LOCALITY]);
/// ```
pub fn observe(meter: &Meter, optional: &[&str]) {
    let counter = |name, unit, description| {
        meter
            .u64_counter(name)
            .with_unit(unit)
            .with_description(description)
            .build()
    };
    let has = |key| optional.contains(&key);
    metrics::install(Arc::new(Instruments {
        backend_service: has(label::BACKEND_SERVICE),
        locality: has(label::LOCALITY),
        disconnect_error: has(key::DISCONNECT_ERROR),
        security_level: has(key::SECURITY_LEVEL),
        succeeded: counter(
            instrument::SUBCHANNEL_CONN_SUCCEEDED,
            "{attempt}",
            "Number of successful connection attempts (A94).",
        ),
        failed: counter(
            instrument::SUBCHANNEL_CONN_FAILED,
            "{attempt}",
            "Number of failed connection attempts (A94).",
        ),
        disconnections: counter(
            instrument::SUBCHANNEL_DISCONNECTIONS,
            "{disconnection}",
            "Number of connections that ended (A94).",
        ),
        open: meter
            .i64_up_down_counter(instrument::SUBCHANNEL_OPEN)
            .with_unit("{connection}")
            .with_description("Number of open connections (A94).")
            .build(),
        fallback: counter(
            instrument::WRR_FALLBACK,
            "{update}",
            "Schedules with too few valid weights, which use round robin (A78).",
        ),
        not_yet_usable: counter(
            instrument::WRR_NOT_YET_USABLE,
            "{endpoint}",
            "Endpoints in each schedule without a usable weight yet (A78).",
        ),
        stale: counter(
            instrument::WRR_STALE,
            "{endpoint}",
            "Endpoints in each schedule whose weight has expired (A78).",
        ),
        weights: meter
            .f64_histogram(instrument::WRR_WEIGHTS)
            .with_unit("{weight}")
            .with_description("Weight of each endpoint in each schedule (A78).")
            .build(),
        enforced: counter(
            instrument::EJECTIONS_ENFORCED,
            "{ejection}",
            "Endpoints ejected by outlier detection (A91).",
        ),
        unenforced: counter(
            instrument::EJECTIONS_UNENFORCED,
            "{ejection}",
            "Outliers that were detected but not ejected (A91).",
        ),
    }));
}

struct Instruments {
    backend_service: bool,
    locality: bool,
    disconnect_error: bool,
    security_level: bool,
    succeeded: Counter<u64>,
    failed: Counter<u64>,
    disconnections: Counter<u64>,
    open: UpDownCounter<i64>,
    fallback: Counter<u64>,
    not_yet_usable: Counter<u64>,
    stale: Counter<u64>,
    weights: Histogram<f64>,
    enforced: Counter<u64>,
    unenforced: Counter<u64>,
}

impl Instruments {
    fn labels(&self, target: &str, place: &Place, locality: bool) -> Vec<KeyValue> {
        let mut labels = Vec::with_capacity(5);
        labels.push(KeyValue::new(label::TARGET, target.to_owned()));
        if self.backend_service {
            let name = Arc::clone(&place.backend_service);
            labels.push(KeyValue::new(label::BACKEND_SERVICE, name));
        }
        if self.locality && locality {
            let name = Arc::clone(&place.locality);
            labels.push(KeyValue::new(label::LOCALITY, name));
        }
        labels
    }

    fn change_open(&self, change: i64, secure: bool, mut labels: Vec<KeyValue>) {
        if self.security_level {
            let level = if secure {
                "privacy_and_integrity"
            } else {
                "none"
            };
            labels.push(KeyValue::new(key::SECURITY_LEVEL, level));
        }
        self.open.add(change, &labels);
    }
}

impl Recorder for Instruments {
    fn record(&self, target: &str, place: &Place, event: &Event<'_>) {
        // Outlier detection covers all localities of a cluster together.
        let mut labels = self.labels(target, place, !matches!(event, Event::Ejection { .. }));
        match *event {
            Event::ConnectFailed => self.failed.add(1, &labels),
            Event::Connected { secure } => {
                self.succeeded.add(1, &labels);
                self.change_open(1, secure, labels);
            }
            Event::Disconnected { secure, error } => {
                self.change_open(-1, secure, labels.clone());
                if self.disconnect_error {
                    labels.push(KeyValue::new(key::DISCONNECT_ERROR, error.to_owned()));
                }
                self.disconnections.add(1, &labels);
            }
            Event::Schedule {
                weights,
                not_yet_usable,
                stale,
                fallback,
            } => {
                self.fallback.add(fallback.into(), &labels);
                self.not_yet_usable.add(not_yet_usable, &labels);
                self.stale.add(stale, &labels);
                for weight in weights {
                    self.weights.record(*weight, &labels);
                }
            }
            Event::Ejection { method, unenforced } => {
                labels.push(KeyValue::new(key::DETECTION_METHOD, method));
                match unenforced {
                    None => self.enforced.add(1, &labels),
                    Some(reason) => {
                        labels.push(KeyValue::new(key::UNENFORCED_REASON, reason));
                        self.unenforced.add(1, &labels);
                    }
                }
            }
        }
    }
}
