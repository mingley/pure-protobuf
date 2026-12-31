//! Session affinity, end to end (A55, A60).

use super::super::proto::envoy::extensions::filters::http::stateful_session::v3 as session_pb;
use super::super::proto::envoy::extensions::http::stateful_session::cookie::v3 as cookie_pb;
use super::super::proto::envoy::r#type::http::v3 as http_pb;
use super::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use core_pb::HealthStatus;

pub(super) const FILTER: &str = "envoy.extensions.filters.http.stateful_session.v3.StatefulSession";
const PER_ROUTE: &str = "envoy.extensions.filters.http.stateful_session.v3.StatefulSessionPerRoute";
const COOKIE: &str = "envoy.extensions.http.stateful_session.cookie.v3.CookieBasedSessionState";

/// Sessions in a cookie with this name and path that lasts a minute.
pub(super) fn sessions(name: &str, path: &str) -> session_pb::StatefulSession {
    let mut cookie = http_pb::Cookie::new();
    cookie.set_name(name);
    cookie.set_path(path);
    cookie.set_ttl(proto_duration(Duration::from_secs(60)));
    let mut state = cookie_pb::CookieBasedSessionState::new();
    state.set_cookie(cookie);
    with_state(&any(COOKIE, &state))
}

fn with_state(state: &Any) -> session_pb::StatefulSession {
    let mut config = core_pb::TypedExtensionConfig::new();
    config.set_name("cookie");
    config.set_typed_config(state.clone());
    let mut filter = session_pb::StatefulSession::new();
    filter.set_session_state(config);
    filter
}

/// A listener whose sessions are in the cookie `sid`.
pub(super) fn keeping_sessions() -> Item {
    let mut hcm = manager();
    let config = sessions("sid", "");
    hcm.http_filters_mut()
        .push(filter("session", FILTER, &config));
    listener("svc", hcm)
}

fn retrying(cluster: &str) -> route_pb::RouteAction {
    let mut retry = route_pb::RetryPolicy::new();
    retry.set_retry_on("unavailable");
    retry.set_num_retries(u32_value(3));
    let mut action = to_cluster(cluster);
    action.set_retry_policy(retry);
    action
}

/// Endpoints in one locality, each with a health status.
fn with_health(name: &str, list: &[(SocketAddr, HealthStatus)]) -> Item {
    let addresses: Vec<_> = list.iter().map(|(address, _)| *address).collect();
    edited(name, &addresses, |index, entry| {
        entry.set_health_status(list[index].1);
    })
}

/// A cluster whose sessions may stay with endpoints in these states.
fn holding(name: &str, states: &[HealthStatus]) -> Item {
    let mut set = core_pb::HealthStatusSet::new();
    for state in states {
        set.statuses_mut().push(*state);
    }
    let mut config = cluster_pb::cluster::CommonLbConfig::new();
    config.set_override_host_status(set);
    let mut cluster = eds_cluster(name);
    cluster.set_common_lb_config(config);
    item(Kind::Cluster, name, &cluster)
}

fn metadata(cookie: Option<&str>) -> crate::Metadata {
    let mut metadata = crate::Metadata::new();
    if let Some(cookie) = cookie {
        metadata.insert("cookie", cookie).expect("cookie");
    }
    metadata
}

fn request<T>(message: T, cookie: Option<&str>) -> Request<T> {
    let mut request = Request::new(message);
    *request.metadata_mut() = metadata(cookie);
    request
}

/// The `name=value` part of the one `set-cookie` a response may have.
pub(super) fn pair<'a>(mut values: impl Iterator<Item = &'a str>) -> Option<String> {
    let cookie = values.next()?;
    assert_eq!(values.next(), None, "one cookie at most");
    assert!(cookie.contains("; HttpOnly"), "{cookie}");
    assert!(cookie.ends_with("; Max-Age=60"), "{cookie}");
    Some(cookie.split(';').next().expect("pair").to_owned())
}

/// The addresses and the cluster in a cookie.
fn contents(cookie: &str) -> String {
    let (_, value) = cookie.split_once('=').expect("name");
    String::from_utf8(STANDARD.decode(value).expect("base64")).expect("text")
}

