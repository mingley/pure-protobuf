//! TLS and mTLS over loopback, including the cases that must fail.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    unreachable_pub,
    missing_docs,
    reason = "integration tests"
)]

mod common;

use common::{Echo, ServerGuard, greeter_client, name_of, req, until_ok};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::{
    Channel, ChannelConfig, ClientTls, Code, Identity, Outgoing, Request, Response, Rpc, ServerTls,
    Status, Streaming,
};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

const CA: &str = include_str!("tls_data/ca.crt");
const SERVER_CERT: &str = include_str!("tls_data/server.crt");
const SERVER_KEY: &str = include_str!("tls_data/server.key");
const CLIENT_CERT: &str = include_str!("tls_data/client.crt");
const CLIENT_KEY: &str = include_str!("tls_data/client.key");
const OTHER_CA: &str = include_str!("tls_data/other.crt");

fn server_identity() -> Identity {
    Identity::from_pem(SERVER_CERT, SERVER_KEY).expect("server identity")
}

fn client_identity() -> Identity {
    Identity::from_pem(CLIENT_CERT, CLIENT_KEY).expect("client identity")
}

fn caller_roots(pem: &str) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_pemfile::certs(&mut pem.as_bytes()) {
        roots
            .add(cert.expect("CA certificate"))
            .expect("trust anchor");
    }
    roots
}

fn caller_server_config() -> rustls::ServerConfig {
    let provider = std::sync::Arc::new(rustls_graviola::default_provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        std::sync::Arc::new(caller_roots(CA)),
        provider.clone(),
    )
    .build()
    .expect("client verifier");
    let certs = rustls_pemfile::certs(&mut SERVER_CERT.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .expect("server certificates");
    let key = rustls_pemfile::private_key(&mut SERVER_KEY.as_bytes())
        .expect("server key")
        .expect("private key");
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_client_cert_verifier(verifier)
        .with_single_cert(certs, key)
        .expect("server config");
    config.alpn_protocols = vec![b"h2".to_vec()];
    config
}

fn caller_client_config(ca: &str, identity: bool) -> rustls::ClientConfig {
    let builder = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls_graviola::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("protocol versions")
    .with_root_certificates(caller_roots(ca));
    let mut config = if identity {
        let certs = rustls_pemfile::certs(&mut CLIENT_CERT.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .expect("client certificates");
        let key = rustls_pemfile::private_key(&mut CLIENT_KEY.as_bytes())
            .expect("client key")
            .expect("private key");
        builder
            .with_client_auth_cert(certs, key)
            .expect("client config")
    } else {
        builder.with_no_client_auth()
    };
    config.alpn_protocols = vec![b"h2".to_vec()];
    config
}

#[test]
fn caller_configs_require_h2_and_a_valid_server_name() {
    for protocols in [vec![], vec![b"http/1.1".to_vec()]] {
        let mut server = caller_server_config();
        server.alpn_protocols = protocols.clone();
        let err = ServerTls::from_rustls(std::sync::Arc::new(server))
            .expect_err("server must advertise h2");
        assert_eq!(err.code(), Code::InvalidArgument);
        let mut client = caller_client_config(CA, true);
        client.alpn_protocols = protocols;
        let err = ClientTls::from_rustls("localhost", std::sync::Arc::new(client))
            .expect_err("client must advertise h2");
        assert_eq!(err.code(), Code::InvalidArgument);
    }
    let err = ClientTls::from_rustls(
        "invalid name",
        std::sync::Arc::new(caller_client_config(CA, true)),
    )
    .expect_err("invalid server name");
    assert_eq!(err.code(), Code::InvalidArgument);
}

#[tokio::test]
async fn caller_configs_preserve_required_mtls_on_every_shape() {
    let server = ServerTls::from_rustls(std::sync::Arc::new(caller_server_config()))
        .expect("caller server config");
    let client = ClientTls::from_rustls(
        "localhost",
        std::sync::Arc::new(caller_client_config(CA, true)),
    )
    .expect("caller client config");
    let (addr, _guard) = serve_tls(server).await;
    echo_every_shape(&tls_client(addr, client).await, "caller-owned").await;
}

#[tokio::test]
async fn caller_configs_propagate_wrong_trust_and_name_failures() {
    let (addr, _guard) = serve_tls(ServerTls::new(server_identity()).expect("server")).await;
    for (name, ca) in [("localhost", OTHER_CA), ("elsewhere.example", CA)] {
        let client =
            ClientTls::from_rustls(name, std::sync::Arc::new(caller_client_config(ca, false)))
                .expect("caller client config");
        let err = Channel::connect_tls(addr, client)
            .await
            .expect_err("peer authentication failed");
        assert_eq!(err.code(), Code::Unauthenticated);
    }
}

#[tokio::test]
async fn caller_configs_reject_missing_required_client_identity() {
    let server = ServerTls::from_rustls(std::sync::Arc::new(caller_server_config()))
        .expect("caller server config");
    let (addr, _guard) = serve_tls(server).await;
    let client = ClientTls::from_rustls(
        "localhost",
        std::sync::Arc::new(caller_client_config(CA, false)),
    )
    .expect("anonymous caller client config");
    let err = Channel::connect_tls(addr, client)
        .await
        .expect_err("client authentication required");
    assert_eq!(err.code(), Code::Unauthenticated);
}

async fn bind() -> (SocketAddr, TcpListener) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    (addr, listener)
}

async fn serve_tls(tls: ServerTls) -> (SocketAddr, ServerGuard) {
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    (addr, ServerGuard(handle))
}

async fn tls_client(addr: SocketAddr, tls: ClientTls) -> GreeterClient {
    let mut last = Status::unavailable("connect");
    for _ in 0..80 {
        match GreeterClient::connect_tls(addr, tls.clone()).await {
            Ok(client) => return client,
            Err(e) => {
                last = e;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
    panic!("could not connect to {addr}: {last}");
}

async fn echo_every_shape(client: &GreeterClient, name: &str) {
    let reply = client
        .say_hello(Request::new(req(name)))
        .await
        .expect("unary");
    assert_eq!(name_of(reply.get_ref()), name);

    let mut stream = client
        .server_hello(Request::new(req(name)))
        .await
        .expect("server-stream")
        .into_inner();
    let first = stream
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), name);
    assert!(stream.message().await.expect("end").is_none());

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req(name)).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert_eq!(name_of(reply.get_ref()), name);

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req(name)).await.expect("send");
    tx.close();
    let mut inbound = call.await.expect("bidi").into_inner();
    let first = inbound
        .message()
        .await
        .expect("item")
        .expect("first message");
    assert_eq!(name_of(&first), name);
    assert!(inbound.message().await.expect("end").is_none());
}

