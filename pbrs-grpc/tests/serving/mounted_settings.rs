//! Settings made on a generated server, once it shares a router.

use crate::common::{Echo, req};
use pbrs_grpc::{
    Channel, ChannelConfig, Code, GreeterClient, GreeterServer, HelloReply, HelloRequest, Request,
    Response, Router, Rpc, Server, ServerConfig, Service, ServiceExt, Status,
};
use std::time::Duration;

const LIMIT: usize = 64;

struct Other;

impl Service for Other {
    const NAME: &'static str = "demo.Other";

    async fn call(&self, rpc: Rpc) {
        rpc.unary(|_: Request<HelloRequest>| async {
            Ok::<_, Status>(Response::new(HelloReply::new()))
        })
        .await;
    }
}

struct Slow;

impl pbrs_grpc::Greeter for Slow {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        request.cancelled().await;
        Err(Status::cancelled())
    }
}

async fn client(
    serve: impl Future<Output = Result<(), Status>> + Send + 'static,
    io: tokio::io::DuplexStream,
) -> Channel {
    tokio::spawn(serve);
    Channel::from_io_with(io, "localhost", ChannelConfig::new())
        .await
        .expect("connect")
}

async fn on_router(router: Router) -> Channel {
    let (near, far) = tokio::io::duplex(1 << 16);
    client(router.serve_connection(far), near).await
}

/// How serving `router` fails, without accepting anything.
async fn refusal(router: Router) -> Status {
    let (_near, far) = tokio::io::duplex(1 << 16);
    router.serve_connection(far).await.expect_err("refused")
}

async fn other(channel: &Channel, name: &str) -> Result<(), Status> {
    channel
        .unary::<HelloRequest, HelloReply>("/demo.Other/Call", Request::new(req(name)))
        .await
        .map(drop)
}

#[tokio::test]
async fn a_message_limit_applies_to_its_service_only() {
    let limited = GreeterServer::new(Echo).max_decoding_message_size(LIMIT);
    let routers = [
        Router::new()
            .add_service(limited.clone())
            .add_service(Other),
        Router::new()
            .add_service(ServiceExt::intercept(limited.clone(), |_: &mut Rpc| Ok(())))
            .add_service(Other),
        Router::new()
            .add_service(Server::new(limited.clone()))
            .add_service(Other),
    ];
    for router in routers {
        let channel = on_router(router).await;
        let long = "x".repeat(LIMIT + 1);
        let greeter = GreeterClient::new(channel.clone());
        greeter.say_hello(req("short").into()).await.expect("fits");
        let error = greeter
            .say_hello(req(&long).into())
            .await
            .expect_err("too long");
        assert_eq!(error.code(), Code::ResourceExhausted);
        other(&channel, &long).await.expect("not limited");
    }
    // A tuple routes without a table and keeps the limit as well.
    let (near, far) = tokio::io::duplex(1 << 16);
    let channel = client(Server::new((limited, Other)).serve_connection(far), near).await;
    let long = "x".repeat(LIMIT + 1);
    let error = GreeterClient::new(channel.clone())
        .say_hello(req(&long).into())
        .await
        .expect_err("too long");
    assert_eq!(error.code(), Code::ResourceExhausted);
    other(&channel, &long).await.expect("not limited");
}

#[tokio::test]
async fn timeout_and_rpc_cap_apply_to_their_service_only() {
    let slow = GreeterServer::new(Slow)
        .timeout(Duration::from_millis(50))
        .max_concurrent_rpcs(1);
    let channel = on_router(Router::new().add_service(slow).add_service(Other)).await;
    let greeter = GreeterClient::new(channel.clone());
    let error = greeter
        .say_hello(req("a").into())
        .await
        .expect_err("times out");
    assert_eq!(error.code(), Code::DeadlineExceeded);

    let capped = GreeterServer::new(Slow).max_concurrent_rpcs(1);
    let channel = on_router(Router::new().add_service(capped).add_service(Other)).await;
    let greeter = GreeterClient::new(channel.clone());
    let calls = futures_util::future::select(
        Box::pin(greeter.say_hello(req("a").into())),
        Box::pin(greeter.say_hello(req("b").into())),
    );
    let (first, _pending) = calls.await.factor_first();
    assert_eq!(
        first.expect_err("over the cap").code(),
        Code::ResourceExhausted
    );
    other(&channel, "c").await.expect("not capped");
}