/// Which backend answers, and the cookie it comes with.
async fn drive(
    channel: &Channel,
    path: &'static str,
    cookie: Option<&str>,
) -> Result<(String, Option<String>), Status> {
    let done = async {
        let (metadata, answer) = match path {
            UNARY => {
                let message = request(HelloRequest::new(), cookie);
                let reply = channel.unary::<_, HelloReply>(path, message).await?;
                (
                    reply.metadata().clone(),
                    reply.get_ref().message().to_string(),
                )
            }
            CLIENT => {
                let (tx, call) =
                    channel.client_streaming::<HelloRequest, HelloReply>(path, request((), cookie));
                tx.send(HelloRequest::new()).await.ok();
                drop(tx);
                let reply = call.await?;
                (
                    reply.metadata().clone(),
                    reply.get_ref().message().to_string(),
                )
            }
            _ => {
                let mut reply = if path == SERVER {
                    let message = request(HelloRequest::new(), cookie);
                    channel
                        .server_streaming::<_, HelloReply>(path, message)
                        .await?
                } else {
                    let (tx, call) =
                        channel.bidi::<HelloRequest, HelloReply>(path, request((), cookie));
                    tx.send(HelloRequest::new()).await.ok();
                    drop(tx);
                    call.await?
                };
                let metadata = reply.metadata().clone();
                let message = reply.get_mut().message().await?.expect("one message");
                (metadata, message.message().to_string())
            }
        };
        Ok((answer, pair(metadata.get_all("set-cookie"))))
    };
    tokio::time::timeout(Duration::from_secs(10), done)
        .await
        .expect("the call ends")
}

async fn unary(channel: &Channel, cookie: Option<&str>) -> (String, Option<String>) {
    drive(channel, UNARY, cookie).await.expect("call")
}

#[tokio::test]
async fn a_session_stays_on_its_backend() {
    let backends = [backend("a").await, backend("b").await, backend("c").await];
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        // The second route has no retries, which takes other code for bidi.
        routes([
            route("/helloworld.Greeter/S", retrying("c")),
            route("/", to_cluster("c")),
        ]),
        cluster("c"),
        endpoints("c", &backends.each_ref().map(|backend| backend.address)),
    ]);
    let channel = connect(&plane).await;
    let mut used = BTreeSet::new();
    for path in [UNARY, SERVER, CLIENT, BIDI, UNARY, SERVER, CLIENT, BIDI] {
        let (first, cookie) = drive(&channel, path, None).await.expect(path);
        let cookie = cookie.expect("a new session");
        let address = backends
            .iter()
            .zip(["a", "b", "c"])
            .find(|(_, name)| *name == first)
            .map(|(backend, _)| backend.address)
            .expect("known");
        assert_eq!(contents(&cookie), format!("{address};c"));
        let others = format!("theme=dark; {cookie}; x=y");
        for path in [UNARY, SERVER, CLIENT, BIDI, UNARY] {
            let (answer, news) = drive(&channel, path, Some(&others)).await.expect(path);
            assert_eq!(answer, first, "{path}");
            assert_eq!(news, None, "{path}");
        }
        used.insert(first);
    }
    // New sessions still spread over the backends.
    assert!(used.len() > 1, "{used:?}");
}

#[tokio::test]
async fn a_retry_stays_on_the_backend_too() {
    for path in [UNARY, SERVER, CLIENT, BIDI] {
        let backends = [
            backend("a").await,
            backend_with("b", 2, Duration::ZERO).await,
            backend("c").await,
        ];
        let plane = ControlPlane::start().await;
        plane.set([
            keeping_sessions(),
            routes([route("/", retrying("c"))]),
            cluster("c"),
            endpoints("c", &backends.each_ref().map(|backend| backend.address)),
        ]);
        let channel = connect(&plane).await;
        let value = STANDARD.encode(format!("{};c", backends[1].address));
        let answer = drive(&channel, path, Some(&format!("sid={value}"))).await;
        assert_eq!(answer.expect(path), ("b".to_owned(), None), "{path}");
        assert_eq!(backends[1].calls.load(Ordering::SeqCst), 3, "{path}");
    }
}

#[tokio::test]
async fn an_error_starts_a_session() {
    let down = backend_with("down", u32::MAX, Duration::ZERO).await;
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[down.address]),
    ]);
    let channel = connect(&plane).await;
    for path in [UNARY, SERVER, CLIENT, BIDI] {
        let status = drive(&channel, path, None).await.expect_err(path);
        assert_eq!(status.message(), "try again");
        let cookie = pair(status.metadata().get_all("set-cookie")).expect("cookie");
        assert_eq!(contents(&cookie), format!("{};c", down.address), "{path}");
        let status = drive(&channel, path, Some(&cookie)).await.expect_err(path);
        assert_eq!(status.metadata().get("set-cookie"), None, "{path}");
    }
}