async fn gzip_every_shape(client: &GreeterClient) {
    let reply = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert!(reply.compressed(), "unary gzip");
    assert_eq!(reply.encoding(), Some("gzip"), "{:?}", reply.encoding());
    assert_eq!(name_of(reply.get_ref()), "ada");

    let reply = client
        .server_hello(Request::new(req("ada")))
        .await
        .expect("server-stream");
    assert_eq!(reply.encoding(), Some("gzip"), "server-stream encoding");
    let mut stream = reply.into_inner();
    let framed = stream.next_framed().await.expect("frame").expect("message");
    assert!(framed.compressed, "server-stream frames gzip");
    assert_eq!(name_of(&framed.message), "ada");

    let (tx, call) = client.client_hello(Request::new(()));
    assert!(tx.compress(), "client-stream StreamSender must gzip");
    tx.send(req("ada")).await.expect("send");
    tx.close();
    let reply = call.await.expect("client-stream");
    assert!(reply.compressed(), "client-stream reply gzip");
    assert_eq!(reply.encoding(), Some("gzip"));
    assert_eq!(name_of(reply.get_ref()), "ada");

    let (tx, call) = client.stream_hello(Request::new(()));
    assert!(tx.compress(), "bidi StreamSender must gzip");
    let reply = call.await.expect("bidi");
    assert_eq!(reply.encoding(), Some("gzip"), "bidi encoding");
    let mut inbound = reply.into_inner();
    tx.send(req("ada")).await.expect("send");
    let framed = inbound
        .next_framed()
        .await
        .expect("frame")
        .expect("message");
    assert!(framed.compressed, "bidi frames gzip");
    assert_eq!(name_of(&framed.message), "ada");
    tx.close();
    while inbound.message().await.expect("drain").is_some() {}
}

