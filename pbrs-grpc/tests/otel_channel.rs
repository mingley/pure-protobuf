//! OpenTelemetry instruments for connections and load balancing (A78, A91,
//! A94), which cover the whole process.

#![cfg(feature = "otel")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests"
)]

mod common;

use common::{ServerGuard, reply, req, reserve_loopback};
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::orca::{OrcaRecorder, OrcaResponseHook};
use pbrs_grpc::otel::channel::{instrument, key, observe};
use pbrs_grpc::otel::label;
use pbrs_grpc::resolver::ResolverConfig;
use pbrs_grpc::{Channel, ChannelConfig, Request, Response, Router, ServerConfig, Status};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Barrier;

struct Collector {
    provider: SdkMeterProvider,
    exporter: InMemoryMetricExporter,
}

impl Collector {
    fn start(optional: &[&str]) -> Self {
        let exporter = InMemoryMetricExporter::default();
        let reader = PeriodicReader::builder(exporter.clone()).build();
        let provider = SdkMeterProvider::builder().with_reader(reader).build();
        observe(&provider.meter("test"), optional);
        Self { provider, exporter }
    }

    /// One instrument for `target`: its values (the sum, for a histogram) by
    /// their other labels. Other tests share the process.
    fn read(&self, name: &str, target: &str) -> BTreeMap<String, f64> {
        self.exporter.reset();
        self.provider.force_flush().expect("flush");
        let mut out = BTreeMap::new();
        let mut add = |labels: Vec<(String, String)>, value: f64| {
            let (own, rest): (Vec<_>, Vec<_>) = labels
                .into_iter()
                .partition(|(key, _)| key == label::TARGET);
            if own.iter().any(|(_, value)| value == target) {
                let mut rest: Vec<_> = rest.iter().map(|(k, v)| format!("{k}={v}")).collect();
                rest.sort();
                assert!(out.insert(rest.join(" "), value).is_none(), "duplicate");
            }
        };
        macro_rules! points {
            ($points:expr, $value:expr) => {
                for point in $points.data_points() {
                    let labels = point.attributes();
                    let labels = labels.map(|kv| (kv.key.to_string(), kv.value.to_string()));
                    add(labels.collect(), $value(point));
                }
            };
        }
        for resource in self.exporter.get_finished_metrics().expect("metrics") {
            let metrics = resource.scope_metrics().flat_map(|scope| scope.metrics());
            for metric in metrics.filter(|metric| metric.name() == name) {
                match metric.data() {
                    AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                        assert!(sum.is_monotonic());
                        points!(
                            sum,
                            |point: &opentelemetry_sdk::metrics::data::SumDataPoint<u64>| point
                                .value()
                                as f64
                        );
                    }
                    AggregatedMetrics::I64(MetricData::Sum(sum)) => {
                        assert!(!sum.is_monotonic());
                        points!(
                            sum,
                            |point: &opentelemetry_sdk::metrics::data::SumDataPoint<i64>| point
                                .value()
                                as f64
                        );
                    }
                    AggregatedMetrics::F64(MetricData::Histogram(histogram)) => {
                        points!(
                            histogram,
                            |point: &opentelemetry_sdk::metrics::data::HistogramDataPoint<f64>| {
                                point.sum()
                            }
                        );
                    }
                    other => panic!("unexpected data: {other:?}"),
                }
            }
        }
        out
    }

    /// Wait until the instrument reads exactly `want`.
    async fn reaches(&self, name: &str, target: &str, want: &[(&str, f64)]) {
        let want: BTreeMap<String, f64> = want
            .iter()
            .map(|(labels, value)| ((*labels).to_owned(), *value))
            .collect();
        for _ in 0..500 {
            if self.read(name, target) == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(self.read(name, target), want, "{name}");
    }
}

struct Greets {
    ok: bool,
    pair: Barrier,
}

impl Greeter for Greets {
    async fn say_hello(&self, call: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        if call.get_ref().name() == "pair" {
            self.pair.wait().await;
        }
        if self.ok {
            Ok(Response::new(reply("hi")))
        } else {
            Err(Status::internal("no"))
        }
    }
}

async fn serve(ok: bool, config: ServerConfig, load: OrcaRecorder) -> (SocketAddr, ServerGuard) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let guard = ServerGuard(tokio::spawn(async move {
        Router::new()
            .config(config)
            .add_service(GreeterServer::new(Greets {
                ok,
                pair: Barrier::new(2),
            }))
            .on_response(OrcaResponseHook::new(load))
            .serve_listener(listener)
            .await
            .ok();
    }));
    (address, guard)
}

async fn say(channel: &Channel) -> Result<(), Status> {
    let client = GreeterClient::new(channel.clone());
    client.say_hello(Request::new(req("ada"))).await.map(drop)
}