#[tokio::test]
async fn a_session_stays_in_its_cluster() {
    let (one, two) = (backend("one").await, backend("two").await);
    let split = |names: &[&str]| {
        let mut clusters = route_pb::WeightedCluster::new();
        for name in names {
            let mut entry = route_pb::weighted_cluster::ClusterWeight::new();
            entry.set_name(*name);
            entry.set_weight(u32_value(1));
            clusters.clusters_mut().push(entry);
        }
        let mut action = route_pb::RouteAction::new();
        action.set_weighted_clusters(clusters);
        routes([route("/", action)])
    };
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        split(&["first", "second"]),
        cluster("first"),
        cluster("second"),
        endpoints("first", &[one.address]),
        endpoints("second", &[two.address]),
    ]);
    let channel = connect(&plane).await;
    let first = eventually(async || {
        let (answer, cookie) = unary(&channel, None).await;
        cookie.filter(|_| answer == "one")
    })
    .await;
    assert_eq!(contents(&first), format!("{};first", one.address));
    for _ in 0..30 {
        assert_eq!(
            unary(&channel, Some(&first)).await,
            ("one".to_owned(), None)
        );
    }
    // A cluster that the route no longer has cannot keep a session.
    plane.set([split(&["second"])]);
    let moved = eventually(async || unary(&channel, Some(&first)).await.1).await;
    assert_eq!(contents(&moved), format!("{};second", two.address));
    // A cookie without a cluster is not complete.
    let old = format!("sid={}", STANDARD.encode(two.address.to_string()));
    let (_, news) = unary(&channel, Some(&old)).await;
    assert_eq!(news.expect("complete cookie"), moved);
}

#[tokio::test]
async fn a_draining_backend_keeps_its_sessions_only() {
    let (one, two) = (backend("one").await, backend("two").await);
    let health = |state| {
        with_health(
            "c",
            &[(one.address, state), (two.address, HealthStatus::Healthy)],
        )
    };
    let plane = ControlPlane::start().await;
    let every = [
        HealthStatus::Unknown,
        HealthStatus::Healthy,
        HealthStatus::Draining,
    ];
    plane.set([
        keeping_sessions(),
        routes([route("/", to_cluster("c"))]),
        holding("c", &every),
        health(HealthStatus::Healthy),
    ]);
    let channel = connect(&plane).await;
    let cookie = eventually(async || {
        let (answer, cookie) = unary(&channel, None).await;
        cookie.filter(|_| answer == "one")
    })
    .await;
    let quiet = async || {
        let mut answers = BTreeSet::new();
        for _ in 0..6 {
            answers.insert(unary(&channel, None).await.0);
        }
        (answers == ["two".to_owned()].into()).then_some(())
    };
    plane.set([health(HealthStatus::Draining)]);
    eventually(quiet).await;
    for _ in 0..5 {
        assert_eq!(
            unary(&channel, Some(&cookie)).await,
            ("one".to_owned(), None)
        );
    }
    // A new client of the same session gets there as well.
    let other = connect(&plane).await;
    assert_eq!(unary(&other, Some(&cookie)).await, ("one".to_owned(), None));
    assert_eq!(unary(&other, None).await.0, "two");

    // The cluster can stop that, and by default does not allow it.
    for cluster in [holding("c", &every[..2]), cluster("c")] {
        plane.set([holding("c", &every)]);
        eventually(async || (unary(&channel, Some(&cookie)).await.0 == "one").then_some(())).await;
        plane.set([cluster]);
        let moved = eventually(async || unary(&channel, Some(&cookie)).await.1).await;
        assert_eq!(contents(&moved), format!("{};c", two.address));
    }
    // Nor does a state that never keeps sessions.
    plane.set([
        holding("c", &[HealthStatus::Unhealthy]),
        health(HealthStatus::Healthy),
    ]);
    eventually(async || {
        let (answer, news) = unary(&channel, Some(&cookie)).await;
        (answer == "two").then_some(news?)
    })
    .await;
}

#[tokio::test]
async fn a_session_moves_when_its_backend_is_gone() {
    let live = backend("live").await;
    let dead = {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        listener.local_addr().expect("address")
    };
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[live.address, dead]),
    ]);
    let channel = connect(&plane).await;
    let value = STANDARD.encode(format!("{dead};c"));
    // The first call finds the backend dead and goes on. Later calls know.
    for _ in 0..5 {
        let (answer, news) = unary(&channel, Some(&format!("sid={value}"))).await;
        assert_eq!(answer, "live");
        let news = contents(&news.expect("moved"));
        assert_eq!(news, format!("{};c", live.address));
    }
    // An address that the cluster does not have is never contacted.
    let value = STANDARD.encode("192.0.2.1:1;c");
    let (_, news) = unary(&channel, Some(&format!("sid={value}"))).await;
    assert!(news.is_some());
}

