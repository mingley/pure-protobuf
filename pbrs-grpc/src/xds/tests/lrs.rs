//! Load reports to the control plane.

use super::super::proto::envoy::service::load_stats::v3 as lrs_pb;
use super::*;
use endpoint_pb::ClusterStats;
use lrs_pb::{
    LoadReportingService, LoadReportingServiceServer, LoadStatsRequest, LoadStatsResponse,
};

/// A server that asks for reports and keeps what it gets.
#[derive(Clone)]
pub(super) struct Reports {
    /// The clusters to ask for. Empty asks for all of them.
    ask: watch::Sender<Vec<&'static str>>,
    /// Changing this ends the open streams.
    epoch: watch::Sender<u32>,
    streams: Arc<AtomicUsize>,
    features: Arc<Mutex<Vec<String>>>,
    pub(super) stats: Arc<Mutex<Vec<ClusterStats>>>,
}

impl Default for Reports {
    fn default() -> Self {
        Self {
            ask: watch::channel(Vec::new()).0,
            epoch: watch::channel(0).0,
            streams: Arc::default(),
            features: Arc::default(),
            stats: Arc::default(),
        }
    }
}

pub(super) fn service(reports: &Reports) -> LoadReportingServiceServer<Reports> {
    LoadReportingServiceServer::new(reports.clone())
}

impl LoadReportingService for Reports {
    async fn stream_load_stats(
        &self,
        mut request: Request<Streaming<LoadStatsRequest>>,
    ) -> Result<Response<Streaming<LoadStatsResponse>>, Status> {
        let (tx, stream) = Streaming::channel(1);
        let this = self.clone();
        this.streams.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(async move {
            let mut ask = this.ask.subscribe();
            let mut epoch = this.epoch.subscribe();
            ask.mark_changed();
            loop {
                tokio::select! {
                    _ = epoch.changed() => return,
                    _ = ask.changed() => {
                        let mut response = LoadStatsResponse::new();
                        let names = ask.borrow_and_update().clone();
                        response.set_send_all_clusters(names.is_empty());
                        for name in names {
                            response.clusters_mut().push(name);
                        }
                        response.set_load_reporting_interval(proto_duration(
                            Duration::from_millis(40),
                        ));
                        if tx.send(response).await.is_err() {
                            return;
                        }
                    }
                    message = request.get_mut().message() => {
                        let Ok(Some(message)) = message else { return };
                        if message.has_node() {
                            *this.features.lock().await = message
                                .node()
                                .client_features()
                                .into_iter()
                                .map(|feature| feature.to_string())
                                .collect();
                        }
                        let mut stats = this.stats.lock().await;
                        for cluster in message.cluster_stats() {
                            stats.push(cluster.to_owned());
                        }
                    }
                }
            }
        });
        Ok(Response::new(stream))
    }
}

/// Sums over every report so far. `active` is the latest value.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Totals {
    pub(super) issued: u64,
    pub(super) succeeded: u64,
    pub(super) failed: u64,
    pub(super) active: u64,
}

impl Reports {
    async fn zone(&self, cluster: &str, zone: &str) -> Totals {
        let mut totals = Totals::default();
        for report in self.stats.lock().await.iter() {
            if report.cluster_name() != cluster {
                continue;
            }
            for load in report.upstream_locality_stats() {
                if load.locality().zone() == zone {
                    totals.issued += load.total_issued_requests();
                    totals.succeeded += load.total_successful_requests();
                    totals.failed += load.total_error_requests();
                    totals.active = load.total_requests_in_progress();
                }
            }
        }
        totals
    }