fn interceptor_blocked() -> Status {
    let mut info = pbrs_grpc::pb::ErrorInfo::new();
    info.set_reason("BLOCKED");
    info.set_domain("example.com");
    Status::with_error_details(
        Code::FailedPrecondition,
        "blocked locally",
        [pbrs_grpc::pb::Any::pack(&info).expect("pack")],
    )
    .expect("details")
}

fn assert_interceptor_blocked(err: &Status) {
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    assert_eq!(err.message(), "blocked locally");
    let info = err
        .rpc()
        .expect("google.rpc.Status")
        .details()
        .get(0)
        .expect("one Any")
        .unpack::<pbrs_grpc::pb::ErrorInfo>()
        .expect("ErrorInfo");
    assert_eq!(info.reason().to_str().unwrap_or(""), "BLOCKED");
    assert_eq!(info.domain().to_str().unwrap_or(""), "example.com");
    let unpacked = err
        .error_details()
        .expect("ErrorDetails")
        .error_info
        .expect("ErrorInfo");
    assert_eq!(unpacked.reason().to_str().unwrap_or(""), "BLOCKED");
    assert_eq!(unpacked.domain().to_str().unwrap_or(""), "example.com");
}

async fn assert_blocked_every_shape(client: &GreeterClient) {
    assert_interceptor_blocked(
        &client
            .say_hello(Request::new(req("ada")))
            .await
            .expect_err("unary"),
    );
    match client.server_hello(Request::new(req("ada"))).await {
        Err(err) => assert_interceptor_blocked(&err),
        Ok(resp) => match resp.into_inner().message().await {
            Err(err) => assert_interceptor_blocked(&err),
            Ok(_) => panic!("server-stream interceptor reject must fail"),
        },
    }
    let (tx, call) = client.client_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("client-stream"));
    drop(tx);
    let (tx, call) = client.stream_hello(Request::new(()));
    assert_interceptor_blocked(&call.await.expect_err("bidi"));
    drop(tx);
}

fn echo_named_stream(name: String) -> Response<Streaming<HelloReply>> {
    let (tx, stream) = Streaming::channel(4);
    drop(tokio::spawn(async move {
        for part in name.split(',') {
            if tx.send(common::reply(part.to_string())).await.is_err() {
                break;
            }
        }
    }));
    Response::new(stream)
}

fn echo_bidi(mut inbound: Streaming<HelloRequest>) -> Response<Streaming<HelloReply>> {
    let (tx, stream) = Streaming::channel(4);
    drop(tokio::spawn(async move {
        loop {
            match inbound.message().await {
                Ok(Some(msg)) => {
                    if tx
                        .send(common::reply(common::name_of_request(&msg)))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(None) => break,
                Err(status) => {
                    tx.fail(status).await;
                    break;
                }
            }
        }
    }));
    Response::new(stream)
}

async fn echo_client_stream(
    mut inbound: Streaming<HelloRequest>,
) -> Result<Response<HelloReply>, Status> {
    let mut names = Vec::new();
    while let Some(msg) = inbound.message().await? {
        names.push(common::name_of_request(&msg));
    }
    Ok(Response::new(common::reply(names.join(","))))
}

fn sees_https<T>(request: Request<T>) -> Result<T, Status> {
    if request.scheme() != Some("https") {
        return Err(Status::internal(format!("scheme {:?}", request.scheme())));
    }
    let Some(auth) = request.authority() else {
        return Err(Status::internal("missing authority"));
    };
    if !auth.starts_with("127.0.0.1:") {
        return Err(Status::internal(format!("authority {auth}")));
    }
    if request.local_addr().is_none() {
        return Err(Status::internal("missing local_addr"));
    }
    if request.peer_identity().is_some() {
        return Err(Status::internal("anonymous TLS has no client cert"));
    }
    if request.peer_cred().is_some() {
        return Err(Status::internal("tls has no unix credentials"));
    }
    let want_auth = auth.to_owned();
    let (msg, parts) = request.into_message_and_parts();
    if parts.scheme() != Some("https") || parts.authority() != Some(want_auth.as_str()) {
        return Err(Status::internal("parts dropped tls identity"));
    }
    if parts.peer_identity().is_some() || parts.peer_cred().is_some() {
        return Err(Status::internal("parts invented credentials"));
    }
    Ok(msg)
}

fn sees_mtls<T>(request: Request<T>, want: &[u8]) -> Result<T, Status> {
    match request.peer_identity().and_then(|id| id.leaf()) {
        Some(leaf) if leaf == want => {}
        Some(_) => return Err(Status::internal("wrong leaf")),
        None => return Err(Status::internal("missing peer identity")),
    }
    let (msg, parts) = request.into_message_and_parts();
    match parts.peer_identity().and_then(|id| id.leaf()) {
        Some(leaf) if leaf == want => {}
        _ => return Err(Status::internal("parts dropped peer identity")),
    }
    Ok(msg)
}

/// Such a server sends its session tickets and then holds its SETTINGS until
/// the client acknowledges them.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_with_nagle_does_not_delay_connecting() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    let _guard = ServerGuard(tokio::spawn(async move {
        pbrs_grpc::Server::new(GreeterServer::new(Echo))
            .tcp_nodelay(false)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    }));
    let tls = ClientTls::ca("localhost", CA).expect("client tls");
    let mut waits = Vec::new();
    for _ in 0..9 {
        let begun = std::time::Instant::now();
        let client = GreeterClient::connect_tls(addr, tls.clone()).await;
        waits.push(begun.elapsed());
        drop(client.expect("connect"));
    }
    waits.sort_unstable();
    assert!(waits[4] < Duration::from_millis(25), "waited {waits:?}");
}