#[tokio::test]
async fn a_session_knows_every_address_of_its_backend() {
    let one = backend("one").await;
    let two = backend("two").await;
    let dead: SocketAddr = "127.0.0.1:1".parse().expect("address");
    let list = edited("c", &[dead, two.address], |index, entry| {
        if index == 0 {
            let mut endpoint = entry.endpoint().to_owned();
            let mut other = endpoint_pb::endpoint::AdditionalAddress::new();
            other.set_address(socket_address(one.address));
            endpoint.additional_addresses_mut().push(other);
            entry.set_endpoint(endpoint);
        }
    });
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        list,
    ]);
    let channel = connect(&plane).await;
    let full = format!("{dead},{};c", one.address);
    // One of the addresses is enough to find the backend.
    let partial = format!("sid={}", STANDARD.encode(format!("{};c", one.address)));
    let (answer, news) = unary(&channel, Some(&partial)).await;
    assert_eq!(answer, "one");
    let news = news.expect("the whole list");
    assert_eq!(contents(&news), full);
    for _ in 0..4 {
        assert_eq!(unary(&channel, Some(&news)).await, ("one".to_owned(), None));
    }
}

/// Every policy obeys a session, whatever it would pick itself.
#[tokio::test]
async fn sessions_work_with_every_policy() {
    use cluster_pb::cluster::LbPolicy;
    let backends = [backend("a").await, backend("b").await, backend("c").await];
    let addresses = backends.each_ref().map(|backend| backend.address);
    for (policy, outlier) in [
        (LbPolicy::RoundRobin, true),
        (LbPolicy::LeastRequest, false),
        (LbPolicy::LeastRequest, true),
        (LbPolicy::RingHash, false),
        (LbPolicy::RingHash, true),
    ] {
        let mut custom = eds_cluster("c");
        custom.set_lb_policy(policy);
        if outlier {
            custom.set_outlier_detection(cluster_pb::OutlierDetection::new());
        }
        let plane = ControlPlane::start().await;
        plane.set([
            keeping_sessions(),
            routes([route("/", to_cluster("c"))]),
            item(Kind::Cluster, "c", &custom),
            item(
                Kind::Endpoints,
                "c",
                &assignment(
                    "c",
                    &[(0, "x", 1, &addresses[..2]), (0, "y", 3, &addresses[2..])],
                ),
            ),
        ]);
        let channel = connect(&plane).await;
        for (address, name) in addresses.iter().zip(["a", "b", "c"]) {
            let value = STANDARD.encode(format!("{address};c"));
            for _ in 0..5 {
                let answer = unary(&channel, Some(&format!("sid={value}"))).await;
                assert_eq!(answer, (name.to_owned(), None), "{policy:?} {outlier}");
            }
        }
    }
}

#[tokio::test]
async fn an_ejected_backend_loses_its_sessions() {
    let bad = backend_with("bad", u32::MAX, Duration::ZERO).await;
    let good = [backend("b").await, backend("c").await];
    let mut outlier = cluster_pb::OutlierDetection::new();
    outlier.set_interval(proto_duration(Duration::from_millis(100)));
    outlier.set_base_ejection_time(proto_duration(Duration::from_secs(60)));
    outlier.set_max_ejection_percent(u32_value(50));
    outlier.set_enforcing_success_rate(u32_value(0));
    outlier.set_enforcing_failure_percentage(u32_value(100));
    outlier.set_failure_percentage_threshold(u32_value(50));
    outlier.set_failure_percentage_minimum_hosts(u32_value(1));
    outlier.set_failure_percentage_request_volume(u32_value(3));
    let mut watched = eds_cluster("c");
    watched.set_outlier_detection(outlier);
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        routes([route("/", to_cluster("c"))]),
        item(Kind::Cluster, "c", &watched),
        endpoints("c", &[bad.address, good[0].address, good[1].address]),
    ]);
    let channel = connect(&plane).await;
    let cookie = format!("sid={}", STANDARD.encode(format!("{};c", bad.address)));
    // Failures of the session itself count.
    let (answer, news) =
        eventually(async || drive(&channel, UNARY, Some(&cookie)).await.ok()).await;
    assert_ne!(answer, "bad");
    assert!(news.is_some());
}

