//! Logical request origins retain the dial target and transport identity.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "bounded raw HTTP/2 integration fixtures and assertions"
)]

use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Uri};
use pbrs_grpc::{
    Channel, ChannelConfig, Code, Endpoint, HelloReply, HelloRequest, Request, Status,
};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

const PATH: &str = "/origin.Test/Call";
const BOUND: Duration = Duration::from_secs(5);

trait PeerIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> PeerIo for T {}

struct Peer {
    addr: SocketAddr,
    received: mpsc::UnboundedReceiver<(Uri, HeaderMap)>,
    server_name: oneshot::Receiver<Option<String>>,
    task: Option<JoinHandle<()>>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

impl Peer {
    async fn start(tls: Option<Arc<rustls::ServerConfig>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (sent, received) = mpsc::unbounded_channel();
        let (name_tx, server_name) = oneshot::channel();
        let task = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let (io, name): (Box<dyn PeerIo>, _) = match tls {
                Some(config) => {
                    let io = tokio_rustls::TlsAcceptor::from(config)
                        .accept(tcp)
                        .await
                        .unwrap();
                    let name = io.get_ref().1.server_name().map(str::to_owned);
                    (Box::new(io), name)
                }
                None => (Box::new(tcp), None),
            };
            name_tx.send(name).unwrap();
            let mut connection = h2::server::handshake(io).await.unwrap();
            let mut replies = JoinSet::new();
            while let Some(Ok((request, mut respond))) = connection.accept().await {
                let (head, mut body) = request.into_parts();
                let variant = head.headers.get("x-test-reply").cloned();
                sent.send((head.uri, head.headers)).unwrap();
                replies.spawn(async move {
                    while let Some(chunk) = body.data().await {
                        let chunk = chunk.unwrap();
                        body.flow_control().release_capacity(chunk.len()).unwrap();
                    }
                    let variant = variant.as_ref().and_then(|v| v.to_str().ok());
                    let (response, trailers) = peer_reply(variant);
                    let end = !response.status().is_success();
                    let mut stream = respond.send_response(response, end).unwrap();
                    if end {
                        return;
                    }
                    if variant == Some("open") {
                        std::future::poll_fn(|cx| stream.poll_reset(cx))
                            .await
                            .unwrap();
                        return;
                    }
                    stream
                        .send_data(Bytes::from_static(&[0, 0, 0, 0, 0]), false)
                        .unwrap();
                    stream.send_trailers(trailers).unwrap();
                });
            }
            while let Some(reply) = replies.join_next().await {
                reply.unwrap();
            }
        });
        Self {
            addr,
            received,
            server_name,
            task: Some(task),
        }
    }

    fn endpoint(&self) -> Endpoint {
        Endpoint::from_shared(format!("http://{}/dial-path?ignored=1", self.addr)).unwrap()
    }

    async fn assert_requests(&mut self, scheme: &str, authority: &str, count: usize) {
        for _ in 0..count {
            let (uri, _) = tokio::time::timeout(BOUND, self.received.recv())
                .await
                .expect("request reached independent h2 peer")
                .expect("peer observation channel");
            assert_eq!(uri.scheme_str(), Some(scheme));
            assert_eq!(uri.authority().map(|a| a.as_str()), Some(authority));
            assert_eq!(uri.path_and_query().map(|p| p.as_str()), Some(PATH));
        }
    }

    async fn stop(mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
            if let Err(error) = task.await {
                assert!(error.is_cancelled(), "peer task failed: {error}");
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Connect {
    Eager,
    Lazy,
    Custom,
}

async fn connect(endpoint: &Endpoint, mode: Connect) -> Channel {
    match mode {
        Connect::Eager => endpoint.connect().await.unwrap(),
        Connect::Lazy => endpoint.connect_lazy().unwrap(),
        Connect::Custom => {
            let expected = endpoint.uri().clone();
            endpoint
                .connect_with_connector(move |target| async move {
                    assert_eq!(target, expected, "connector sees dial URI, not origin");
                    TcpStream::connect(target.authority().unwrap().as_str())
                        .await
                        .map_err(|e| Status::unavailable(e.to_string()))
                })
                .await
                .unwrap()
        }
    }
}

async fn all_native_shapes(channel: &Channel) {
    tokio::time::timeout(BOUND, native_shapes(channel))
        .await
        .expect("all four native call shapes complete");
}

async fn native_shapes(channel: &Channel) {
    channel
        .unary::<HelloRequest, HelloReply>(PATH, Request::new(HelloRequest::new()))
        .await
        .unwrap();
    let mut stream = channel
        .server_streaming::<HelloRequest, HelloReply>(PATH, Request::new(HelloRequest::new()))
        .await
        .unwrap()
        .into_inner();
    assert!(stream.message().await.unwrap().is_some());
    assert!(stream.message().await.unwrap().is_none());
    let (sender, call) =
        channel.client_streaming::<HelloRequest, HelloReply>(PATH, Request::new(()));
    sender.send(HelloRequest::new()).await.unwrap();
    sender.close();
    call.await.unwrap();
    let (sender, call) = channel.bidi::<HelloRequest, HelloReply>(PATH, Request::new(()));
    sender.send(HelloRequest::new()).await.unwrap();
    sender.close();
    let mut stream = call.await.unwrap().into_inner();
    assert!(stream.message().await.unwrap().is_some());
    assert!(stream.message().await.unwrap().is_none());
}

fn require_plain_transport(call: &mut pbrs_grpc::Outgoing<'_>) -> Result<(), Status> {
    assert_eq!(call.scheme(), "http", "logical origin does not assert TLS");
    Ok(())
}

#[tokio::test]
async fn origins_preserve_method_paths_for_all_shapes_and_connection_modes() {
    // The same path and authority exercise cached standard headers around
    // custom-scheme requests on this single-thread runtime.
    for scheme in ["http", "custom", "https", "other", "http"] {
        for mode in [Connect::Eager, Connect::Lazy, Connect::Custom] {
            let mut peer = Peer::start(None).await;
            let endpoint = peer.endpoint().origin(
                format!("{scheme}://virtual.example:7443/ignored-origin?ignored=2")
                    .parse()
                    .unwrap(),
            );
            assert_eq!(
                endpoint.uri().authority().unwrap().as_str(),
                peer.addr.to_string()
            );
            let channel = connect(&endpoint, mode)
                .await
                .intercept(require_plain_transport);
            assert_eq!(channel.scheme(), "http");
            assert_eq!(channel.request_scheme().unwrap(), scheme);
            assert_eq!(channel.authority(), "virtual.example:7443");
            all_native_shapes(&channel).await;
            peer.assert_requests(scheme, "virtual.example:7443", 4)
                .await;
            drop(channel);
            peer.stop().await;
        }
    }
}

#[tokio::test]
async fn warm_stock_posts_keep_method_authority_and_metadata_separate() {
    let mut peer = Peer::start(None).await;
    let channel = peer
        .endpoint()
        .origin(Uri::from_static("http://virtual.example:7443"))
        .connect()
        .await
        .unwrap();
    let other = channel.clone().origin("another.example:7443").unwrap();

    // Reuse one HPACK connection across stock hits and misses. The raw h2
    // peer sees each method, authority and set of fields after decoding.
    tokio::time::timeout(BOUND, async {
        for (client, path, extra) in [
            (&channel, PATH, false),
            (&channel, PATH, false),
            (&other, PATH, false),
            (&channel, "/origin.Test/Else", false),
            (&channel, "/origin.Test/Call?view=other", false),
            (&channel, PATH, true),
            (&channel, PATH, false),
        ] {
            let mut request = Request::new(HelloRequest::new());
            if extra {
                request
                    .metadata_mut()
                    .insert("x-extra", "only-here")
                    .unwrap();
            }
            client.unary::<_, HelloReply>(path, request).await.unwrap();
            let (uri, mut fields) = peer.received.recv().await.unwrap();
            assert_eq!(uri.scheme_str(), Some("http"));
            assert_eq!(uri.authority().unwrap().as_str(), client.authority());
            assert_eq!(uri.path_and_query().unwrap().as_str(), path);
            assert_eq!(
                fields.remove("x-extra"),
                extra.then(|| HeaderValue::from_static("only-here"))
            );
            assert_eq!(fields.len(), 4);
            assert_eq!(fields.get("content-type").unwrap(), "application/grpc");
            assert_eq!(fields.get("te").unwrap(), "trailers");
            assert_eq!(
                fields.get("user-agent").unwrap(),
                concat!("pbrs-grpc/", env!("CARGO_PKG_VERSION"))
            );
            assert_eq!(
                fields.get("grpc-accept-encoding").unwrap(),
                if cfg!(feature = "zstd") {
                    "identity,gzip,deflate,zstd"
                } else {
                    "identity,gzip,deflate"
                }
            );
        }
    })
    .await
    .expect("all interleaved requests reached the peer");
    peer.stop().await;
}

fn peer_reply(variant: Option<&str>) -> (http::Response<()>, HeaderMap) {
    let mut response = http::Response::builder()
        .header(http::header::CONTENT_TYPE, "application/grpc")
        .body(())
        .unwrap();
    let mut trailers = HeaderMap::new();
    trailers.insert("grpc-status", HeaderValue::from_static("0"));
    let fields = response.headers_mut();
    match variant {
        Some("single") => {
            fields.insert("x-only", HeaderValue::from_static("one"));
        }
        Some("custom") => {
            fields.append("x-tag", HeaderValue::from_static("first"));
            fields.append("x-tag", HeaderValue::from_static("last"));
            fields.insert("x-id-bin", HeaderValue::from_static("AP8"));
            let mut private = HeaderValue::from_static("never-index");
            private.set_sensitive(true);
            fields.insert("x-private", private);
            trailers.insert("x-end", HeaderValue::from_static("custom"));
        }
        Some("stock") => {
            let accept = if cfg!(feature = "zstd") {
                "identity,gzip,deflate,zstd"
            } else {
                "identity,gzip,deflate"
            };
            fields.insert("grpc-accept-encoding", HeaderValue::from_static(accept));
        }
        Some("gzip") => {
            fields.insert("grpc-encoding", HeaderValue::from_static("gzip"));
        }
        Some("forbidden") => *response.status_mut() = http::StatusCode::FORBIDDEN,
        Some("denied") => {
            trailers.insert("grpc-status", HeaderValue::from_static("7"));
            trailers.insert("grpc-message", HeaderValue::from_static("denied"));
        }
        _ => {}
    }
    (response, trailers)
}

fn reply_request(variant: &str) -> Request<HelloRequest> {
    let mut request = Request::new(HelloRequest::new());
    request
        .metadata_mut()
        .insert("x-test-reply", variant)
        .unwrap();
    request
}

#[tokio::test]
async fn warm_bare_replies_preserve_status_encoding_and_per_call_metadata() {
    let peer = Peer::start(None).await;
    tokio::time::timeout(BOUND, async {
        let channel = peer.endpoint().connect().await.unwrap();
        let client = pbrs_grpc::GreeterClient::new(channel.clone());
        // One connection and one runtime thread. Keep the custom reply alive
        // through hits on both the bare and the stock response paths.
        for _ in 0..3 {
            let reply = client.say_hello(reply_request("bare")).await.unwrap();
            assert!(reply.metadata().is_empty());
        }
        let held = client.say_hello(reply_request("custom")).await.unwrap();
        let single = client.say_hello(reply_request("single")).await.unwrap();
        for variant in [
            "single",
            "single",
            "stock",
            "stock",
            "stock",
            "single",
            "bare",
            "single",
            "gzip",
            "bare",
            "forbidden",
            "bare",
            "denied",
            "bare",
        ] {
            let result = client.say_hello(reply_request(variant)).await;
            if matches!(variant, "forbidden" | "denied") {
                let status = result.err().unwrap();
                assert_eq!(status.code(), Code::PermissionDenied);
                if variant == "denied" {
                    assert_eq!(status.message(), "denied");
                }
                continue;
            }
            let reply = result.unwrap();
            if variant == "single" {
                assert_eq!(reply.metadata().len(), 1);
                assert_eq!(reply.metadata().get("x-only"), Some("one"));
            } else {
                assert!(reply.metadata().is_empty(), "{variant}");
            }
            assert!(reply.trailers().is_empty(), "{variant}");
            assert_eq!(reply.encoding(), (variant == "gzip").then_some("gzip"));
            assert!(!reply.compressed());
        }

        assert_eq!(single.metadata().get("x-only"), Some("one"));

        // Drop a live stream after its bare headers, then finish a unary call
        // on another thread while the original runtime drives this connection.
        drop(client.server_hello(reply_request("open")).await.unwrap());
        let other = tokio::task::spawn_blocking(move || {
            let client = pbrs_grpc::GreeterClient::new(channel);
            tokio::runtime::Handle::current().block_on(client.say_hello(reply_request("bare")))
        })
        .await
        .unwrap()
        .unwrap();
        assert!(other.metadata().is_empty());
        assert!(other.trailers().is_empty());

        let fields = held.metadata();
        assert_eq!(fields.len(), 4);
        assert!(fields.get_all("x-tag").eq(["first", "last"]));
        assert_eq!(fields.get_bin("x-id-bin"), Some(vec![0, 255]));
        let private = fields.get_raw("x-private").unwrap();
        assert!(private.is_sensitive());
        assert_eq!(private.as_bytes(), b"never-index");
        assert_eq!(held.trailers().get("x-end"), Some("custom"));
    })
    .await
    .expect("interleaved replies on a single connection");
    peer.stop().await;
}

#[tokio::test]
async fn connected_authority_overrides_are_clone_local_and_keep_logical_scheme() {
    let mut peer = Peer::start(None).await;
    let channel = peer
        .endpoint()
        .origin("custom://original.example/path?ignored=1".parse().unwrap())
        .connect()
        .await
        .unwrap();
    let other = channel.clone().origin("replacement.example:8080").unwrap();
    assert_eq!(channel.authority(), "original.example");
    assert_eq!(other.authority(), "replacement.example:8080");
    assert_eq!(channel.scheme(), "http");
    assert_eq!(other.scheme(), "http");
    all_native_shapes(&channel).await;
    all_native_shapes(&other).await;
    all_native_shapes(&channel).await;
    peer.assert_requests("custom", "original.example", 4).await;
    peer.assert_requests("custom", "replacement.example:8080", 4)
        .await;
    peer.assert_requests("custom", "original.example", 4).await;
    drop(other);
    drop(channel);
    peer.stop().await;
}

static ENCODED: AtomicUsize = AtomicUsize::new(0);

struct Counted;
impl pbrs_grpc::CodecMessage for Counted {
    fn encoded_len(&self) -> usize {
        ENCODED.fetch_add(1, Ordering::SeqCst);
        0
    }
    fn encode_payload<W: pbrs::WireOut>(&self, _: &mut W) -> Result<(), Status> {
        ENCODED.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn decode_payload(_: Bytes) -> Result<Self, Status> {
        Ok(Self)
    }
    fn empty() -> Self {
        Self
    }
}

#[tokio::test]
async fn invalid_origins_fail_calls_before_hooks_encoding_or_request_headers() {
    for origin in ["/relative", "authority.example:80"] {
        let mut peer = Peer::start(None).await;
        let channel = peer
            .endpoint()
            .origin(origin.parse().unwrap())
            .connect()
            .await
            .unwrap()
            .intercept(|_: &mut pbrs_grpc::Outgoing<'_>| {
                panic!("invalid origin must fail before client hooks")
            });
        let result = channel
            .unary::<Counted, Counted>(PATH, Request::new(Counted))
            .await;
        assert_eq!(result.err().unwrap().code(), Code::InvalidArgument);
        let result = channel
            .server_streaming::<Counted, Counted>(PATH, Request::new(Counted))
            .await;
        assert_eq!(result.err().unwrap().code(), Code::InvalidArgument);
        let (sender, call) = channel.client_streaming::<Counted, Counted>(PATH, Request::new(()));
        sender.close();
        assert_eq!(call.await.err().unwrap().code(), Code::InvalidArgument);
        let (sender, call) = channel.bidi::<Counted, Counted>(PATH, Request::new(()));
        sender.close();
        assert_eq!(call.await.err().unwrap().code(), Code::InvalidArgument);
        assert_eq!(ENCODED.load(Ordering::SeqCst), 0);
        assert!(
            channel.connected(),
            "invalid origin does not evict healthy IO"
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(10), peer.received.recv())
                .await
                .is_err()
        );
        drop(channel);
        peer.stop().await;
    }
}

fn balanced_endpoints(a: &Peer, b: &Peer) -> [Endpoint; 2] {
    [
        a.endpoint()
            .origin(Uri::from_static("https://first.example:07443/ignored?a=1")),
        b.endpoint()
            .origin(Uri::from_static("custom://second.example/ignored?b=2")),
    ]
}

#[tokio::test]
async fn balanced_native_origins_follow_both_peers_for_all_call_shapes() {
    for watched in [false, true] {
        let mut a = Peer::start(None).await;
        let mut b = Peer::start(None).await;
        let endpoints = balanced_endpoints(&a, &b);
        let (_publisher, updates) = tokio::sync::watch::channel(endpoints.to_vec());
        let channel = if watched {
            Endpoint::balance_channel(updates, ChannelConfig::new()).await
        } else {
            Endpoint::balance_list(endpoints, ChannelConfig::new()).await
        }
        .unwrap()
        .intercept(require_plain_transport);
        assert_eq!(channel.scheme(), "http");
        assert_eq!(channel.request_scheme().unwrap(), "http");

        let overridden = channel.clone().origin("clone.example:81").unwrap();
        for (client, first, second) in [
            (&channel, "first.example:07443", "second.example"),
            (&overridden, "clone.example:81", "clone.example:81"),
            (&channel, "first.example:07443", "second.example"),
        ] {
            for _ in 0..2 {
                all_native_shapes(client).await;
                tokio::time::timeout(
                    BOUND,
                    client
                        .unary::<HelloRequest, HelloReply>(PATH, Request::new(HelloRequest::new())),
                )
                .await
                .unwrap()
                .unwrap();
            }
            a.assert_requests("https", first, 5).await;
            b.assert_requests("custom", second, 5).await;
        }
        drop(overridden);
        drop(channel);
        a.stop().await;
        b.stop().await;
    }
}

#[tokio::test]
async fn balanced_origin_validation_rejects_invalid_initial_lists() {
    let mut peer = Peer::start(None).await;
    for (origin, message) in [
        ("/relative", "origin URI needs an authority"),
        ("authority.example:80", "origin URI needs a scheme"),
    ] {
        let endpoint = peer.endpoint().origin(origin.parse().unwrap());
        let static_error = Endpoint::balance_list([endpoint.clone()], ChannelConfig::new())
            .await
            .unwrap_err();
        let (_publisher, updates) = tokio::sync::watch::channel(vec![endpoint]);
        let watched_error = Endpoint::balance_channel(updates, ChannelConfig::new())
            .await
            .unwrap_err();
        for error in [static_error, watched_error] {
            assert_eq!(error.code(), Code::InvalidArgument);
            assert_eq!(error.message(), message);
        }
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(25), peer.received.recv())
            .await
            .is_err()
    );
    peer.stop().await;
}