#[tokio::test]
async fn unary_over_tls() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, _guard) = serve_tls(tls).await;
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    echo_every_shape(&client, "ada").await;
}

#[tokio::test]
async fn tls_send_compressed_gzips_every_shape() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls"))
        .await
        .send_compressed();
    gzip_every_shape(&client).await;
}

#[tokio::test]
async fn serve_tls_until_shutdown_serves_then_drains() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    drop(listener);
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let served = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .serve_tls_until_shutdown(
                addr,
                async {
                    shutdown_rx.await.ok();
                },
                tls,
            )
            .await
            .ok();
    });
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    echo_every_shape(&client, "ada").await;
    shutdown_tx.send(()).expect("signal");
    tokio::time::timeout(Duration::from_secs(5), served)
        .await
        .expect("tls drain hung")
        .expect("join");
}

#[tokio::test]
async fn tls_requests_use_the_https_scheme() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};

    let seen = Arc::new(AtomicU8::new(0));
    let flag = Arc::clone(&seen);
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut pbrs_grpc::Rpc| {
                if rpc.peer_cred().is_some() {
                    flag.store(7, Ordering::SeqCst);
                    return Ok(());
                }
                let n = match (rpc.scheme(), rpc.local_addr(), rpc.peer_identity()) {
                    (Some("https"), Some(_), None) => 2,
                    (Some("https"), Some(_), Some(_)) => 5,
                    (Some("https"), None, _) => 4,
                    (Some("http"), _, _) => 1,
                    _ => 3,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    echo_every_shape(&client, "ada").await;
    assert_eq!(
        seen.load(Ordering::SeqCst),
        2,
        "TLS RPCs must send :scheme https and expose a TCP local_addr"
    );
}

#[tokio::test]
async fn a_tls_client_interceptor_sees_https_scheme() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|rpc: &mut Rpc| {
                if rpc.metadata().get("x-scheme") != Some("https") {
                    return Err(Status::internal(format!(
                        "x-scheme {:?}",
                        rpc.metadata().get("x-scheme")
                    )));
                }
                Ok(())
            })
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    assert_eq!(client.scheme(), "https");
    assert_eq!(client.channel().scheme(), "https");
    assert_eq!(client.authority(), client.channel().authority());
    assert!(
        client.grpc_user_agent().starts_with("pbrs-grpc/"),
        "{}",
        client.grpc_user_agent()
    );
    let client = client.intercept(|call: &mut Outgoing<'_>| {
        if call.scheme() != "https" {
            return Err(Status::internal(format!("scheme {}", call.scheme())));
        }
        let scheme = call.scheme();
        call.metadata_mut().set("x-scheme", scheme)?;
        Ok(())
    });
    echo_every_shape(&client, "ada").await;
}

#[tokio::test]
async fn tls_client_interceptor_rejects_with_typed_status() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, _guard) = serve_tls(tls).await;
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls"))
        .await
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_blocked_every_shape(&client).await;
}

#[tokio::test]
async fn tls_server_interceptor_rejects_with_typed_status() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    assert_blocked_every_shape(&client).await;
}

