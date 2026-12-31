//! Per-call credentials over real TLS and plaintext connections.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use pbrs_grpc::{
    AccessToken, BearerCredentials, CallContext, CallCredentials, Channel, ClientTls, Code,
    CredentialsFuture, Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest, Identity,
    Metadata, Request, Response, Router, Rpc, ServerTls, Status, Streaming,
};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
#[allow(clippy::disallowed_types, reason = "never held across an await")]
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;

const CA: &str = include_str!("tls_data/ca.crt");
const CERT: &str = include_str!("tls_data/server.crt");
const KEY: &str = include_str!("tls_data/server.key");

struct Hello;

impl Greeter for Hello {
    async fn say_hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Ok(Response::new(HelloReply::new()))
    }

    async fn server_hello(
        &self,
        _: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        Ok(Response::new(Streaming::channel(1).1))
    }

    async fn client_hello(
        &self,
        mut request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        while request.get_mut().message().await?.is_some() {}
        Ok(Response::new(HelloReply::new()))
    }

    async fn stream_hello(
        &self,
        _: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        Ok(Response::new(Streaming::channel(1).1))
    }
}

#[allow(clippy::disallowed_types, reason = "never held across an await")]
type Seen = Arc<Mutex<Vec<String>>>;

/// Records the authorization header of every call.
async fn serve(tls: bool) -> (SocketAddr, Seen) {
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let router = Router::new()
        .add_service(GreeterServer::new(Hello))
        .intercept(move |rpc: &mut Rpc| {
            let value = rpc.metadata().get("authorization").unwrap_or("none");
            log.lock().unwrap().push(value.to_owned());
            Ok(())
        });
    tokio::spawn(async move {
        if tls {
            let tls =
                ServerTls::new(Identity::from_pem(CERT, KEY).expect("identity")).expect("tls");
            router
                .serve_tls_with_shutdown(listener, std::future::pending(), tls)
                .await
        } else {
            router.serve_listener(listener).await
        }
    });
    (address, seen)
}

async fn secure(address: SocketAddr) -> Channel {
    let tls = ClientTls::ca("localhost", CA).expect("tls");
    Channel::connect_tls(address.to_string(), tls)
        .await
        .expect("connect")
}

#[tokio::test]
async fn every_call_shape_sends_the_token() {
    let (address, seen) = serve(true).await;
    let fetches = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&fetches);
    let credentials = BearerCredentials::refreshing(move || {
        count.fetch_add(1, Ordering::SeqCst);
        async { Ok(AccessToken::new("secret").expires_in(Duration::from_secs(3600))) }
    });
    let channel = secure(address).await.call_credentials(credentials);
    let client = GreeterClient::new(channel);
    client
        .say_hello(Request::new(HelloRequest::new()))
        .await
        .expect("unary");
    client
        .server_hello(Request::new(HelloRequest::new()))
        .await
        .expect("server streaming");
    let (sender, call) = client.client_hello(Request::new(()));
    drop(sender);
    call.await.expect("client streaming");
    let (sender, call) = client.stream_hello(Request::new(()));
    drop(sender);
    call.await.expect("bidi");
    assert_eq!(*seen.lock().unwrap(), ["Bearer secret"; 4]);
    assert_eq!(fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_token_never_leaves_without_tls() {
    let (address, seen) = serve(false).await;
    let channel = Channel::connect(address.to_string())
        .await
        .expect("connect");
    let client = GreeterClient::new(channel.call_credentials(BearerCredentials::fixed("secret")));
    let status = client
        .say_hello(Request::new(HelloRequest::new()))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);
    assert!(!format!("{status:?}").contains("secret"));
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_slow_or_failing_source_ends_the_call() {
    let (address, seen) = serve(true).await;
    let channel = secure(address).await;
    let stuck = BearerCredentials::refreshing(std::future::pending::<Result<AccessToken, Status>>);
    let client = GreeterClient::new(channel.clone().call_credentials(stuck));
    let mut request = Request::new(HelloRequest::new());
    request.set_timeout(Duration::from_millis(50));
    let status = client.say_hello(request).await.unwrap_err();
    assert_eq!(status.code(), Code::DeadlineExceeded);

    let call = client.say_hello(Request::new(HelloRequest::new()));
    let handle = call.handle();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        handle.cancel();
    });
    assert_eq!(call.await.unwrap_err().code(), Code::Cancelled);

    // NOT_FOUND from a token server must not read as the peer's answer.
    let missing =
        BearerCredentials::refreshing(|| async { Err(Status::not_found("no such account")) });
    let client = GreeterClient::new(channel.call_credentials(missing));
    let status = client
        .say_hello(Request::new(HelloRequest::new()))
        .await
        .unwrap_err();
    assert_eq!(status.code(), Code::Internal);
    assert!(seen.lock().unwrap().is_empty());
}

struct PerCall;

impl CallCredentials for PerCall {
    fn metadata<'a>(&'a self, call: &'a CallContext<'a>) -> CredentialsFuture<'a> {
        Box::pin(async move {
            let mut metadata = Metadata::new();
            metadata.set("authorization", call.service_url())?;
            Ok(metadata)
        })
    }

    fn requires_transport_security(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn custom_credentials_see_the_call_and_replace_metadata() {
    let (address, seen) = serve(false).await;
    let channel = Channel::connect(address.to_string())
        .await
        .expect("connect");
    let client = GreeterClient::new(channel.call_credentials(PerCall));
    let mut request = Request::new(HelloRequest::new());
    request
        .metadata_mut()
        .set("authorization", "from the caller")
        .expect("metadata");
    client.say_hello(request).await.expect("call");
    assert_eq!(
        *seen.lock().unwrap(),
        [format!("https://{address}/helloworld.Greeter")]
    );
}