fn tls_configs() -> (Arc<rustls::ServerConfig>, Arc<rustls::ClientConfig>) {
    let provider = Arc::new(rustls_graviola::default_provider());
    let certs = rustls_pemfile::certs(&mut include_bytes!("tls_data/server.crt").as_slice())
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let key = rustls_pemfile::private_key(&mut include_bytes!("tls_data/server.key").as_slice())
        .unwrap()
        .unwrap();
    let mut server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    server.alpn_protocols = vec![b"h2".to_vec()];
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_pemfile::certs(&mut include_bytes!("tls_data/ca.crt").as_slice()) {
        roots.add(cert.unwrap()).unwrap();
    }
    let mut client = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client.alpn_protocols = vec![b"h2".to_vec()];
    (Arc::new(server), Arc::new(client))
}

fn require_secure_transport(call: &mut pbrs_grpc::Outgoing<'_>) -> Result<(), Status> {
    assert_eq!(
        call.scheme(),
        "https",
        "origin cannot downgrade TLS context"
    );
    Ok(())
}

#[tokio::test]
async fn origin_does_not_change_tls_sni_verification_or_security_context() {
    // In isolation HTTPS seeds the process-wide stock POST cache. Each
    // peer has a new TLS connection and a cold HPACK encoder. Change the
    // scheme or authority, then return to the original route.
    const ORIGINAL: &str = "not-in-certificate.example";
    for (scheme, authority) in [
        ("https", ORIGINAL),
        ("http", ORIGINAL),
        ("custom", ORIGINAL),
        ("https", "alt-in-certificate.example"),
        ("https", ORIGINAL),
    ] {
        let (server, client) = tls_configs();
        let mut peer = Peer::start(Some(server)).await;
        let endpoint = Endpoint::from_shared(format!("https://localhost:{}", peer.addr.port()))
            .unwrap()
            .origin(format!("{scheme}://{authority}/ignored").parse().unwrap());
        let addr = peer.addr;
        let channel = endpoint
            .connect_with_connector(move |uri| async move {
                assert_eq!(uri.host(), Some("localhost"));
                let server_name =
                    rustls::pki_types::ServerName::try_from(uri.host().unwrap().to_owned())
                        .unwrap();
                let tcp = TcpStream::connect(addr).await.unwrap();
                tokio_rustls::TlsConnector::from(client)
                    .connect(server_name, tcp)
                    .await
                    .map_err(|error| Status::unavailable(error.to_string()))
            })
            .await
            .unwrap()
            .intercept(require_secure_transport);
        assert_eq!(channel.scheme(), "https");
        assert_eq!(channel.request_scheme().unwrap(), scheme);
        assert_eq!(channel.authority(), authority);
        all_native_shapes(&channel).await;
        assert_eq!(
            (&mut peer.server_name).await.unwrap().as_deref(),
            Some("localhost")
        );
        peer.assert_requests(scheme, authority, 4).await;
        drop(channel);
        peer.stop().await;
    }
}