#[tokio::test]
async fn mtls_client_interceptor_rejects_with_typed_status() {
    let tls = ServerTls::mtls(server_identity(), CA).expect("mtls server");
    let (addr, _guard) = serve_tls(tls).await;
    let client_tls = ClientTls::ca_mtls("localhost", CA, client_identity()).expect("mtls client");
    let client = tls_client(addr, client_tls)
        .await
        .intercept(|_: &mut Outgoing<'_>| Err(interceptor_blocked()));
    assert_blocked_every_shape(&client).await;
}

#[tokio::test]
async fn mtls_server_interceptor_rejects_with_typed_status() {
    let tls = ServerTls::mtls(server_identity(), CA).expect("mtls server");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(|_rpc: &mut Rpc| Err(interceptor_blocked()))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client_tls = ClientTls::ca_mtls("localhost", CA, client_identity()).expect("mtls client");
    let client = tls_client(addr, client_tls).await;
    assert_blocked_every_shape(&client).await;
}

#[tokio::test]
async fn tls_handlers_see_https_scheme_and_authority() {
    struct SeesHttps;

    impl Greeter for SeesHttps {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            let msg = sees_https(request)?;
            Ok(Response::new(common::reply(common::name_of_request(&msg))))
        }

        async fn client_hello(
            &self,
            request: Request<Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            echo_client_stream(sees_https(request)?).await
        }

        async fn server_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<Streaming<HelloReply>>, Status> {
            let msg = sees_https(request)?;
            Ok(echo_named_stream(common::name_of_request(&msg)))
        }

        async fn stream_hello(
            &self,
            request: Request<Streaming<HelloRequest>>,
        ) -> Result<Response<Streaming<HelloReply>>, Status> {
            Ok(echo_bidi(sees_https(request)?))
        }
    }

    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(SeesHttps)
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    echo_every_shape(&client, "ada").await;
}

#[tokio::test]
async fn mtls_exposes_the_client_certificate() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};

    struct SeesPeerCert {
        want: Vec<u8>,
    }

    impl Greeter for SeesPeerCert {
        async fn say_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            let msg = sees_mtls(request, &self.want)?;
            Ok(Response::new(common::reply(common::name_of_request(&msg))))
        }

        async fn client_hello(
            &self,
            request: Request<Streaming<HelloRequest>>,
        ) -> Result<Response<HelloReply>, Status> {
            echo_client_stream(sees_mtls(request, &self.want)?).await
        }

        async fn server_hello(
            &self,
            request: Request<HelloRequest>,
        ) -> Result<Response<Streaming<HelloReply>>, Status> {
            let msg = sees_mtls(request, &self.want)?;
            Ok(echo_named_stream(common::name_of_request(&msg)))
        }

        async fn stream_hello(
            &self,
            request: Request<Streaming<HelloRequest>>,
        ) -> Result<Response<Streaming<HelloReply>>, Status> {
            Ok(echo_bidi(sees_mtls(request, &self.want)?))
        }
    }

    let want = client_identity()
        .certificates()
        .next()
        .expect("leaf")
        .to_vec();
    let seen = Arc::new(AtomicU8::new(0));
    let flag = Arc::clone(&seen);
    let intercept_want = want.clone();
    let tls = ServerTls::mtls(server_identity(), CA).expect("mtls server");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(SeesPeerCert { want })
            .intercept(move |rpc: &mut Rpc| {
                let n = match rpc.peer_identity().and_then(|id| id.leaf()) {
                    Some(leaf) if leaf == intercept_want.as_slice() => 1,
                    Some(_) => 2,
                    None => 3,
                };
                flag.store(n, Ordering::SeqCst);
                Ok(())
            })
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client_tls = ClientTls::ca_mtls("localhost", CA, client_identity()).expect("mtls client");
    let client = tls_client(addr, client_tls).await;
    echo_every_shape(&client, "grace").await;
    assert_eq!(
        seen.load(Ordering::SeqCst),
        1,
        "mTLS RPCs must expose the client certificate on Rpc"
    );
}