#[tokio::test]
async fn routes_override_the_session_filter() {
    let backends = [backend("a").await, backend("b").await];
    let mut off = session_pb::StatefulSessionPerRoute::new();
    off.set_disabled(true);
    let mut own = session_pb::StatefulSessionPerRoute::new();
    own.set_stateful_session(sessions("own", ""));
    let mut elsewhere = session_pb::StatefulSessionPerRoute::new();
    elsewhere.set_stateful_session(sessions("sid", "/other.Service"));
    let mut disabled = route_pb::FilterConfig::new();
    disabled.set_disabled(true);
    let mut list = Vec::new();
    for (header, config) in [
        ("off", any(PER_ROUTE, &off)),
        ("own", any(PER_ROUTE, &own)),
        ("elsewhere", any(PER_ROUTE, &elsewhere)),
        (
            "disabled",
            any("envoy.config.route.v3.FilterConfig", &disabled),
        ),
    ] {
        let mut route = route("/", to_cluster("c"));
        let mut rule = route_pb::HeaderMatcher::new();
        rule.set_name(header);
        rule.set_present_match(true);
        route.match_mut().headers_mut().push(rule);
        route
            .typed_per_filter_config_mut()
            .insert("session", config);
        list.push(route);
    }
    list.push(route("/", to_cluster("c")));
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        routes(list),
        cluster("c"),
        endpoints("c", &backends.each_ref().map(|backend| backend.address)),
    ]);
    let channel = connect(&plane).await;
    for (header, cookie) in [
        ("off", None),
        ("own", Some("own=")),
        ("elsewhere", None),
        ("disabled", None),
        ("plain", Some("sid=")),
    ] {
        let mut request = Request::new(HelloRequest::new());
        let metadata = request.metadata_mut();
        metadata.insert(header, "1").expect("header");
        let reply = channel.unary::<_, HelloReply>(UNARY, request).await;
        let reply = reply.expect("call");
        let set = pair(reply.metadata().get_all("set-cookie"));
        match cookie {
            Some(name) => assert!(set.expect(header).starts_with(name), "{header}"),
            None => assert_eq!(set, None, "{header}"),
        }
    }
}

/// The application sees the cookie wherever it looks.
#[tokio::test]
async fn interceptors_see_the_cookie() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    plane.set([
        keeping_sessions(),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let seen = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&seen);
    let channel = connect(&plane)
        .await
        .on_response(move |parts: &mut crate::ResponseParts| {
            count.fetch_add(
                parts.metadata().get_all("set-cookie").count(),
                Ordering::SeqCst,
            );
            Ok(())
        });
    for path in [UNARY, SERVER, CLIENT, BIDI] {
        drive(&channel, path, None).await.expect(path);
    }
    assert_eq!(seen.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn refuses_bad_session_filters() {
    let nameless = sessions("", "");
    let split = sessions("a;b", "");
    let mut state = cookie_pb::CookieBasedSessionState::new();
    let missing = with_state(&any(COOKIE, &state));
    let mut cookie = http_pb::Cookie::new();
    cookie.set_name("sid");
    let mut ttl = ProtoDuration::new();
    ttl.set_seconds(-1);
    cookie.set_ttl(ttl);
    state.set_cookie(cookie);
    let negative = with_state(&any(COOKIE, &state));
    let unknown = with_state(&any(
        "envoy.extensions.http.stateful_session.header.v3.X",
        &state,
    ));
    for (config, reason) in [
        (nameless, "has no name"),
        (split, "bad name or path"),
        (missing, "has no cookie"),
        (negative, "must be a valid duration"),
        (unknown, "unsupported type"),
    ] {
        let plane = ControlPlane::start().await;
        let mut hcm = manager();
        hcm.http_filters_mut()
            .push(filter("session", FILTER, &config));
        plane.set([listener("svc", hcm)]);
        let channel = connect(&plane).await;
        let error = plane.rejection(Kind::Listener).await;
        assert!(error.contains(reason), "{error}");
        assert!(say(&channel).await.is_err());
    }
    // A filter without a session state does nothing.
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    let mut hcm = manager();
    let config = session_pb::StatefulSession::new();
    hcm.http_filters_mut()
        .push(filter("session", FILTER, &config));
    plane.set([
        listener("svc", hcm),
        routes([route("/", to_cluster("c"))]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let channel = connect(&plane).await;
    assert_eq!(unary(&channel, None).await, ("one".to_owned(), None));
}