#[cfg(feature = "tonic")]
mod tonic_origin {
    use super::*;
    use bytes::Buf;
    use tonic::codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder};

    #[derive(Clone, Default)]
    struct EmptyCodec;
    struct EmptyEncoder;
    struct EmptyDecoder;
    impl Codec for EmptyCodec {
        type Encode = ();
        type Decode = ();
        type Encoder = EmptyEncoder;
        type Decoder = EmptyDecoder;

        fn encoder(&mut self) -> Self::Encoder {
            EmptyEncoder
        }

        fn decoder(&mut self) -> Self::Decoder {
            EmptyDecoder
        }
    }

    impl Encoder for EmptyEncoder {
        type Item = ();
        type Error = tonic::Status;

        fn encode(&mut self, _: (), _: &mut EncodeBuf<'_>) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    impl Decoder for EmptyDecoder {
        type Item = ();
        type Error = tonic::Status;

        fn decode(&mut self, input: &mut DecodeBuf<'_>) -> Result<Option<()>, Self::Error> {
            assert_eq!(input.remaining(), 0);
            Ok(Some(()))
        }
    }

    async fn all_shapes<T>(client: &mut tonic::client::Grpc<T>)
    where
        T: tonic::client::GrpcService<tonic::body::Body, ResponseBody = tonic::body::Body>,
        T::Error: Into<tonic::codegen::StdError> + std::fmt::Debug,
    {
        tokio::time::timeout(BOUND, shapes(client))
            .await
            .expect("all four tonic call shapes complete");
    }

    async fn shapes<T>(client: &mut tonic::client::Grpc<T>)
    where
        T: tonic::client::GrpcService<tonic::body::Body, ResponseBody = tonic::body::Body>,
        T::Error: Into<tonic::codegen::StdError> + std::fmt::Debug,
    {
        client.ready().await.unwrap();
        client
            .unary(
                tonic::Request::new(()),
                http::uri::PathAndQuery::from_static(PATH),
                EmptyCodec,
            )
            .await
            .unwrap();
        client.ready().await.unwrap();
        let mut stream = client
            .server_streaming(
                tonic::Request::new(()),
                http::uri::PathAndQuery::from_static(PATH),
                EmptyCodec,
            )
            .await
            .unwrap()
            .into_inner();
        assert!(stream.message().await.unwrap().is_some());
        assert!(stream.message().await.unwrap().is_none());
        client.ready().await.unwrap();
        client
            .client_streaming(
                tonic::Request::new(tokio_stream::iter([()])),
                http::uri::PathAndQuery::from_static(PATH),
                EmptyCodec,
            )
            .await
            .unwrap();
        client.ready().await.unwrap();
        let mut stream = client
            .streaming(
                tonic::Request::new(tokio_stream::iter([()])),
                http::uri::PathAndQuery::from_static(PATH),
                EmptyCodec,
            )
            .await
            .unwrap()
            .into_inner();
        assert!(stream.message().await.unwrap().is_some());
        assert!(stream.message().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn reference_tonic_uses_the_same_scheme_authority_and_method_paths() {
        for scheme in ["http", "https", "custom"] {
            let mut peer = Peer::start(None).await;
            let channel = tonic::transport::Endpoint::from_shared(format!("http://{}", peer.addr))
                .unwrap()
                .origin(
                    format!("{scheme}://virtual.example:7443/ignored?discard=1")
                        .parse()
                        .unwrap(),
                )
                .connect()
                .await
                .unwrap();
            let mut client = tonic::client::Grpc::new(channel);
            all_shapes(&mut client).await;
            peer.assert_requests(scheme, "virtual.example:7443", 4)
                .await;
            drop(client);
            peer.stop().await;
        }
    }

    #[tokio::test]
    async fn native_opaque_tonic_adapter_preserves_endpoint_origins() {
        for scheme in ["http", "https", "custom"] {
            let mut peer = Peer::start(None).await;
            let channel = peer
                .endpoint()
                .origin(
                    format!("{scheme}://virtual.example:7443/ignored?discard=1")
                        .parse()
                        .unwrap(),
                )
                .connect()
                .await
                .unwrap();
            assert_eq!(channel.scheme(), "http");
            let mut client = tonic::client::Grpc::new(channel);
            all_shapes(&mut client).await;
            peer.assert_requests(scheme, "virtual.example:7443", 4)
                .await;
            drop(client);
            peer.stop().await;
        }
    }

    #[tokio::test]
    async fn balanced_opaque_tonic_origins_survive_direct_and_buffered_dispatch() {
        let mut a = Peer::start(None).await;
        let mut b = Peer::start(None).await;
        let channel = Endpoint::balance_list(balanced_endpoints(&a, &b), ChannelConfig::new())
            .await
            .unwrap();

        let mut direct = tonic::client::Grpc::new(channel.clone());
        all_shapes(&mut direct).await;
        all_shapes(&mut direct).await;
        a.assert_requests("https", "first.example:07443", 4).await;
        b.assert_requests("custom", "second.example", 4).await;

        let overridden = channel.origin("opaque-clone.example:81").unwrap();
        let mut buffered = tonic::client::Grpc::new(tower::buffer::Buffer::new(overridden, 2));
        all_shapes(&mut buffered).await;
        all_shapes(&mut buffered).await;
        a.assert_requests("https", "opaque-clone.example:81", 4)
            .await;
        b.assert_requests("custom", "opaque-clone.example:81", 4)
            .await;
        drop(direct);
        drop(buffered);
        a.stop().await;
        b.stop().await;
    }

    #[tokio::test]
    async fn invalid_reference_and_native_opaque_origins_emit_no_headers() {
        for origin in ["/relative", "authority.example:80"] {
            let mut peer = Peer::start(None).await;
            let channel = tonic::transport::Endpoint::from_shared(format!("http://{}", peer.addr))
                .unwrap()
                .origin(origin.parse().unwrap())
                .connect()
                .await
                .unwrap();
            let mut client = tonic::client::Grpc::new(channel);
            client.ready().await.unwrap();
            assert!(
                client
                    .unary(
                        tonic::Request::new(()),
                        http::uri::PathAndQuery::from_static(PATH),
                        EmptyCodec
                    )
                    .await
                    .is_err()
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(10), peer.received.recv())
                    .await
                    .is_err()
            );
            drop(client);
            peer.stop().await;

            let mut peer = Peer::start(None).await;
            let channel = peer
                .endpoint()
                .origin(origin.parse().unwrap())
                .connect()
                .await
                .unwrap();
            let mut client = tonic::client::Grpc::new(channel);
            client.ready().await.unwrap();
            let error = client
                .unary(
                    tonic::Request::new(()),
                    http::uri::PathAndQuery::from_static(PATH),
                    EmptyCodec,
                )
                .await
                .unwrap_err();
            assert_eq!(error.code(), tonic::Code::InvalidArgument);
            assert!(
                tokio::time::timeout(Duration::from_millis(10), peer.received.recv())
                    .await
                    .is_err()
            );
            drop(client);
            peer.stop().await;
        }
    }
}
