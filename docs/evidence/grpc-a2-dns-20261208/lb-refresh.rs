// Append this probe to a disposable copy of pbrs-grpc/tests/resolver.rs.
#[tokio::test]
async fn dns_refresh_changes_runtime_balancer() {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let (resolver, records) = a2_resolver(
        Arc::new(FixedAddrs(vec![a, b])),
        &[r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"pick_first":{}}]}}]"#],
    );
    let channel = Channel::connect_uri(A2_URI, resolver)
        .await
        .expect("pick_first");
    let client = GreeterClient::new(channel.clone());
    let first = unary_tag(&client).await;
    for _ in 1..32 {
        unary_tag_is(&client, &first).await;
    }
    records
        .send(&[r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"round_robin":{}}]}}]"#])
        .expect("live DNS resolver");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !channel.service_config_doc().is_some_and(|doc| {
            doc.lb_policies()
                .first()
                .is_some_and(|policy| policy.name() == "round_robin")
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("channel adopted the round_robin document");
    let mut backends = std::collections::BTreeMap::new();
    for _ in 0..32 {
        *backends.entry(unary_tag(&client).await).or_insert(0) += 1;
    }
    assert_eq!(
        backends.len(),
        2,
        "backend counts after refresh: {backends:?}"
    );
}
