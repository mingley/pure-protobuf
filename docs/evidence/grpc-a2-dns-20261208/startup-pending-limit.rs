#[tokio::test]
async fn observe_waiting_request_at_first_valid_cap() {
    let (addr, calls, _guard) = serve_named("A").await;
    let (resolver, records) = a2_resolver(Arc::new(FixedAddrs(vec![addr])), DNS_MALFORMED);
    let channel = Channel::connect_uri(A2_URI, resolver.with_dns_service_config_recovery(None))
        .await
        .unwrap()
        .max_concurrent_rpcs(1);
    let client = GreeterClient::new(channel.clone());
    let large = || Request::new(req("too long for sixteen bytes"));
    let limited = GreeterClient::new(channel.clone().max_encoding_message_size(16));
    let mut local_request = large();
    local_request.set_wait_for_ready(true);
    local_request.set_timeout(Duration::from_secs(5));
    let local = limited.say_hello(local_request).await.unwrap_err().code();
    assert_eq!(local, Code::ResourceExhausted);
    let mut request = large();
    request.set_wait_for_ready(true);
    request.set_timeout(Duration::from_secs(5));
    let mut pending = client.say_hello(request);
    tokio::select! {
        biased;
        result = &mut pending => panic!("early completion: {result:?}"),
        () = tokio::task::yield_now() => {}
    }
    assert_eq!(
        client.say_hello(large()).await.unwrap_err().code(),
        Code::ResourceExhausted
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let capped = &[r#"grpc_config=[{"serviceConfig":{
        "loadBalancingConfig":[{"pick_first":{}}],
        "methodConfig":[{"name":[{}],"maxRequestMessageBytes":16}]
    }}]"#];
    records.send(capped).unwrap();
    let first = pending.await.map(|_| Code::Ok).unwrap_or_else(|s| s.code());
    wait_for_dns_policy(&channel, "pick_first", Some(16)).await;
    let next = client.say_hello(large()).await.unwrap_err().code();
    println!(
        "local={local:?} waiting={first:?} fresh={next:?} backend_calls={}",
        calls.load(Ordering::SeqCst)
    );
    assert_eq!(next, Code::ResourceExhausted);
}