    pub(super) async fn settles(&self, cluster: &str, zone: &str, want: Totals) {
        let last = Arc::new(Mutex::new(Totals::default()));
        let seen = Arc::clone(&last);
        let wait = async {
            loop {
                let now = self.zone(cluster, zone).await;
                if now == want {
                    return;
                }
                *seen.lock().await = now;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        if tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .is_err()
        {
            panic!("{cluster}/{zone}: {:?}, not {want:?}", last.lock().await);
        }
    }

    /// Total and per category.
    async fn drops(&self) -> (u64, BTreeMap<String, u64>) {
        let mut total = 0;
        let mut categories = BTreeMap::new();
        for report in self.stats.lock().await.iter() {
            total += report.total_dropped_requests();
            for drop in report.dropped_requests() {
                *categories.entry(drop.category().to_string()).or_default() += drop.dropped_count();
            }
        }
        (total, categories)
    }
}

pub(super) fn reporting(name: &str) -> cluster_pb::Cluster {
    let mut source = core_pb::ConfigSource::new();
    source.set_self(core_pb::SelfConfigSource::new());
    let mut cluster = eds_cluster(name);
    cluster.set_lrs_server(source);
    cluster
}

async fn drain(stream: &mut Streaming<HelloReply>) {
    while stream.message().await.expect("message").is_some() {}
}

#[tokio::test]
async fn reports_calls_and_backend_metrics_by_locality() {
    let good = backend("good").await;
    let bad = backend_with("bad", u32::MAX, Duration::ZERO).await;
    let plane = ControlPlane::start().await;
    let mut near = reporting("near");
    let mut eds = near.eds_cluster_config().to_owned();
    eds.set_service_name("near-endpoints");
    near.set_eds_cluster_config(eds);
    for name in ["cpu_utilization", "named_metrics.queue", "from_the_future"] {
        near.lrs_report_endpoint_metrics_mut().push(name);
    }
    plane.set([
        listener("svc", manager()),
        routes([
            route(UNARY, to_cluster("near")),
            route(SERVER, to_cluster("near")),
            route("/", to_cluster("quiet")),
        ]),
        item(Kind::Cluster, "near", &near),
        cluster("quiet"),
        item(
            Kind::Endpoints,
            "near-endpoints",
            &assignment(
                "near-endpoints",
                &[(0, "a", 1, &[good.address]), (0, "b", 1, &[bad.address])],
            ),
        ),
        endpoints("quiet", &[good.address]),
    ]);
    let channel = connect(&plane).await;
    let (mut succeeded, mut failed) = (0, 0);
    for _ in 0..10 {
        match say(&channel).await {
            Ok(_) => succeeded += 1,
            Err(_) => failed += 1,
        }
    }
    assert!(succeeded > 0 && failed > 0, "{succeeded} and {failed}");
    let reports = &plane.control.reports;
    let expect = |count, ok| Totals {
        issued: count,
        succeeded: if ok { count } else { 0 },
        failed: if ok { 0 } else { count },
        active: 0,
    };
    reports.settles("near", "a", expect(succeeded, true)).await;
    reports.settles("near", "b", expect(failed, false)).await;

    let (mut cpu, mut queue) = ((0, 0.0), (0, 0.0));
    for report in reports.stats.lock().await.iter() {
        assert_eq!(report.cluster_name().to_string(), "near");
        assert_eq!(report.cluster_service_name().to_string(), "near-endpoints");
        assert!(report.has_load_report_interval());
        for load in report.upstream_locality_stats() {
            assert!(!load.has_mem_utilization());
            cpu.0 += load.cpu_utilization().num_requests_finished_with_metric();
            cpu.1 += load.cpu_utilization().total_metric_value();
            for metric in load.load_metric_stats() {
                assert_eq!(metric.metric_name().to_string(), "named_metrics.queue");
                queue.0 += metric.num_requests_finished_with_metric();
                queue.1 += metric.total_metric_value();
            }
        }
    }
    assert_eq!(cpu, (succeeded, 0.5 * succeeded as f64));
    assert_eq!(queue, (succeeded, 2.0 * succeeded as f64));
    assert!(
        reports
            .features
            .lock()
            .await
            .contains(&"envoy.lrs.supports_send_all_clusters".to_owned())
    );
}

#[tokio::test]
async fn reports_streams_when_they_end() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        item(Kind::Cluster, "c", &reporting("c")),
        endpoints("c", &[one.address]),
    ]);
    let channel = connect(&plane).await;
    let reports = &plane.control.reports;

    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("send");
    let mut stream = call.await.expect("bidi").into_inner();
    stream.message().await.expect("message").expect("some");
    let mut want = Totals {
        issued: 1,
        active: 1,
        ..Totals::default()
    };
    reports.settles("c", "a", want).await;
    drop(tx);
    drain(&mut stream).await;
    want = Totals {
        issued: 1,
        succeeded: 1,
        ..Totals::default()
    };
    reports.settles("c", "a", want).await;

    // A call its caller gives up is an error.
    let (tx, call) = channel.bidi::<HelloRequest, HelloReply>(BIDI, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("send");
    drop(call.await.expect("bidi"));
    drop(tx);
    want = Totals {
        issued: 2,
        succeeded: 1,
        failed: 1,
        active: 0,
    };
    reports.settles("c", "a", want).await;

    let mut stream = channel
        .server_streaming::<_, HelloReply>(SERVER, Request::new(HelloRequest::new()))
        .await
        .expect("server streaming")
        .into_inner();
    drain(&mut stream).await;
    let (tx, call) = channel.client_streaming::<HelloRequest, HelloReply>(CLIENT, Request::new(()));
    tx.send(HelloRequest::new()).await.expect("send");
    drop(tx);
    call.await.expect("client streaming");
    want = Totals {
        issued: 4,
        succeeded: 3,
        failed: 1,
        active: 0,
    };
    reports.settles("c", "a", want).await;
}

