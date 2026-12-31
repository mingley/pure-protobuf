//! Metrics about xDS clients (A78).

use super::*;
use crate::otel::xds::{instrument, observe};
use opentelemetry::metrics::MeterProvider;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};

struct Collector {
    provider: SdkMeterProvider,
    exporter: InMemoryMetricExporter,
}

impl Collector {
    fn start() -> Self {
        let exporter = InMemoryMetricExporter::default();
        let reader = PeriodicReader::builder(exporter.clone()).build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();
        observe(&provider.meter("test"));
        Self { provider, exporter }
    }

    /// The values of one instrument for `target`, with their other labels.
    /// Other tests share the process.
    fn read(&self, name: &str, target: &str) -> BTreeMap<String, u64> {
        self.exporter.reset();
        self.provider.force_flush().expect("flush");
        let mut out = BTreeMap::new();
        for resource in self.exporter.get_finished_metrics().expect("metrics") {
            for metric in resource.scope_metrics().flat_map(|scope| scope.metrics()) {
                if metric.name() != name {
                    continue;
                }
                let mut add = |labels: Vec<(String, String)>, value: u64| {
                    let (own, rest): (Vec<_>, Vec<_>) = labels
                        .into_iter()
                        .partition(|(key, _)| key == "grpc.target");
                    if own.iter().any(|(_, value)| value == target) {
                        let mut rest: Vec<_> = rest
                            .into_iter()
                            .map(|(key, value)| {
                                format!("{}={value}", key.trim_start_matches("grpc.xds."))
                            })
                            .collect();
                        rest.sort();
                        assert!(out.insert(rest.join(" "), value).is_none(), "duplicate");
                    }
                };
                let text =
                    |kv: &opentelemetry::KeyValue| (kv.key.to_string(), kv.value.to_string());
                match metric.data() {
                    AggregatedMetrics::U64(MetricData::Gauge(gauge)) => {
                        for point in gauge.data_points() {
                            add(point.attributes().map(text).collect(), point.value());
                        }
                    }
                    AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                        assert!(sum.is_monotonic());
                        for point in sum.data_points() {
                            add(point.attributes().map(text).collect(), point.value());
                        }
                    }
                    other => panic!("unexpected data: {other:?}"),
                }
            }
        }
        out
    }
}

fn resource(authority: &str, state: &str, kind: &str) -> String {
    format!("authority={authority} cache_state={state} resource_type=envoy.config.{kind}")
}

