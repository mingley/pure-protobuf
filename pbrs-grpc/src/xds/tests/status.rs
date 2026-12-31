//! The client status service.

use super::super::proto::envoy::admin::v3::ClientResourceStatus;
use super::super::proto::envoy::service::status::v3 as status_pb;
use super::super::proto::envoy::r#type::matcher::v3::NodeMatcher;
use super::*;
use status_pb::{ClientConfig, ClientStatusDiscoveryServiceClient, ClientStatusRequest};

/// What this test's channel reports. Other tests share the process.
async fn status(
    client: &ClientStatusDiscoveryServiceClient,
    scope: &str,
    contents: bool,
) -> Option<ClientConfig> {
    let mut request = ClientStatusRequest::new();
    request.set_exclude_resource_contents(!contents);
    let response = client
        .fetch_client_status(Request::new(request))
        .await
        .expect("status");
    let configs = response.get_ref().config();
    configs
        .into_iter()
        .find(|config| config.client_scope() == scope)
        .map(|config| config.to_owned())
}

fn states(config: &ClientConfig) -> Vec<(String, String, ClientResourceStatus)> {
    let url = |url: String| url.rsplit('.').next().expect("name").to_owned();
    config
        .generic_xds_configs()
        .into_iter()
        .map(|item| {
            assert_eq!(
                item.client_status() == ClientResourceStatus::Nacked,
                item.has_error_state()
            );
            (
                url(item.type_url().to_string()),
                item.name().to_string(),
                item.client_status(),
            )
        })
        .collect()
}

#[tokio::test]
async fn shows_what_the_control_plane_sent() {
    let one = backend("one").await;
    let plane = ControlPlane::start().await;
    plane.set([
        listener("status-test", manager()),
        routes([
            route(UNARY, to_cluster("c")),
            route("/", to_cluster("gone")),
        ]),
        cluster("c"),
        endpoints("c", &[one.address]),
    ]);
    let channel = Channel::connect_uri("xds:///status-test", bootstrap(&[plane.address]))
        .await
        .expect("connect");
    let socket = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = socket.local_addr().expect("address");
    let _server = Abort(tokio::spawn(async move {
        let router = Router::new().add_admin_services();
        router.serve_listener(socket).await.ok();
    }));
    let admin = Channel::connect(&address.to_string()).await.expect("admin");
    let client = ClientStatusDiscoveryServiceClient::new(admin);
    let scope = "xds:///status-test";

    let named = |kind: &str, name: &str, state| (kind.to_owned(), name.to_owned(), state);
    let config = status(&client, scope, true).await.expect("listed");
    assert_eq!(config.node().id().to_string(), "test-node");
    const ACKED: ClientResourceStatus = ClientResourceStatus::Acked;
    let mut want = vec![
        named("Listener", "status-test", ACKED),
        named("RouteConfiguration", "routes", ACKED),
        named("Cluster", "c", ACKED),
        named("Cluster", "gone", ClientResourceStatus::DoesNotExist),
        named("ClusterLoadAssignment", "c", ACKED),
    ];
    assert_eq!(states(&config), want);
    for item in config.generic_xds_configs() {
        let known = item.client_status() == ACKED;
        assert_eq!(item.has_xds_config(), known);
        assert_eq!(item.version_info().to_string().is_empty(), !known);
        assert_eq!(item.last_updated().seconds() > 1_700_000_000, known);
        if known {
            assert_eq!(
                item.xds_config().type_url().to_string(),
                item.type_url().to_string()
            );
        }
    }

    // A rejected update is shown next to the version still in use.
    let bad = assignment("c", &[(0, "a", 1, &[one.address, one.address])]);
    plane.set([item(Kind::Endpoints, "c", &bad)]);
    plane.rejection(Kind::Endpoints).await;
    want[4].2 = ClientResourceStatus::Nacked;
    let config = eventually(async || {
        let config = status(&client, scope, false).await.expect("listed");
        (states(&config) == want).then_some(config)
    })
    .await;
    let item = config.generic_xds_configs().get(4).expect("endpoints");
    assert!(!item.has_xds_config());
    let failure = item.error_state();
    let details = failure.details().to_string();
    assert!(details.contains("duplicate endpoint address"), "{details}");
    let version = |text: String| text.parse::<u64>().expect("version");
    assert!(version(failure.version_info().to_string()) > version(item.version_info().to_string()));
    plane.set([endpoints("c", &[one.address])]);
    want[4].2 = ACKED;
    eventually(async || {
        let config = status(&client, scope, false).await.expect("listed");
        (states(&config) == want).then_some(())
    })
    .await;

    // The streaming method answers each request.
    let (sender, call) = client.stream_client_status(Request::new(()));
    let mut answers = {
        sender.send(ClientStatusRequest::new()).await.expect("send");
        call.await.expect("open").into_inner()
    };
    assert!(answers.message().await.expect("first").is_some());
    let mut filtered = ClientStatusRequest::new();
    filtered.node_matchers_mut().push(NodeMatcher::new());
    sender.send(filtered).await.expect("send");
    let error = answers.message().await.expect_err("not supported");
    assert_eq!(error.code(), Code::InvalidArgument);

    drop(channel);
    eventually(async || status(&client, scope, false).await.is_none().then_some(())).await;
}