#[tokio::test]
async fn optional_mtls_allows_anonymous_and_records_verified_client_certificate() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let anonymous_seen = Arc::new(AtomicUsize::new(0));
    let identified_seen = Arc::new(AtomicUsize::new(0));
    let wrong_seen = Arc::new(AtomicUsize::new(0));
    let record_anonymous = Arc::clone(&anonymous_seen);
    let record_identified = Arc::clone(&identified_seen);
    let record_wrong = Arc::clone(&wrong_seen);
    let want = Arc::new(
        client_identity()
            .certificates()
            .next()
            .expect("leaf")
            .to_vec(),
    );
    let record_want = Arc::clone(&want);
    let tls = ServerTls::optional_mtls(server_identity(), CA).expect("optional mtls server");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .intercept(move |rpc: &mut Rpc| {
                match rpc.peer_identity().and_then(|id| id.leaf()) {
                    None => {
                        record_anonymous.fetch_add(1, Ordering::SeqCst);
                    }
                    Some(leaf) if leaf == record_want.as_slice() => {
                        record_identified.fetch_add(1, Ordering::SeqCst);
                    }
                    Some(_) => {
                        record_wrong.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Ok(())
            })
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);

    let anonymous = tls_client(
        addr,
        ClientTls::ca("localhost", CA).expect("anonymous client"),
    )
    .await;
    echo_every_shape(&anonymous, "anon").await;

    let identified = tls_client(
        addr,
        ClientTls::ca_mtls("localhost", CA, client_identity()).expect("identified client"),
    )
    .await;
    echo_every_shape(&identified, "identified").await;

    assert_eq!(
        anonymous_seen.load(Ordering::SeqCst),
        4,
        "anonymous optional-mTLS calls must have no peer identity"
    );
    assert_eq!(
        identified_seen.load(Ordering::SeqCst),
        4,
        "identified optional-mTLS calls must expose the verified leaf"
    );
    assert_eq!(wrong_seen.load(Ordering::SeqCst), 0, "wrong leaf");
}

#[tokio::test]
async fn key_log_file_opt_in_still_serves_tls() {
    let tls = ServerTls::new(server_identity())
        .expect("server tls")
        .key_log_file();
    let (addr, _guard) = serve_tls(tls).await;
    let client = tls_client(
        addr,
        ClientTls::ca("localhost", CA)
            .expect("client tls")
            .key_log_file(),
    )
    .await;
    echo_every_shape(&client, "keylog").await;
}

#[tokio::test]
async fn wrong_ca_is_unauthenticated() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, _guard) = serve_tls(tls).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let Err(err) = Channel::connect_tls(
        addr,
        ClientTls::ca("localhost", OTHER_CA).expect("wrong ca"),
    )
    .await
    else {
        panic!("wrong CA was accepted");
    };
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn h2c_client_cannot_speak_tls() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, _guard) = serve_tls(tls).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    // h2's handshake future returns after writing the preface. The kernel
    // then waits for the peer's SETTINGS, so a TLS server (which never
    // sends them) fails the dial at connect_timeout rather than looking
    // connected.
    let err = match Channel::connect_with(
        addr,
        ChannelConfig::new().connect_timeout(Duration::from_millis(80)),
    )
    .await
    {
        Ok(channel) => GreeterClient::new(channel)
            .say_hello(Request::new(req("x")))
            .await
            .expect_err("h2c RPC succeeded against a TLS server"),
        Err(e) => e,
    };
    assert!(
        matches!(
            err.code(),
            Code::Unavailable | Code::Unauthenticated | Code::Internal
        ),
        "{err}"
    );
}