#[tokio::test]
async fn describes_clients_and_control_planes() {
    let one = backend("one").await;
    let reserved = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = reserved.local_addr().expect("address");
    drop(reserved);
    let target = "xds:///metrics-test";
    let connect = || Channel::connect_uri(target, bootstrap(&[address]));
    let channel = connect().await.expect("connect");
    let collector = Collector::start();
    let connected = || collector.read(instrument::CONNECTED, target);
    let resources = || collector.read(instrument::RESOURCES, target);
    let (server, _) = connected().pop_first().expect("a server");
    assert!(server.starts_with("server="), "{server}");
    assert!(server.ends_with(&address.to_string()), "{server}");
    let is = |value: u64| BTreeMap::from([(server.clone(), value)]);
    assert_eq!(connected(), is(0));
    let listener_state = |state| resource("#old", state, "listener.v3.Listener");
    let requested = BTreeMap::from([(listener_state("requested"), 1)]);
    assert_eq!(resources(), requested);

    let plane = ControlPlane::on(TcpListener::bind(address).await.expect("rebind"));
    plane.set([
        listener("metrics-test", manager()),
        routes([
            route(UNARY, to_cluster("c")),
            route("/", to_cluster("gone")),
        ]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let labels = ["listener.v3.Listener", "route.v3.RouteConfiguration"]
        .into_iter()
        .chain(["cluster.v3.Cluster", "endpoint.v3.ClusterLoadAssignment"]);
    let mut want: BTreeMap<String, u64> = labels
        .map(|kind| (resource("#old", "acked", kind), 1))
        .collect();
    want.insert(resource("#old", "does_not_exist", "cluster.v3.Cluster"), 1);
    eventually(async || (resources() == want).then_some(())).await;
    assert_eq!(connected(), is(1));
    // Failed attempts after the first do not count again.
    assert_eq!(collector.read(instrument::SERVER_FAILURE, target), is(1));

    // A refused update leaves the old one in use.
    let endpoint_updates = |name| {
        let updates = collector.read(name, target);
        let kind = "resource_type=envoy.config.endpoint.v3.ClusterLoadAssignment";
        updates[&format!("{kind} {server}")]
    };
    assert_eq!(endpoint_updates(instrument::UPDATES_INVALID), 0);
    let valid = endpoint_updates(instrument::UPDATES_VALID);
    assert!(valid >= 1);
    let bad = assignment("c", &[(0, "a", 1, &[one.address, one.address])]);
    plane.set([item(Kind::Endpoints, "c", &bad)]);
    plane.rejection(Kind::Endpoints).await;
    let endpoint = "endpoint.v3.ClusterLoadAssignment";
    want.remove(&resource("#old", "acked", endpoint));
    want.insert(resource("#old", "nacked_but_cached", endpoint), 1);
    eventually(async || (resources() == want).then_some(())).await;
    assert_eq!(endpoint_updates(instrument::UPDATES_INVALID), 1);
    assert_eq!(endpoint_updates(instrument::UPDATES_VALID), valid);

    // A second channel to the target has a client of its own.
    let second = connect().await.expect("connect");
    let listeners = listener_state("acked");
    assert_eq!(resources()[&listeners], 2);
    drop(second);
    eventually(async || (resources()[&listeners] == 1).then_some(())).await;

    drop(channel);
    eventually(async || (resources().is_empty() && connected().is_empty()).then_some(())).await;
    assert!(endpoint_updates(instrument::UPDATES_VALID) >= valid);
}

/// The values of every point of `name` for `target`, by the named labels.
fn labelled(collector: &Collector, name: &str, target: &str, keys: &[&str]) -> Vec<String> {
    use opentelemetry::KeyValue;
    collector.exporter.reset();
    collector.provider.force_flush().expect("flush");
    let mut out = Vec::new();
    let mut add = |labels: &mut dyn Iterator<Item = &KeyValue>, count: u64| {
        let labels: HashMap<String, String> = labels
            .map(|kv| (kv.key.to_string(), kv.value.to_string()))
            .collect();
        if labels["grpc.target"] == target {
            let values: Vec<_> = keys
                .iter()
                .map(|key| labels.get(*key).map_or("absent", String::as_str))
                .collect();
            out.push(format!("{} x{count}", values.join(" ")));
        }
    };
    for resource in collector.exporter.get_finished_metrics().expect("metrics") {
        for metric in resource.scope_metrics().flat_map(|scope| scope.metrics()) {
            if metric.name() != name {
                continue;
            }
            match metric.data() {
                AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                    for point in sum.data_points() {
                        add(&mut point.attributes(), point.value());
                    }
                }
                AggregatedMetrics::F64(MetricData::Histogram(histogram)) => {
                    for point in histogram.data_points() {
                        add(&mut point.attributes(), point.count());
                    }
                }
                other => panic!("unexpected data: {other:?}"),
            }
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn names_the_cluster_and_locality_of_connections_and_attempts() {
    use crate::otel::{Metrics, channel, instrument, label};
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        item(
            Kind::Endpoints,
            "c",
            &assignment(
                "c",
                &[(0, "a", 1, &[one.address]), (0, "b", 1, &[two.address])],
            ),
        ),
    ]);
    let collector = Collector::start();
    let keys = [label::BACKEND_SERVICE, label::LOCALITY];
    channel::observe(&collector.provider.meter("test"), &keys);
    let metrics = Metrics::with_meter(collector.provider.meter("test")).with_optional_labels(&keys);
    // Every channel in these tests has this target. Only this one connects to
    // these clusters after `observe`, but others can.
    let channel = connect(&plane).await.observer(metrics);
    let served = counts(&channel, 40).await;
    assert_eq!(served.len(), 2, "{served:?}");

    let locality = |zone: &str| format!("{{region=\"\", zone=\"{zone}\", sub_zone=\"\"}}");
    let target = labelled_target(&collector, instrument::CLIENT_ATTEMPT_DURATION);
    let attempts = labelled(
        &collector,
        instrument::CLIENT_ATTEMPT_DURATION,
        &target,
        &keys,
    );
    let mut want = vec![
        format!("c {} x{}", locality("a"), served["one"]),
        format!("c {} x{}", locality("b"), served["two"]),
    ];
    want.sort();
    assert_eq!(attempts, want);
    let connections = labelled(
        &collector,
        channel::instrument::SUBCHANNEL_CONN_SUCCEEDED,
        "xds:///svc",
        &keys,
    );
    for zone in ["a", "b"] {
        let prefix = format!("c {} x", locality(zone));
        assert!(
            connections.iter().any(|point| point.starts_with(&prefix)),
            "{connections:?}"
        );
    }
}

/// The only target that `name` was recorded for.
fn labelled_target(collector: &Collector, name: &str) -> String {
    collector.exporter.reset();
    collector.provider.force_flush().expect("flush");
    let mut targets = std::collections::BTreeSet::new();
    for resource in collector.exporter.get_finished_metrics().expect("metrics") {
        for metric in resource.scope_metrics().flat_map(|scope| scope.metrics()) {
            if metric.name() != name {
                continue;
            }
            let AggregatedMetrics::F64(MetricData::Histogram(histogram)) = metric.data() else {
                panic!("a histogram");
            };
            for kv in histogram.data_points().flat_map(|point| point.attributes()) {
                if kv.key.as_str() == "grpc.target" {
                    targets.insert(kv.value.to_string());
                }
            }
        }
    }
    assert_eq!(targets.len(), 1, "{targets:?}");
    targets.pop_first().expect("a target")
}
