// Append to a disposable copy of pbrs-grpc/tests/resolver.rs.
#[tokio::test]
async fn dns_ignores_unused_policy_config() {
    let (a, _, _guard_a) = serve_named("A").await;
    let (b, _, _guard_b) = serve_named("B").await;
    let (resolver, _) = a2_resolver(
        Arc::new(FixedAddrs(vec![a, b])),
        &[
            r#"grpc_config=[{"serviceConfig":{"loadBalancingConfig":[{"unknown_one":{}},{"round_robin":{}},{"pick_first":{"shuffleAddressList":"wrong"}}]}}]"#,
        ],
    );
    let channel = Channel::connect_uri(A2_URI, resolver)
        .await
        .unwrap_or_else(|err| {
            panic!(
                "expected round_robin, got {:?}: {}",
                err.code(),
                err.message()
            )
        });
    let client = GreeterClient::new(channel);
    for tag in ["A:ada", "B:ada", "A:ada", "B:ada"] {
        unary_tag_is(&client, tag).await;
    }
}