#[tokio::test]
async fn mtls_requires_a_client_certificate() {
    let tls = ServerTls::mtls(server_identity(), CA).expect("mtls server");
    let (addr, _guard) = serve_tls(tls).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let Err(err) = Channel::connect_tls(
        addr,
        ClientTls::ca("localhost", CA).expect("no client cert"),
    )
    .await
    else {
        panic!("missing client cert was accepted");
    };
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn mtls_unary() {
    let tls = ServerTls::mtls(server_identity(), CA).expect("mtls server");
    let (addr, _guard) = serve_tls(tls).await;
    let client_tls = ClientTls::ca_mtls("localhost", CA, client_identity()).expect("mtls client");
    let client = tls_client(addr, client_tls).await;
    echo_every_shape(&client, "grace").await;
}

#[tokio::test]
async fn mtls_send_compressed_gzips_every_shape() {
    let tls = ServerTls::mtls(server_identity(), CA).expect("mtls server");
    let (addr, listener) = bind().await;
    let handle = tokio::spawn(async move {
        GreeterServer::new(Echo)
            .send_compressed()
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    });
    let _guard = ServerGuard(handle);
    let client_tls = ClientTls::ca_mtls("localhost", CA, client_identity()).expect("mtls client");
    let client = tls_client(addr, client_tls).await.send_compressed();
    gzip_every_shape(&client).await;
}

#[tokio::test]
async fn h2c_keepalive_still_serves() {
    let (addr, _guard) = {
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let handle = tokio::spawn(async move {
            GreeterServer::new(Echo)
                .config(
                    pbrs_grpc::ServerConfig::new().keep_alive_interval(Duration::from_millis(50)),
                )
                .serve_listener(listener)
                .await
                .ok();
        });
        (addr, ServerGuard(handle))
    };
    let mut last = Status::unavailable("connect");
    let client = {
        let mut c = None;
        for _ in 0..80 {
            match Channel::connect_with(
                addr,
                ChannelConfig::new().keep_alive_interval(Duration::from_millis(50)),
            )
            .await
            {
                Ok(channel) => {
                    c = Some(GreeterClient::new(channel));
                    break;
                }
                Err(e) => {
                    last = e;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
        c.unwrap_or_else(|| panic!("connect: {last}"))
    };
    tokio::time::sleep(Duration::from_millis(120)).await;
    echo_every_shape(&client, "ping").await;
}

#[tokio::test]
async fn cleartext_still_works() {
    let (addr, _guard) = common::spawn_greeter_server(pbrs_grpc::ServerConfig::default()).await;
    let client = greeter_client(addr).await;
    echo_every_shape(&client, "h2c").await;
}

async fn serve_tls_at(addr: SocketAddr, tls: ServerTls) -> ServerGuard {
    let mut last = None;
    for _ in 0..100 {
        match TcpListener::bind(addr).await {
            Ok(listener) => {
                let handle = tokio::spawn(async move {
                    GreeterServer::new(Echo)
                        .serve_tls_with_shutdown(listener, std::future::pending(), tls)
                        .await
                        .ok();
                });
                return ServerGuard(handle);
            }
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    panic!("rebind {addr}: {last:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dead_tls_channel_redials() {
    let tls = ServerTls::new(server_identity()).expect("server tls");
    let (addr, guard) = serve_tls(tls).await;
    let client = tls_client(addr, ClientTls::ca("localhost", CA).expect("client tls")).await;
    echo_every_shape(&client, "before").await;

    drop(guard);
    let _guard = serve_tls_at(addr, ServerTls::new(server_identity()).expect("server tls")).await;

    // The first attempt can still land on the dying connection (`ready`
    // succeeded, then GOAWAY). Unary and server-streaming retry that redial
    // after request bytes; client-streaming and bidi retry before HEADERS.
    // Further attempts cover a rebound listener that is not yet accepting.
    let streamed = until_ok("tls client-stream after", || {
        let (tx, call) = client.client_hello(Request::new(()));
        async move {
            tx.send(req("after")).await?;
            tx.close();
            call.await
        }
    })
    .await;
    assert_eq!(name_of(streamed.get_ref()), "after");
    let bidi = until_ok("tls bidi after", || {
        let (tx, call) = client.stream_hello(Request::new(()));
        async move {
            tx.send(req("after")).await?;
            tx.close();
            call.await
        }
    })
    .await;
    let mut inbound = bidi.into_inner();
    let first = inbound
        .message()
        .await
        .expect("bidi item")
        .expect("bidi first");
    assert_eq!(name_of(&first), "after");
    let after = until_ok("tls unary after", || {
        client.say_hello(Request::new(req("after")))
    })
    .await;
    assert_eq!(name_of(after.get_ref()), "after");
    echo_every_shape(&client, "after").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replacing_tls_policy_requires_fresh_client_identity() {
    let (addr, old_server) =
        serve_tls(ServerTls::new(server_identity()).expect("ordinary TLS server")).await;
    let old_client = tls_client(
        addr,
        ClientTls::ca("localhost", CA).expect("ordinary TLS client"),
    )
    .await;
    let before = old_client
        .say_hello(Request::new(req("before")))
        .await
        .expect("ordinary TLS RPC");
    assert_eq!(name_of(before.get_ref()), "before");

    drop(old_server);
    // ServerGuard::drop aborts the serve task asynchronously: until the abort
    // is processed, the old pooled connection still answers RPCs. Drain it
    // first so no post-replacement RPC can succeed on the dying server.
    for _ in 0..200 {
        match tokio::time::timeout(
            Duration::from_secs(1),
            old_client.say_hello(Request::new(req("drain"))),
        )
        .await
        {
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }
    let _new_server = serve_tls_at(
        addr,
        ServerTls::mtls(server_identity(), CA).expect("replacement mTLS server"),
    )
    .await;

    let mut observed = Vec::new();
    for _ in 0..4 {
        let outcome = tokio::time::timeout(
            Duration::from_secs(3),
            old_client.say_hello(Request::new(req("after"))),
        )
        .await
        .expect("old channel redial must have a bounded outcome");
        match outcome {
            Ok(_) => panic!("old TLS channel bypassed the new client-certificate requirement"),
            Err(status) => {
                assert!(
                    matches!(status.code(), Code::Unauthenticated | Code::Unavailable),
                    "unexpected old-channel outcome: {status}"
                );
                observed.push(status.code());
                if status.code() == Code::Unauthenticated {
                    break;
                }
            }
        }
    }
    assert!(
        observed.contains(&Code::Unauthenticated),
        "old TLS channel never observed the new mTLS policy: {observed:?}"
    );

    let fresh_client = tls_client(
        addr,
        ClientTls::ca_mtls("localhost", CA, client_identity()).expect("fresh mTLS identity"),
    )
    .await;
    echo_every_shape(&fresh_client, "after").await;
}

#[tokio::test]
async fn native_tls_unary_round_trips_large_shared_payloads() {
    use pbrs_grpc::{
        InteropTestService, Payload, Router, SimpleRequest, TestServiceClient, TestServiceServer,
    };

    let (addr, listener) = bind().await;
    let server_tls = ServerTls::new(server_identity()).unwrap();
    let _guard = ServerGuard(tokio::spawn(async move {
        Router::new()
            .add_service(TestServiceServer::new(InteropTestService))
            .serve_tls_with_shutdown(listener, std::future::pending(), server_tls)
            .await
            .unwrap();
    }));
    let tls = ClientTls::ca("localhost", CA.as_bytes()).unwrap();
    let channel = Channel::connect_tls(addr, tls).await.unwrap();
    let client = TestServiceClient::new(channel);
    let mut request = SimpleRequest::new();
    let mut payload = Payload::new();
    payload.set_body(bytes::Bytes::from(vec![0x4a; 271_828]));
    request.set_payload(payload);
    request.set_response_size(314_159);

    let response = tokio::time::timeout(
        Duration::from_secs(5),
        client.unary_call(Request::new(request)),
    )
    .await
    .unwrap()
    .unwrap()
    .into_inner();
    assert_eq!(response.payload().body().len(), 314_159);
    assert!(response.payload().body().iter().all(|&byte| byte == 0));
}

/// TLS settings of an endpoint apply to the stream of its connector.
#[tokio::test]
async fn a_connector_gets_tls_from_its_endpoint() {
    use pbrs_grpc::Endpoint;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpStream;

    let (addr, _guard) = serve_tls(ServerTls::new(server_identity()).expect("server tls")).await;
    let handshakes = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&handshakes);
    let endpoint = |ca| {
        let seen = Arc::clone(&seen);
        let tls = ClientTls::ca("localhost", ca)
            .expect("client tls")
            .observe_handshakes(move |_| {
                seen.fetch_add(1, Ordering::Relaxed);
            });
        Endpoint::from_static("https://greeter.internal")
            .and_then(|endpoint| endpoint.tls_config(tls))
            .expect("endpoint")
    };
    let trusted = endpoint(CA);
    let channels = [
        trusted
            .connect_with_connector(|_| async move { Ok(TcpStream::connect(addr).await?) })
            .await,
        trusted
            .connect_with_redial(move |_| TcpStream::connect(addr))
            .await,
        trusted.connect_with_connector_lazy(move |_| TcpStream::connect(addr)),
    ];
    for channel in channels {
        let channel = channel.expect("connect");
        assert_eq!(channel.scheme(), "https");
        echo_every_shape(&GreeterClient::new(channel), "ada").await;
    }
    assert_eq!(handshakes.load(Ordering::Relaxed), 3);

    let error = endpoint(OTHER_CA)
        .connect_with_redial(move |_| TcpStream::connect(addr))
        .await
        .err()
        .map(|status| status.code());
    assert_eq!(error, Some(Code::Unauthenticated));
    assert_eq!(handshakes.load(Ordering::Relaxed), 4);
}