#[tokio::test]
async fn reports_dropped_requests() {
    let slow = backend_with("slow", 0, Duration::from_millis(300)).await;
    let plane = ControlPlane::start().await;
    let mut limited = reporting("dropping");
    let mut limit = cluster_pb::circuit_breakers::Thresholds::new();
    limit.set_max_requests(u32_value(1));
    let mut breakers = cluster_pb::CircuitBreakers::new();
    breakers.thresholds_mut().push(limit);
    limited.set_circuit_breakers(breakers);
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("dropping"))]),
        item(Kind::Cluster, "dropping", &limited),
        endpoints("dropping", &[slow.address]),
    ]);
    let channel = connect(&plane).await;
    let (first, second) = tokio::join!(say(&channel), say(&channel));
    assert!(first.is_ok() != second.is_ok());

    let mut overload = endpoint_pb::cluster_load_assignment::policy::DropOverload::new();
    overload.set_category("lb");
    overload.set_drop_percentage(percent(100));
    let mut policy = endpoint_pb::cluster_load_assignment::Policy::new();
    policy.drop_overloads_mut().push(overload);
    let mut dropping = assignment("dropping", &[(0, "a", 1, &[slow.address])]);
    dropping.set_policy(policy);
    plane.set([item(Kind::Endpoints, "dropping", &dropping)]);
    let mut dropped = 0;
    eventually(async || {
        let status = say(&channel).await.err()?;
        assert!(status.message().contains("\"lb\""), "{status}");
        dropped += 1;
        (dropped == 3).then_some(())
    })
    .await;
    // The circuit breaker's drop has no category.
    let want = (4, BTreeMap::from([("lb".to_owned(), 3)]));
    eventually(async || (plane.control.reports.drops().await == want).then_some(())).await;
}

#[tokio::test]
async fn follows_the_server_and_survives_losing_it() {
    let (one, two) = (backend("one").await, backend("two").await);
    let plane = ControlPlane::start().await;
    let reports = &plane.control.reports;
    reports.ask.send_replace(vec!["second"]);
    plane.set([
        listener("svc", manager()),
        routes([
            route(UNARY, to_cluster("first")),
            route("/", to_cluster("second")),
        ]),
        item(Kind::Cluster, "first", &reporting("first")),
        item(Kind::Cluster, "second", &reporting("second")),
        endpoints("first", &[one.address]),
        endpoints("second", &[two.address]),
    ]);
    let channel = connect(&plane).await;
    let ok = |count| Totals {
        issued: count,
        succeeded: count,
        ..Totals::default()
    };
    say(&channel).await.expect("call");
    let mut stream = channel
        .server_streaming::<_, HelloReply>(SERVER, Request::new(HelloRequest::new()))
        .await
        .expect("server streaming")
        .into_inner();
    drain(&mut stream).await;
    reports.settles("second", "a", ok(1)).await;
    assert_eq!(reports.zone("first", "a").await, ok(0));

    // Counts wait until the server asks for them.
    reports.ask.send_replace(Vec::new());
    reports.settles("first", "a", ok(1)).await;

    // They also wait for a new stream.
    reports.epoch.send_modify(|epoch| *epoch += 1);
    say(&channel).await.expect("call");
    reports.settles("first", "a", ok(2)).await;
    assert_eq!(reports.streams.load(Ordering::SeqCst), 2);

    // A cluster that goes away still sends its last counts.
    say(&channel).await.expect("call");
    plane.set([routes([route("/", to_cluster("second"))])]);
    reports.settles("first", "a", ok(3)).await;
}

#[tokio::test]
async fn rejects_another_load_server() {
    let plane = ControlPlane::start().await;
    let mut elsewhere = eds_cluster("c");
    elsewhere.set_lrs_server(ads());
    plane.set([
        listener("svc", manager()),
        routes([route("/", to_cluster("c"))]),
        item(Kind::Cluster, "c", &elsewhere),
    ]);
    let _channel = connect(&plane).await;
    let error = plane.rejection(Kind::Cluster).await;
    assert!(error.contains("lrs_server"), "{error}");
}