#[tokio::test]
async fn serving_refuses_connection_settings_of_one_service() {
    let greeter = GreeterServer::new(Echo)
        .tcp_nodelay(false)
        .keep_alive_interval(Duration::from_secs(9));
    let error = refusal(Router::new().add_service(greeter.clone())).await;
    assert_eq!(error.code(), Code::FailedPrecondition);
    for part in ["helloworld.Greeter", "tcp_nodelay", "keep_alive_interval"] {
        assert!(error.message().contains(part), "{error}");
    }
    // Every wrapper reports them too.
    let traced = greeter.clone().trace_fn(|_: &Rpc| tracing::Span::none());
    refusal(Router::new().add_service(traced)).await;
    refusal(Router::new().add_service(Server::new(greeter.clone()))).await;

    let (_near, far) = tokio::io::duplex(1 << 16);
    let tuple = Server::new((greeter.clone(), Other)).serve_connection(far);
    assert_eq!(
        tuple.await.expect_err("refused").code(),
        Code::FailedPrecondition
    );

    // The same values on the router leave nothing to ignore, in any order.
    let shared = ServerConfig::new()
        .tcp_nodelay(false)
        .keep_alive_interval(Duration::from_secs(9));
    let channel = on_router(Router::new().add_service(greeter).config(shared)).await;
    GreeterClient::new(channel)
        .say_hello(req("a").into())
        .await
        .expect("served");
}

#[tokio::test]
async fn serving_refuses_an_executor_or_budget_of_one_service() {
    let budget = Server::new(GreeterServer::new(Echo)).byte_budget(1 << 20);
    let error = refusal(Router::new().add_service(budget)).await;
    assert!(error.message().contains("byte_budget"), "{error}");
    let nested = Server::new(Server::new(GreeterServer::new(Echo)).byte_budget(1 << 20));
    let (_near, far) = tokio::io::duplex(1 << 16);
    let error = nested.serve_connection(far).await.expect_err("refused");
    assert!(error.message().contains("byte_budget"), "{error}");
}

#[tokio::test]
async fn a_tuple_member_cannot_cap_its_rpcs() {
    let capped = GreeterServer::new(Echo).max_concurrent_rpcs(1);
    let (_near, far) = tokio::io::duplex(1 << 16);
    let error = Server::new((capped, Other))
        .serve_connection(far)
        .await
        .expect_err("refused");
    assert_eq!(error.code(), Code::FailedPrecondition);
    assert!(error.message().contains("Router"), "{error}");
}

#[test]
fn a_server_keeps_every_setting_of_its_service() {
    let greeter = GreeterServer::new(Echo)
        .max_concurrent_streams(7)
        .timeout(Duration::from_secs(3))
        .max_send_buffer_size(1 << 17);
    let server = Server::new(greeter.clone());
    assert_eq!(server.server_config().concurrent_streams(), 7);
    assert_eq!(server.rpc_timeout(), Some(Duration::from_secs(3)));
    assert_eq!(server.send_buffer_size(), 1 << 17);

    let outer = server.max_concurrent_streams(9);
    assert_eq!(outer.server_config().concurrent_streams(), 9);
    // A router built from a server takes over its transport. Later settings
    // on the router replace it.
    let router = Server::new(greeter).into_router();
    assert_eq!(router.server_config().concurrent_streams(), 7);
    let router = router.max_concurrent_streams(11);
    assert_eq!(router.server_config().concurrent_streams(), 11);
}

#[tokio::test]
async fn a_router_from_a_server_can_change_the_transport() {
    let router = Server::new(GreeterServer::new(Echo).tcp_nodelay(false))
        .add_service(Other)
        .tcp_nodelay(true);
    let channel = on_router(router).await;
    other(&channel, "a").await.expect("served");
}