async fn balanced(target: &str, policy: &str) -> Channel {
    let resolver = ResolverConfig::static_only()
        .with_default_service_config(&format!(r#"{{"loadBalancingConfig":[{policy}]}}"#));
    Channel::connect_uri(target, resolver).await.unwrap()
}

#[tokio::test]
async fn counts_first_connections_and_why_they_ended() {
    let all = [
        label::BACKEND_SERVICE,
        label::LOCALITY,
        key::DISCONNECT_ERROR,
        key::SECURITY_LEVEL,
    ];
    let full = Collector::start(&all);
    let plain = Collector::start(&[]);
    // Without xDS these two have no value.
    let place = "grpc.lb.backend_service= grpc.lb.locality=";
    let open = format!("{place} grpc.security_level=none");
    let ended = |why| format!("grpc.disconnect_error={why} {place}");

    let idle = ServerConfig::new().max_connection_idle(Duration::from_millis(200));
    for resolved in [false, true] {
        let (address, _guard) = serve(true, idle, OrcaRecorder::new()).await;
        let target = if resolved {
            format!("ipv4:{address}")
        } else {
            address.to_string()
        };
        let channel = if resolved {
            balanced(&target, r#"{"round_robin":{}}"#).await
        } else {
            Channel::connect(address).await.unwrap()
        };
        say(&channel).await.unwrap();
        let succeeded = instrument::SUBCHANNEL_CONN_SUCCEEDED;
        full.reaches(succeeded, &target, &[(place, 1.0)]).await;
        plain.reaches(succeeded, &target, &[("", 1.0)]).await;
        full.reaches(instrument::SUBCHANNEL_OPEN, &target, &[(&open, 1.0)])
            .await;

        // The server closes the idle connection.
        let disconnections = instrument::SUBCHANNEL_DISCONNECTIONS;
        full.reaches(instrument::SUBCHANNEL_OPEN, &target, &[(&open, 0.0)])
            .await;
        let goaway = ended("GOAWAY NO_ERROR");
        full.reaches(disconnections, &target, &[(&goaway, 1.0)])
            .await;
        plain.reaches(disconnections, &target, &[("", 1.0)]).await;

        // This side closes the next one.
        say(&channel).await.unwrap();
        drop(channel);
        let shutdown = ended("subchannel shutdown");
        full.reaches(disconnections, &target, &[(&goaway, 1.0), (&shutdown, 1.0)])
            .await;
        full.reaches(succeeded, &target, &[(place, 2.0)]).await;
        full.reaches(instrument::SUBCHANNEL_OPEN, &target, &[(&open, 0.0)])
            .await;
        assert!(
            full.read(instrument::SUBCHANNEL_CONN_FAILED, &target)
                .is_empty()
        );
    }
}

/// The peer chooses the code, so it must not be able to add label values.
#[tokio::test]
async fn unknown_goaway_codes_share_one_label_value() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let full = Collector::start(&[key::DISCONNECT_ERROR]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let _guard = ServerGuard(tokio::spawn(async move {
        for code in 0x1000_u32..0x2000 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut preface = [0; 24];
            socket.read_exact(&mut preface).await.unwrap();
            let settings = [0, 0, 0, 4, 0, 0, 0, 0, 0];
            socket.write_all(&settings).await.unwrap();
            // Answer the first request, so that the connection is in use.
            let mut head = [0; 9];
            while head[3] != 1 {
                socket.read_exact(&mut head).await.unwrap();
                let length = usize::from(head[1]) << 8 | usize::from(head[2]);
                socket.read_exact(&mut vec![0; length]).await.unwrap();
            }
            let mut goaway = vec![0, 0, 8, 7, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            goaway.extend(code.to_be_bytes());
            socket.write_all(&goaway).await.unwrap();
            socket.shutdown().await.ok();
            socket.read_to_end(&mut Vec::new()).await.ok();
        }
    }));
    let channel = Channel::connect(address).await.unwrap();
    for _ in 0..3 {
        let call = tokio::time::timeout(Duration::from_secs(10), say(&channel));
        assert!(call.await.expect("the call ends").is_err());
    }
    let target = address.to_string();
    let mut seen = BTreeMap::new();
    for _ in 0..500 {
        seen = full.read(instrument::SUBCHANNEL_DISCONNECTIONS, &target);
        if seen.values().sum::<f64>() >= 3.0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let labels: Vec<_> = seen.keys().map(String::as_str).collect();
    assert_eq!(labels, ["grpc.disconnect_error=GOAWAY UNKNOWN"]);
}

#[tokio::test]
async fn counts_failed_first_connections() {
    let collector = Collector::start(&[]);
    let reserved = reserve_loopback();
    let address = reserved.addr();
    let failed = instrument::SUBCHANNEL_CONN_FAILED;
    assert!(Channel::connect(address).await.is_err());
    let direct = collector.read(failed, &address.to_string());
    assert!(direct.get("").is_some_and(|n| *n >= 1.0), "{direct:?}");

    let target = format!("ipv4:{address}");
    let channel = balanced(&target, r#"{"pick_first":{}}"#).await;
    assert!(say(&channel).await.is_err());
    let resolved = collector.read(failed, &target);
    assert!(resolved.get("").is_some_and(|n| *n >= 1.0), "{resolved:?}");
}

#[tokio::test]
async fn counts_connections_opened_for_more_streams() {
    let collector = Collector::start(&[]);
    let config = ServerConfig::new().max_concurrent_streams(1);
    let (address, _guard) = serve(true, config, OrcaRecorder::new()).await;
    let config = ChannelConfig::new().max_connections_per_subchannel(4);
    let channel = Channel::connect_with(address, config).await.unwrap();
    // Each of these calls waits for the other one at the server.
    let client = GreeterClient::new(channel.clone());
    let (one, two) = tokio::join!(
        client.say_hello(Request::new(req("pair"))),
        client.say_hello(Request::new(req("pair")))
    );
    one.unwrap();
    two.unwrap();
    let target = address.to_string();
    collector
        .reaches(instrument::SUBCHANNEL_CONN_SUCCEEDED, &target, &[("", 2.0)])
        .await;
    collector
        .reaches(instrument::SUBCHANNEL_OPEN, &target, &[("", 2.0)])
        .await;
}

#[tokio::test]
async fn describes_weighted_round_robin_schedules() {
    let collector = Collector::start(&[]);
    let load = |utilization| {
        let load = OrcaRecorder::new();
        load.set_application_utilization(utilization);
        load.set_rps_fractional(100.0);
        load
    };
    let (one, _one) = serve(true, ServerConfig::new(), load(0.5)).await;
    let (two, _two) = serve(true, ServerConfig::new(), load(0.25)).await;
    let target = format!("ipv4:{one},{two}");
    let channel = balanced(
        &target,
        r#"{"weighted_round_robin":{"blackoutPeriod":"0s","weightUpdatePeriod":"0.1s",
            "weightExpirationPeriod":"1s"}}"#,
    )
    .await;
    say(&channel).await.unwrap();
    // The first schedule has no weights at all.
    let read = |name| {
        collector
            .read(name, &target)
            .get("")
            .copied()
            .unwrap_or(0.0)
    };
    assert!(read(instrument::WRR_FALLBACK) >= 1.0);
    assert!(read(instrument::WRR_NOT_YET_USABLE) >= 1.0);
    assert_eq!(read(instrument::WRR_STALE), 0.0);
    for _ in 0..10 {
        say(&channel).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    // Weights are requests per second over utilization: 200 and 400.
    assert!(read(instrument::WRR_WEIGHTS) >= 600.0);
    let fallbacks = read(instrument::WRR_FALLBACK);
    say(&channel).await.unwrap();
    assert_eq!(read(instrument::WRR_FALLBACK), fallbacks);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    say(&channel).await.unwrap();
    assert!(read(instrument::WRR_STALE) >= 1.0);
}

#[tokio::test]
async fn counts_outlier_ejections() {
    let collector = Collector::start(&[label::LOCALITY, label::BACKEND_SERVICE]);
    let mut guards = Vec::new();
    let mut addresses = Vec::new();
    for ok in [false, false, true, true] {
        let (address, guard) = serve(ok, ServerConfig::new(), OrcaRecorder::new()).await;
        addresses.push(address.to_string());
        guards.push(guard);
    }
    let target = format!("ipv4:{}", addresses.join(","));
    let channel = balanced(
        &target,
        r#"{"outlier_detection":{"interval":"0.5s","baseEjectionTime":"30s",
            "maxEjectionPercent":25,
            "failurePercentageEjection":{"threshold":50,"enforcementPercentage":100,
                "minimumHosts":2,"requestVolume":3},
            "childPolicy":[{"round_robin":{}}]}}"#,
    )
    .await;
    for _ in 0..16 {
        say(&channel).await.ok();
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    say(&channel).await.ok();
    let method = "grpc.lb.outlier_detection.detection_method=failure_percentage";
    let service = "grpc.lb.backend_service=";
    // Only one of four may be out, and there is no locality.
    collector
        .reaches(
            instrument::EJECTIONS_ENFORCED,
            &target,
            &[(&format!("{service} {method}"), 1.0)],
        )
        .await;
    let reason = "grpc.lb.outlier_detection.unenforced_reason=max_ejection_overflow";
    collector
        .reaches(
            instrument::EJECTIONS_UNENFORCED,
            &target,
            &[(&format!("{service} {method} {reason}"), 1.0)],
        )
        .await;
}
