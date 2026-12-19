use super::{Request, Response, TcpConnectInfo};
use crate::server::PeerCred;
use crate::telemetry::DiagnosticConfig;
use crate::tls::PeerIdentity;
use std::time::Duration;

#[test]
fn transport_context_waits_for_http_scheme() {
    use super::TlsConnectInfo;

    for (scheme, identity) in [
        ("http", None),
        ("https", None),
        ("https", PeerIdentity::from_der_certs([b"peer-leaf"])),
    ] {
        let mut request = Request::from_metadata(
            (),
            crate::metadata::Metadata::new(),
            Some("127.0.0.1:12345".parse().expect("peer")),
            Some("127.0.0.1:443".parse().expect("local")),
            identity.clone(),
        );
        let mut map = http::Extensions::new();
        map.insert(7_u8);
        request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
        assert!(request.extensions.get().get::<TcpConnectInfo>().is_none());
        assert!(request.extensions.get().get::<TlsConnectInfo>().is_none());
        request.set_http(None, Some(super::HttpStr::Borrowed(scheme)), None);
        assert_eq!(request.extensions().get::<u8>(), Some(&7));
        if scheme == "https" {
            assert!(request.extensions().get::<TcpConnectInfo>().is_none());
            let info = request
                .extensions()
                .get::<TlsConnectInfo>()
                .expect("TLS info");
            assert_eq!(info.peer_identity(), identity.as_ref());
            assert_eq!(info.get_ref().remote_addr(), request.remote_addr());
            assert_eq!(info.get_ref().local_addr(), request.local_addr());
        } else {
            assert!(request.extensions().get::<TlsConnectInfo>().is_none());
            let info = request
                .extensions()
                .get::<TcpConnectInfo>()
                .expect("TCP info");
            assert_eq!(info.remote_addr(), request.remote_addr());
            assert_eq!(info.local_addr(), request.local_addr());
        }
    }
}

#[test]
fn mapping_keeps_unobserved_connect_info_lazy() {
    let peer = "127.0.0.1:12345".parse().expect("peer");
    for read_before_split in [false, true] {
        let request = Request::from_metadata(1, crate::Metadata::new(), Some(peer), None, None);
        let mapped = request.map(|number| number.to_string());
        assert!(mapped.extensions.get().is_empty());
        assert_eq!(mapped.get_ref(), "1");
        if read_before_split {
            assert_eq!(
                mapped
                    .extensions()
                    .get::<TcpConnectInfo>()
                    .and_then(TcpConnectInfo::remote_addr),
                Some(peer)
            );
        }
        let (_, parts) = mapped.into_message_and_parts();
        assert_eq!(
            parts
                .extensions
                .get::<TcpConnectInfo>()
                .and_then(TcpConnectInfo::remote_addr),
            Some(peer)
        );
    }
}

#[test]
fn completed_unknown_scheme_keeps_tcp_connect_info() {
    let mut map = http::Extensions::new();
    map.insert(7_u8);
    let mut request = Request::from_metadata(
        (),
        crate::metadata::Metadata::new(),
        Some("127.0.0.1:12345".parse().expect("peer")),
        None,
        None,
    );
    request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
    request.set_http(None, None, None);
    assert!(request.extensions().get::<TcpConnectInfo>().is_some());
    let (_, mut parts) = request.into_message_and_parts();
    parts.extensions.remove::<TcpConnectInfo>();
    let rebuilt = Request::<()>::from_message_and_parts((), parts);
    assert_eq!(rebuilt.extensions().get::<u8>(), Some(&7));
    assert!(rebuilt.extensions().get::<TcpConnectInfo>().is_some());
}

#[test]
fn deferred_transport_context_preserves_user_connect_info() {
    use super::TlsConnectInfo;

    let user_tcp = TcpConnectInfo::default();
    let user_identity = PeerIdentity::from_der_certs([b"user-leaf"]);
    let mut map = http::Extensions::new();
    map.insert(user_tcp.clone());
    map.insert(TlsConnectInfo::new(user_tcp.clone(), user_identity.clone()));
    let mut request = Request::from_metadata(
        (),
        crate::metadata::Metadata::new(),
        Some("127.0.0.1:12345".parse().expect("peer")),
        Some("127.0.0.1:443".parse().expect("local")),
        PeerIdentity::from_der_certs([b"transport-leaf"]),
    );
    request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
    request.set_http(None, Some(super::HttpStr::Borrowed("https")), None);
    assert_eq!(
        request.extensions().get::<TcpConnectInfo>(),
        Some(&user_tcp)
    );
    let info = request
        .extensions()
        .get::<TlsConnectInfo>()
        .expect("user TLS info");
    assert_eq!(info.peer_identity(), user_identity.as_ref());
    assert_eq!(info.get_ref(), &user_tcp);
}

#[test]
fn tls_connect_info_preserves_identity_and_user_overrides() {
    use super::TlsConnectInfo;

    for identity in [None, PeerIdentity::from_der_certs([b"peer-leaf"])] {
        let mut request = Request::new(7_u32);
        request.head.remote_addr = Some("127.0.0.1:12345".parse().expect("peer"));
        request.head.local_addr = Some("127.0.0.1:443".parse().expect("local"));
        request.head.peer_identity = identity.clone();
        request.set_http(None, Some(super::HttpStr::Borrowed("https")), None);
        let first = request
            .extensions()
            .get::<TlsConnectInfo>()
            .expect("TLS connect info");
        assert_eq!(first.peer_identity(), identity.as_ref());
        assert_eq!(first.get_ref().remote_addr(), request.remote_addr());
        let first_address = std::ptr::from_ref(first);
        for _ in 0..4 {
            assert_eq!(
                request
                    .extensions()
                    .get::<TlsConnectInfo>()
                    .map(std::ptr::from_ref),
                Some(first_address)
            );
        }
        let rebuilt = request.map(|value| value + 1);
        assert_eq!(*rebuilt.get_ref(), 8);
        assert_eq!(
            rebuilt
                .extensions()
                .get::<TlsConnectInfo>()
                .expect("mapped TLS info")
                .peer_identity(),
            identity.as_ref()
        );
    }

    let user_identity = PeerIdentity::from_der_certs([b"user-leaf"]);
    let mut request = Request::new(());
    request.extensions_mut().insert(TlsConnectInfo::new(
        TcpConnectInfo::default(),
        user_identity.clone(),
    ));
    request.head.remote_addr = Some("127.0.0.1:12345".parse().expect("peer"));
    request.head.peer_identity = PeerIdentity::from_der_certs([b"transport-leaf"]);
    request.set_http(None, Some(super::HttpStr::Borrowed("https")), None);
    let info = request
        .extensions()
        .get::<TlsConnectInfo>()
        .expect("user TLS info");
    assert_eq!(info.peer_identity(), user_identity.as_ref());
    assert_eq!(info.get_ref().remote_addr(), None);
}

#[test]
fn publishing_connect_info_does_not_clone_user_extensions() {
    struct Context(std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl Clone for Context {
        fn clone(&self) -> Self {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Self(self.0.clone())
        }
    }
    let clones = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut map = http::Extensions::new();
    map.insert(Context(clones.clone()));
    let mut request = Request::new(());
    request.head.remote_addr = Some("127.0.0.1:12345".parse().expect("peer"));
    request.set_lazy_extensions(crate::lazy_ext::LazyExt::from_extensions(map));
    request.set_http(None, Some(super::HttpStr::Borrowed("http")), None);
    assert!(request.extensions().get::<Context>().is_some());
    assert!(request.extensions().get::<TcpConnectInfo>().is_some());
    assert_eq!(clones.load(std::sync::atomic::Ordering::Relaxed), 0);
    let (_, mut parts) = request.into_message_and_parts();
    parts.extensions.remove::<TcpConnectInfo>();
    let rebuilt = Request::<()>::from_message_and_parts((), parts);
    assert!(rebuilt.extensions().get::<TcpConnectInfo>().is_some());
    assert!(rebuilt.extensions().get::<Context>().is_some());
    assert_eq!(clones.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[test]
fn envelope_survives_a_message_swap() {
    let mut req = Request::new(1u32);
    req.set_timeout(Duration::from_millis(7));
    req.set_wait_for_ready(true);
    req.set_compress(true);
    req.set_compressed(true);
    req.set_user_agent("call-site/1.0").expect("user-agent");
    req.extensions_mut().insert(7u8);
    req.metadata_mut().insert("k", "v").expect("insert");
    req = req.with_http(
        Some("127.0.0.1:9".into()),
        Some("http".into()),
        Some("/helloworld.Greeter/SayHello".into()),
    );
    let at = tokio::time::Instant::now() + Duration::from_millis(50);
    req.set_deadline(at);
    req.set_peer_timeout(Some(Duration::from_secs(5)));
    req.set_rpc_timeout(Some(Duration::from_secs(9)));
    req.set_accepts_gzip(true);
    req.set_compresses_outbound(true);
    req.set_gzip_level(9);
    req.set_accepts_compressed(false);
    req.set_concurrent_rpc_limit(Some(4));
    req.set_send_buffer_size(123_456);
    req.set_encoding(Some("gzip".into()));
    let (message, mut parts) = req.into_message_and_parts();
    assert_eq!(message, 1);
    assert!(parts.wait_for_ready());
    assert!(parts.wait_for_ready_is_set());
    assert!(parts.compress());
    assert!(parts.compressed());
    assert!(parts.user_agent_is_set());
    assert!(
        parts
            .user_agent()
            .expect("override")
            .starts_with("call-site/1.0 "),
        "{:?}",
        parts.user_agent()
    );
    assert_eq!(parts.peer_timeout(), Some(Duration::from_secs(5)));
    assert_eq!(parts.rpc_timeout(), Some(Duration::from_secs(9)));
    assert!(parts.accepts_gzip());
    assert!(parts.compresses_outbound());
    assert_eq!(parts.gzip_level(), 9);
    assert!(!parts.accepts_compressed());
    assert_eq!(parts.concurrent_rpc_limit(), Some(4));
    assert_eq!(parts.send_buffer_size(), 123_456);
    assert_eq!(parts.encoding(), Some("gzip"));
    assert!(parts.peer_cred().is_none());
    assert!(parts.limits().is_none());
    assert_eq!(parts.authority(), Some("127.0.0.1:9"));
    assert_eq!(parts.scheme(), Some("http"));
    assert_eq!(parts.path(), Some("/helloworld.Greeter/SayHello"));
    assert_eq!(parts.service(), Some("helloworld.Greeter"));
    assert_eq!(parts.method(), Some("SayHello"));
    assert_eq!(parts.deadline(), Some(at));
    assert_eq!(parts.extensions().get::<u8>().copied(), Some(7));
    parts.set_timeout(Duration::from_millis(3));
    parts.set_compress(false);
    parts.clear_wait_for_ready();
    parts.set_user_agent("parts/1.0").expect("parts user-agent");
    assert!(!parts.wait_for_ready_is_set());
    let shown_parts = format!("{parts:?}");
    assert!(
        shown_parts.contains("path: Some(\"[REDACTED]\")"),
        "{shown_parts}"
    );
    assert!(
        !shown_parts.contains("/helloworld.Greeter/SayHello"),
        "{shown_parts}"
    );
    assert!(!shown_parts.contains("127.0.0.1:9"), "{shown_parts}");
    assert!(shown_parts.contains("peer_timeout: Some("), "{shown_parts}");
    assert!(shown_parts.contains("rpc_timeout: Some("), "{shown_parts}");
    assert!(shown_parts.contains("accepts_gzip: true"), "{shown_parts}");
    assert!(
        shown_parts.contains("compresses_outbound: true"),
        "{shown_parts}"
    );
    assert!(shown_parts.contains("gzip_level: 9"), "{shown_parts}");
    assert!(
        shown_parts.contains("accepts_compressed: false"),
        "{shown_parts}"
    );
    assert!(
        shown_parts.contains("concurrent_rpc_limit: Some(4)"),
        "{shown_parts}"
    );
    assert!(
        shown_parts.contains("send_buffer_size: 123456"),
        "{shown_parts}"
    );
    assert!(shown_parts.contains("encoding: Some("), "{shown_parts}");
    assert!(shown_parts.contains("user_agent: Some("), "{shown_parts}");
    let rebuilt = Request::<u32>::from_message_and_parts("swapped", parts);
    assert_eq!(rebuilt.timeout(), Some(Duration::from_millis(3)));
    assert_eq!(rebuilt.metadata().get("k"), Some("v"));
    assert!(!rebuilt.wait_for_ready());
    assert!(!rebuilt.compress());
    assert!(rebuilt.compress_is_set());
    assert!(rebuilt.compressed());
    assert!(rebuilt.user_agent_is_set());
    assert!(
        rebuilt
            .user_agent()
            .expect("override")
            .starts_with("parts/1.0 "),
        "{:?}",
        rebuilt.user_agent()
    );
    assert_eq!(rebuilt.peer_timeout(), Some(Duration::from_secs(5)));
    assert_eq!(rebuilt.rpc_timeout(), Some(Duration::from_secs(9)));
    assert!(rebuilt.accepts_gzip());
    assert!(rebuilt.compresses_outbound());
    assert_eq!(rebuilt.gzip_level(), 9);
    assert!(!rebuilt.accepts_compressed());
    assert_eq!(rebuilt.concurrent_rpc_limit(), Some(4));
    assert_eq!(rebuilt.send_buffer_size(), 123_456);
    assert_eq!(rebuilt.encoding(), Some("gzip"));
    assert!(rebuilt.peer_cred().is_none());
    assert!(rebuilt.limits().is_none());
    assert_eq!(rebuilt.authority(), Some("127.0.0.1:9"));
    assert_eq!(rebuilt.scheme(), Some("http"));
    assert_eq!(rebuilt.path(), Some("/helloworld.Greeter/SayHello"));
    assert_eq!(rebuilt.service(), Some("helloworld.Greeter"));
    assert_eq!(rebuilt.method(), Some("SayHello"));
    assert_eq!(rebuilt.deadline(), Some(at));
    assert_eq!(rebuilt.extensions().get::<u8>().copied(), Some(7));
    let shown = format!("{rebuilt:?}");
    assert!(shown.contains("compress: Some(false)"), "{shown}");
    assert!(shown.contains("compressed: true"), "{shown}");
    assert!(shown.contains("deadline: Some("), "{shown}");
    assert!(shown.contains("peer_timeout: Some("), "{shown}");
    assert!(shown.contains("rpc_timeout: Some("), "{shown}");
    assert!(shown.contains("accepts_gzip: true"), "{shown}");
    assert!(shown.contains("compresses_outbound: true"), "{shown}");
    assert!(shown.contains("gzip_level: 9"), "{shown}");
    assert!(shown.contains("accepts_compressed: false"), "{shown}");
    assert!(shown.contains("concurrent_rpc_limit: Some(4)"), "{shown}");
    assert!(shown.contains("send_buffer_size: 123456"), "{shown}");
    assert!(shown.contains("encoding: Some("), "{shown}");
    assert!(shown.contains("user_agent: Some("), "{shown}");
    assert!(shown.contains("path: Some(\"[REDACTED]\")"), "{shown}");
    assert!(!shown.contains("/helloworld.Greeter/SayHello"), "{shown}");
    assert!(!shown.contains("127.0.0.1:9"), "{shown}");
    let cloned = rebuilt.clone();
    assert_eq!(cloned.peer_timeout(), Some(Duration::from_secs(5)));
    assert_eq!(cloned.rpc_timeout(), Some(Duration::from_secs(9)));
    assert_eq!(cloned.encoding(), Some("gzip"));
    assert!(cloned.user_agent_is_set());
    assert_eq!(rebuilt.into_inner(), "swapped");
    assert!(Request::new(0u32).path().is_none());
    assert!(Request::new(0u32).service().is_none());
    assert!(Request::new(0u32).method().is_none());
    assert!(Request::new(0u32).peer_timeout().is_none());
    assert!(Request::new(0u32).rpc_timeout().is_none());
    assert!(!Request::new(0u32).accepts_gzip());
    assert!(!Request::new(0u32).compresses_outbound());
    assert!(Request::new(0u32).concurrent_rpc_limit().is_none());
    assert_eq!(
        Request::new(0u32).send_buffer_size(),
        crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE
    );
    assert!(Request::new(0u32).encoding().is_none());
    assert!(Request::new(0u32).user_agent().is_none());
    assert!(!Request::new(0u32).user_agent_is_set());
    let garbage = Request::new(0u32).with_http(None, None, Some("/nomethod".into()));
    assert_eq!(garbage.path(), Some("/nomethod"));
    assert_eq!(garbage.service(), Some(""));
    assert_eq!(garbage.method(), Some(""));
    let mut cleared = Request::new(0u32);
    cleared.set_timeout(Duration::from_secs(1));
    cleared.clear_timeout();
    assert_eq!(cleared.timeout(), None);
    let mut inherit = Request::new(0u32);
    inherit.set_wait_for_ready(false);
    inherit.clear_wait_for_ready();
    assert!(!inherit.wait_for_ready());
    assert!(!inherit.wait_for_ready_is_set());
    inherit.set_compress(false);
    inherit.clear_compress();
    assert!(!inherit.compress());
    assert!(!inherit.compress_is_set());
    inherit.set_user_agent("call-site/1.0").expect("set");
    inherit.clear_user_agent();
    assert!(inherit.user_agent().is_none());
    assert!(!inherit.user_agent_is_set());
    assert!(!Request::new(0u32).is_cancelled());
    let flag = crate::server::drain::CancelFlag::new();
    let mut flagged = Request::new(0u32);
    flagged.set_cancel(std::sync::Arc::clone(&flag));
    assert!(!flagged.is_cancelled());
    flag.signal();
    assert!(flagged.is_cancelled());
    let shown = format!("{flagged:?}");
    assert!(shown.contains("cancelled: true"), "{shown}");
    let (_, parts) = flagged.into_message_and_parts();
    assert!(parts.is_cancelled());
    let rebuilt = Request::<u32>::from_message_and_parts(1u32, parts);
    assert!(rebuilt.is_cancelled());
}

#[test]
fn request_map_keeps_metadata() {
    let mut req = Request::new(1u32);
    req.set_timeout(Duration::from_millis(7));
    req.set_compress(true);
    req.set_user_agent("call-site/1.0").expect("user-agent");
    req.metadata_mut().insert("k", "v").expect("insert");
    let mapped = req
        .with_http(
            Some("svc".into()),
            Some("https".into()),
            Some("/svc/Ping".into()),
        )
        .map(|n| n + 1);
    assert_eq!(mapped.timeout(), Some(Duration::from_millis(7)));
    assert_eq!(mapped.metadata().get("k"), Some("v"));
    assert!(mapped.compress());
    assert!(mapped.user_agent_is_set());
    assert!(
        mapped
            .user_agent()
            .expect("override")
            .starts_with("call-site/1.0 ")
    );
    assert_eq!(mapped.authority(), Some("svc"));
    assert_eq!(mapped.scheme(), Some("https"));
    assert_eq!(mapped.path(), Some("/svc/Ping"));
    assert_eq!(mapped.service(), Some("svc"));
    assert_eq!(mapped.method(), Some("Ping"));
    assert_eq!(mapped.into_inner(), 2);
}

#[test]
fn response_map_keeps_metadata() {
    let mut resp = Response::new(2u32);
    resp.metadata_mut().insert("h", "v").expect("insert");
    resp.trailers_mut().insert("t", "1").expect("insert");
    resp.set_compress(true);
    resp.extensions_mut().insert(7u8);
    let mapped = resp.map(|n| n * 21);
    assert_eq!(mapped.metadata().get("h"), Some("v"));
    assert_eq!(mapped.trailers().get("t"), Some("1"));
    assert_eq!(mapped.extensions().get::<u8>().copied(), Some(7));
    assert!(mapped.compressed());
    assert!(mapped.compress());
    assert!(mapped.path().is_none());
    assert_eq!(
        mapped.gzip_level(),
        crate::config::DEFAULT_GZIP_COMPRESSION_LEVEL
    );
    assert!(!mapped.compresses_outbound());
    assert!(!mapped.accepts_gzip());
    assert!(!mapped.accepts_compressed());
    assert!(mapped.deadline().is_none());
    assert!(mapped.timeout().is_none());
    assert!(mapped.peer_timeout().is_none());
    assert!(mapped.limits().is_none());
    assert!(mapped.send_buffer_size().is_none());
    let at = tokio::time::Instant::now() + Duration::from_secs(5);
    let (message, mut parts) = mapped
        .with_static_path("/helloworld.Greeter/SayHello")
        .into_message_and_parts();
    parts.policy = Some(super::response_policy_fixture(at));
    let stamped = Response::from_message_and_parts(message, parts);
    assert_eq!(stamped.path(), Some("/helloworld.Greeter/SayHello"));
    assert_eq!(stamped.service(), Some("helloworld.Greeter"));
    assert_eq!(stamped.method(), Some("SayHello"));
    assert_eq!(stamped.gzip_level(), 9);
    assert!(stamped.compresses_outbound());
    assert!(stamped.accepts_gzip());
    assert!(stamped.accepts_compressed());
    assert_eq!(stamped.deadline(), Some(at));
    assert_eq!(stamped.timeout(), Some(Duration::from_secs(5)));
    assert_eq!(stamped.peer_timeout(), Some(Duration::from_secs(30)));
    assert_eq!(stamped.rpc_timeout(), Some(Duration::from_secs(9)));
    assert_eq!(stamped.limits(), Some(crate::MessageLimits::default()));
    assert_eq!(
        stamped.send_buffer_size(),
        Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE)
    );
    let (n, mut parts) = stamped.into_message_and_parts();
    assert_eq!(n, 42);
    assert!(parts.compress());
    assert!(parts.encoding().is_none());
    assert_eq!(parts.extensions().get::<u8>().copied(), Some(7));
    assert_eq!(parts.path(), Some("/helloworld.Greeter/SayHello"));
    assert_eq!(parts.service(), Some("helloworld.Greeter"));
    assert_eq!(parts.method(), Some("SayHello"));
    assert_eq!(parts.gzip_level(), 9);
    assert!(parts.compresses_outbound());
    assert!(parts.accepts_gzip());
    assert!(parts.accepts_compressed());
    assert_eq!(parts.deadline(), Some(at));
    assert_eq!(parts.timeout(), Some(Duration::from_secs(5)));
    assert_eq!(parts.peer_timeout(), Some(Duration::from_secs(30)));
    assert_eq!(parts.rpc_timeout(), Some(Duration::from_secs(9)));
    assert_eq!(parts.limits(), Some(crate::MessageLimits::default()));
    assert_eq!(
        parts.send_buffer_size(),
        Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE)
    );
    parts.set_compress(false);
    parts.extensions_mut().insert(9u8);
    assert!(!parts.compress());
    assert!(parts.compress_is_set());
    let mut rebuilt = Response::from_message_and_parts(n, parts);
    assert!(!rebuilt.compressed());
    assert!(!rebuilt.compress());
    assert!(rebuilt.compress_is_set());
    assert!(rebuilt.encoding().is_none());
    assert_eq!(rebuilt.metadata().get("h"), Some("v"));
    assert_eq!(rebuilt.extensions().get::<u8>().copied(), Some(9));
    assert_eq!(rebuilt.path(), Some("/helloworld.Greeter/SayHello"));
    assert_eq!(rebuilt.service(), Some("helloworld.Greeter"));
    assert_eq!(rebuilt.method(), Some("SayHello"));
    assert_eq!(rebuilt.gzip_level(), 9);
    assert!(rebuilt.compresses_outbound());
    assert!(rebuilt.accepts_gzip());
    assert!(rebuilt.accepts_compressed());
    assert_eq!(rebuilt.deadline(), Some(at));
    assert_eq!(rebuilt.timeout(), Some(Duration::from_secs(5)));
    assert_eq!(rebuilt.peer_timeout(), Some(Duration::from_secs(30)));
    assert_eq!(rebuilt.rpc_timeout(), Some(Duration::from_secs(9)));
    assert_eq!(rebuilt.limits(), Some(crate::MessageLimits::default()));
    assert_eq!(
        rebuilt.send_buffer_size(),
        Some(crate::config::DEFAULT_MAX_SEND_BUFFER_SIZE)
    );
    let shown = format!("{rebuilt:?}");
    assert!(shown.contains("path: Some(\"[REDACTED]\")"), "{shown}");
    assert!(!shown.contains("/helloworld.Greeter/SayHello"), "{shown}");
    assert!(shown.contains("gzip_level: 9"), "{shown}");
    assert!(shown.contains("compresses_outbound: true"), "{shown}");
    assert!(shown.contains("accepts_gzip: true"), "{shown}");
    assert!(shown.contains("accepts_compressed: true"), "{shown}");
    assert!(shown.contains("deadline: Some("), "{shown}");
    assert!(shown.contains("timeout: Some("), "{shown}");
    assert!(shown.contains("peer_timeout: Some("), "{shown}");
    assert!(shown.contains("rpc_timeout: Some("), "{shown}");
    assert!(shown.contains("limits: Some("), "{shown}");
    assert!(shown.contains("send_buffer_size: Some("), "{shown}");
    rebuilt.set_diagnostic_config(
        DiagnosticConfig::new()
            .with_consent(true)
            .with_raw_identity(true),
    );
    assert!(
        format!("{rebuilt:?}").contains("/helloworld.Greeter/SayHello"),
        "explicit consent should allow response path diagnostics"
    );
    assert_eq!(rebuilt.into_inner(), 42);
    let stamped = Response::new(1u32).with_encoding(Some("gzip".into()));
    assert_eq!(stamped.encoding(), Some("gzip"));
    assert!(stamped.extensions().get::<u8>().is_none());
    let shown = format!("{stamped:?}");
    assert!(shown.contains("encoding: Some("), "{shown}");
    assert!(shown.contains("extensions: 0"), "{shown}");
    let (_, parts) = stamped.into_message_and_parts();
    assert_eq!(parts.encoding(), Some("gzip"));
    let rebuilt = Response::from_message_and_parts(1u32, parts);
    assert_eq!(rebuilt.encoding(), Some("gzip"));
    assert!(Response::new(0u32).encoding().is_none());
    assert!(Response::new(0u32).extensions().get::<u8>().is_none());
    assert!(!Response::new(0u32).compresses_outbound());
    assert!(!Response::new(0u32).accepts_gzip());
    assert!(!Response::new(0u32).accepts_compressed());
    assert!(Response::new(0u32).deadline().is_none());
    assert!(Response::new(0u32).timeout().is_none());
    assert!(Response::new(0u32).peer_timeout().is_none());
    assert!(Response::new(0u32).rpc_timeout().is_none());
    assert!(Response::new(0u32).limits().is_none());
    assert!(Response::new(0u32).send_buffer_size().is_none());
}

#[test]
fn envelope_debug_requires_consent_for_unverified_identity() {
    let path = "/tenant-secret.Service/SensitiveMethod";
    let authority = "credential@example.invalid";
    let mut request = Request::new("sensitive-payload").with_http(
        Some(authority.into()),
        Some("https".into()),
        Some(path.into()),
    );
    let default_debug = format!("{request:?}");
    assert!(!default_debug.contains(path));
    assert!(!default_debug.contains(authority));
    assert!(default_debug.contains("path: Some(\"[REDACTED]\")"));
    assert!(default_debug.contains("message: \"[REDACTED]\""));

    request.set_diagnostic_config(DiagnosticConfig::new().with_raw_identity(true));
    assert!(!format!("{request:?}").contains(path));
    request.set_diagnostic_config(
        DiagnosticConfig::new()
            .with_consent(true)
            .with_raw_identity(true)
            .with_max_value_length(8),
    );
    let permitted = format!("{request:?}");
    assert!(permitted.contains("[TRUNCATED]"));
    assert!(!permitted.contains(path));
    assert!(!permitted.contains(authority));
    assert!(!permitted.contains("sensitive-payload"));

    let (_, parts) = request.into_message_and_parts();
    let parts_debug = format!("{parts:?}");
    assert!(parts_debug.contains("[TRUNCATED]"));
    assert!(!parts_debug.contains(path));

    let encoding = "éééé private-encoding";
    let response = Response::new("sensitive-payload")
        .with_static_path(path)
        .with_encoding(Some(encoding.to_string()));
    let default_response = format!("{response:?}");
    assert!(!default_response.contains(path));
    assert!(!default_response.contains(encoding));
    assert!(default_response.contains("path: Some(\"[REDACTED]\")"));
    assert!(default_response.contains("encoding: Some(\"[REDACTED]\")"));
    assert_eq!(response.encoding(), Some(encoding));
    let (message, mut response_parts) = response.into_message_and_parts();
    let default_parts = format!("{response_parts:?}");
    assert!(!default_parts.contains(path));
    assert!(!default_parts.contains(encoding));
    assert!(default_parts.contains("path: Some(\"[REDACTED]\")"));
    assert!(default_parts.contains("encoding: Some(\"[REDACTED]\")"));
    assert_eq!(response_parts.path(), Some(path));
    assert_eq!(response_parts.encoding(), Some(encoding));
    response_parts.set_diagnostic_config(DiagnosticConfig::new().with_raw_identity(true));
    assert!(!format!("{response_parts:?}").contains(encoding));
    let permitted_response = Response::from_message_and_parts(message, response_parts)
        .with_diagnostic_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_raw_identity(true)
                .with_max_value_length(8),
        );
    let permitted_debug = format!("{permitted_response:?}");
    assert!(permitted_debug.contains("[TRUNCATED]"));
    assert!(!permitted_debug.contains(path));
    assert!(!permitted_debug.contains("sensitive-payload"));
    assert!(permitted_debug.contains("encoding: Some(\"éééé... [TRUNCATED]\")"));
    let (_, permitted_parts) = permitted_response.into_message_and_parts();
    let permitted_parts_debug = format!("{permitted_parts:?}");
    assert!(permitted_parts_debug.contains("encoding: Some(\"éééé... [TRUNCATED]\")"));
    assert!(!permitted_parts_debug.contains(path));
    assert_eq!(permitted_parts.encoding(), Some(encoding));
}

#[test]
fn request_and_parts_peer_debug_requires_bounded_consent() {
    let mut request = Request::new("private-payload").with_http(
        Some("credential@example.invalid".into()),
        Some("éééé private-scheme".into()),
        Some("/private.Service/Method".into()),
    );
    request.head.remote_addr = Some("192.0.2.100:51401".parse().expect("remote"));
    request.head.local_addr = Some("127.0.0.1:51402".parse().expect("local"));
    request.head.peer_identity = PeerIdentity::from_der_certs([b"private-cert-leaf"]);
    request.set_peer_cred(Some(PeerCred::new(914_217, 914_218, Some(914_219))));
    request.set_encoding(Some("éééé private-encoding".into()));
    request
        .set_user_agent("private-user-agent/1")
        .expect("user-agent");
    request.set_timeout(Duration::from_secs(2));
    request
        .metadata_mut()
        .insert("authorization", "private-token")
        .expect("authorization");
    request
        .metadata_mut()
        .insert("x-request-id", "safe-123")
        .expect("request id");

    let (_, default_parts) = request.clone().into_message_and_parts();
    for shown in [format!("{request:?}"), format!("{default_parts:?}")] {
        for field in [
            "remote_addr",
            "local_addr",
            "peer_identity",
            "peer_cred",
            "scheme",
            "encoding",
            "user_agent",
        ] {
            assert!(
                shown.contains(&format!("{field}: Some(\"[REDACTED]\")")),
                "{shown}"
            );
        }
        for secret in [
            "192.0.2.100:51401",
            "127.0.0.1:51402",
            "914217",
            "914218",
            "914219",
            "PeerIdentity",
            "éééé",
            "private-user-agent",
            "private-token",
            "credential@example.invalid",
            "/private.Service/Method",
        ] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("timeout: Some(2s)"), "{shown}");
        assert!(
            shown.contains("\"x-request-id\": \"[REDACTED]\""),
            "{shown}"
        );
        assert!(!shown.contains("safe-123"), "{shown}");
        assert!(
            shown.contains("\"authorization\": \"[REDACTED]\""),
            "{shown}"
        );
    }

    for config in [
        DiagnosticConfig::new().with_raw_identity(true),
        DiagnosticConfig::new().with_consent(true),
    ] {
        request.set_diagnostic_config(config);
        let shown = format!("{request:?}");
        assert!(
            shown.contains("remote_addr: Some(\"[REDACTED]\")"),
            "{shown}"
        );
        assert!(shown.contains("scheme: Some(\"[REDACTED]\")"), "{shown}");
    }

    request.set_diagnostic_config(
        DiagnosticConfig::new()
            .with_consent(true)
            .with_raw_identity(true)
            .with_max_value_length(7),
    );
    let (_, mut parts) = request.clone().into_message_and_parts();
    for shown in [format!("{request:?}"), format!("{parts:?}")] {
        assert!(
            shown.contains("scheme: Some(\"ééé... [TRUNCATED]\")"),
            "{shown}"
        );
        assert!(
            shown.contains("encoding: Some(\"ééé... [TRUNCATED]\")"),
            "{shown}"
        );
        assert!(
            shown.contains("remote_addr: Some(\"192.0.2... [TRUNCATED]\")"),
            "{shown}"
        );
        assert!(
            shown.contains("peer_cred: Some(\"PeerCre... [TRUNCATED]\")"),
            "{shown}"
        );
        assert!(
            shown.contains("user_agent: Some(\"private... [TRUNCATED]\")"),
            "{shown}"
        );
        for secret in [
            "éééé",
            "192.0.2.100:51401",
            "127.0.0.1:51402",
            "914217",
            "private-user-agent",
            "credential@example.invalid",
            "/private.Service/Method",
        ] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("timeout: Some(2s)"), "{shown}");
        assert!(
            shown.contains("\"authorization\": \"[REDACTED]\""),
            "{shown}"
        );
    }

    parts.set_diagnostic_config(
        DiagnosticConfig::new()
            .with_consent(true)
            .with_raw_identity(true)
            .with_max_value_length(128),
    );
    let shown = format!("{parts:?}");
    assert!(shown.contains("192.0.2.100:51401"), "{shown}");
    assert!(shown.contains("127.0.0.1:51402"), "{shown}");
    assert!(shown.contains("uid: 914217"), "{shown}");
    assert!(shown.contains("gid: 914218"), "{shown}");
    assert!(shown.contains("pid: Some(914219)"), "{shown}");
    assert!(
        shown.contains("PeerIdentity { certificates: 1 }"),
        "{shown}"
    );
    assert!(!shown.contains("private-cert-leaf"), "{shown}");
    assert!(shown.contains("éééé private-encoding"), "{shown}");
    assert!(shown.contains("private-user-agent/1"), "{shown}");
    assert!(
        shown.contains("\"authorization\": \"[REDACTED]\""),
        "{shown}"
    );

    let rebuilt = Request::<&str>::from_message_and_parts("private-payload", parts);
    assert!(format!("{rebuilt:?}").contains("uid: 914217"));
    assert!(!format!("{rebuilt:?}").contains("private-payload"));
}

#[test]
fn outgoing_debug_names_static_path_and_redacts_authority() {
    let mut req = Request::new(());
    req.metadata_mut().insert("x-trace", "abc").expect("insert");
    req.set_timeout(Duration::from_secs(1));
    let shown = {
        let call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert_eq!(call.service(), "svc");
        assert_eq!(call.method(), "Method");
        assert_eq!(call.authority(), "127.0.0.1:1");
        assert_eq!(call.user_agent().as_ref(), "pbrs-grpc/test");
        assert_eq!(call.limits(), crate::MessageLimits::default());
        assert_eq!(call.timeout(), Some(Duration::from_secs(1)));
        assert!(call.deadline().is_some());
        assert!(!call.wait_for_ready_is_set());
        assert!(call.rpc_timeout().is_none());
        assert!(!call.waits_for_ready());
        assert!(!call.compresses_outbound());
        assert!(call.accepts_compressed());
        assert!(call.concurrent_rpc_limit().is_none());
        assert_eq!(call.stream_buffer_size(), crate::DEFAULT_STREAM_BUFFER);
        assert_eq!(call.send_buffer_size(), crate::DEFAULT_MAX_SEND_BUFFER_SIZE);
        assert!(!call.connected());
        format!("{call:?}")
    };
    assert!(shown.contains("/svc/Method"), "{shown}");
    assert!(shown.contains("svc"), "{shown}");
    assert!(shown.contains("Method"), "{shown}");
    assert!(shown.contains("authority: \"[REDACTED]\""), "{shown}");
    assert!(!shown.contains("127.0.0.1:1"), "{shown}");
    assert!(shown.contains("http"), "{shown}");
    assert!(shown.contains("user_agent: \"[REDACTED]\""), "{shown}");
    assert!(!shown.contains("pbrs-grpc/test"), "{shown}");
    assert!(shown.contains("x-trace"), "{shown}");
    assert!(shown.contains("\"x-trace\": \"[REDACTED]\""), "{shown}");
    assert!(!shown.contains("\"abc\""), "{shown}");
    assert_eq!(req.metadata().get("x-trace"), Some("abc"));
    assert!(shown.contains("max_decoding"), "{shown}");
    assert!(shown.contains("deadline"), "{shown}");
    assert!(shown.contains("connected: false"), "{shown}");
    let live = req
        .outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "pbrs-grpc/test",
            crate::ChannelConfig::default(),
        )
        .with_connected(true);
    assert!(live.connected());
    assert!(format!("{live:?}").contains("connected: true"), "{live:?}");
    let https = req.outgoing(
        "/svc/Method",
        "127.0.0.1:1",
        true,
        "pbrs-grpc/test",
        crate::ChannelConfig::default(),
    );
    assert!(format!("{https:?}").contains("https"));
}

#[test]
fn outgoing_deadline_and_wait_for_ready_is_set() {
    let mut req = Request::new(());
    {
        let call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert!(call.timeout().is_none());
        assert!(call.deadline().is_none());
        assert!(!call.wait_for_ready_is_set());
        assert!(!call.wait_for_ready());
        assert!(!call.compress_is_set());
        assert!(!call.compress());
    }
    req.set_timeout(Duration::from_secs(5));
    req.set_wait_for_ready(false);
    {
        let mut call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert_eq!(call.timeout(), Some(Duration::from_secs(5)));
        let at = call.deadline().expect("instant");
        let left = at.saturating_duration_since(tokio::time::Instant::now());
        assert!(left <= Duration::from_secs(5));
        assert!(call.wait_for_ready_is_set());
        assert!(!call.wait_for_ready());
        call.clear_wait_for_ready();
        assert!(!call.wait_for_ready_is_set());
        call.set_compress(false);
        assert!(call.compress_is_set());
        assert!(!call.compress());
        call.clear_compress();
        assert!(!call.compress_is_set());
        call.set_timeout(Duration::from_millis(40));
        let tightened = call.deadline().expect("instant");
        let left = tightened.saturating_duration_since(tokio::time::Instant::now());
        assert!(left <= Duration::from_millis(40));
    }
}

#[test]
fn outgoing_large_timeout_keeps_relative_budget_without_instant_overflow() {
    let mut req = Request::new(());
    req.set_timeout(Duration::MAX);
    let call = req.outgoing(
        "/svc/Method",
        "127.0.0.1:1",
        false,
        "pbrs-grpc/test",
        crate::ChannelConfig::default(),
    );
    assert_eq!(call.timeout(), Some(Duration::MAX));
    assert_eq!(
        call.deadline().is_some(),
        tokio::time::Instant::now()
            .checked_add(Duration::MAX)
            .is_some()
    );
}

#[test]
fn outgoing_channel_overlays_survive_clear() {
    let mut req = Request::new(());
    let config = crate::ChannelConfig::new()
        .timeout(Duration::from_secs(5))
        .wait_for_ready(true)
        .send_compressed(true)
        .accept_compressed(false)
        .max_concurrent_rpcs(4)
        .stream_buffer(32)
        .max_send_buffer_size(123_456);
    let mut call = req.outgoing(
        "/svc/Method",
        "127.0.0.1:1",
        false,
        "pbrs-grpc/test",
        config,
    );
    assert_eq!(call.rpc_timeout(), Some(Duration::from_secs(5)));
    assert!(call.waits_for_ready());
    assert!(call.compresses_outbound());
    assert!(!call.accepts_compressed());
    assert_eq!(call.concurrent_rpc_limit(), Some(4));
    assert_eq!(call.stream_buffer_size(), 32);
    assert_eq!(call.send_buffer_size(), 123_456);
    // Overlays are not copied onto the per-RPC fields until prepare_outbound.
    assert!(call.timeout().is_none());
    assert!(!call.wait_for_ready_is_set());
    assert!(!call.compress_is_set());
    call.set_timeout(Duration::from_secs(5));
    call.set_wait_for_ready(true);
    call.set_compress(true);
    call.clear_timeout();
    call.clear_wait_for_ready();
    call.clear_compress();
    assert!(call.timeout().is_none());
    assert!(!call.wait_for_ready_is_set());
    assert!(!call.compress_is_set());
    assert_eq!(call.rpc_timeout(), Some(Duration::from_secs(5)));
    assert!(call.waits_for_ready());
    assert!(call.compresses_outbound());
    let shown = format!("{call:?}");
    assert!(shown.contains("rpc_timeout"), "{shown}");
    assert!(shown.contains("waits_for_ready: true"), "{shown}");
    assert!(shown.contains("compresses_outbound: true"), "{shown}");
    assert!(shown.contains("concurrent_rpc_limit: Some(4)"), "{shown}");
    assert!(shown.contains("stream_buffer_size: 32"), "{shown}");
    assert!(shown.contains("send_buffer_size: 123456"), "{shown}");
}

#[test]
fn outgoing_set_user_agent_prefixes_this_rpc() {
    let mut req = Request::new(());
    let mut call = req.outgoing(
        "/svc/Method",
        "127.0.0.1:1",
        false,
        "inventory/2.1 pbrs-grpc/test",
        crate::ChannelConfig::default(),
    );
    assert_eq!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
    assert!(!call.user_agent_is_set());
    call.set_user_agent("override/1.0").expect("set");
    assert!(call.user_agent().starts_with("override/1.0 "));
    assert!(call.user_agent().contains("pbrs-grpc/"));
    assert!(call.user_agent_is_set());
    let ua = call.user_agent();
    call.metadata_mut().set("x-ua", ua).expect("stamp");
    let stamped = call.metadata().get("x-ua").expect("x-ua");
    assert!(stamped.starts_with("override/1.0 "), "{stamped}");
    let shown = format!("{call:?}");
    assert!(!shown.contains("override/1.0 "), "{shown}");
    assert!(shown.contains("\"x-ua\": \"[REDACTED]\""), "{shown}");
    call.clear_user_agent();
    assert!(!call.user_agent_is_set());
    assert_eq!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
    let err = call.set_user_agent("bad\nagent").expect_err("http");
    assert_eq!(err.code(), crate::status::Code::InvalidArgument);
}

#[test]
fn request_set_user_agent_prefixes_this_rpc() {
    let mut req = Request::new(());
    assert!(req.user_agent().is_none());
    assert!(!req.user_agent_is_set());
    req.set_user_agent("call-site/1.0").expect("set");
    let override_ua = req.user_agent().expect("override");
    assert!(override_ua.starts_with("call-site/1.0 "), "{override_ua}");
    assert!(override_ua.contains("pbrs-grpc/"), "{override_ua}");
    assert!(req.user_agent_is_set());
    {
        let mut call = req.outgoing(
            "/svc/Method",
            "127.0.0.1:1",
            false,
            "inventory/2.1 pbrs-grpc/test",
            crate::ChannelConfig::default(),
        );
        assert!(call.user_agent_is_set());
        assert!(call.user_agent().starts_with("call-site/1.0 "));
        assert_ne!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
        call.set_user_agent("override/1.0").expect("interceptor");
        assert!(call.user_agent().starts_with("override/1.0 "));
        call.clear_user_agent();
        assert!(!call.user_agent_is_set());
        assert_eq!(call.user_agent(), "inventory/2.1 pbrs-grpc/test");
    }
    assert!(!req.user_agent_is_set());
    assert!(req.user_agent().is_none());
    req.set_user_agent("").expect("empty");
    assert!(req.user_agent_is_set());
    assert!(req.user_agent().expect("kernel").starts_with("pbrs-grpc/"));
    req.clear_user_agent();
    let err = req.set_user_agent("bad\nagent").expect_err("http");
    assert_eq!(err.code(), crate::status::Code::InvalidArgument);
}

#[test]
fn call_handle_observes_cancel() {
    let tx = crate::rpc_cancel::RpcCancel::new();
    let call = super::Call::<u32>::new(tx, Box::pin(std::future::pending()));
    let handle = call.handle();
    assert!(!handle.is_cancelled());
    assert!(!call.is_cancelled());
    handle.cancel();
    assert!(handle.is_cancelled());
    assert!(call.is_cancelled());
}

#[test]
fn call_is_fused_after_ready() {
    use futures_core::future::FusedFuture;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    let tx = crate::rpc_cancel::RpcCancel::new();
    let mut call = super::Call::new(tx, Box::pin(async { Ok::<u32, crate::Status>(1) }));
    assert!(!call.is_terminated());
    let shown = format!("{call:?}");
    assert!(shown.contains("terminated: false"), "{shown}");
    let waker = std::task::Waker::noop();
    let mut cx = Context::from_waker(waker);
    assert!(matches!(
        Pin::new(&mut call).poll(&mut cx),
        Poll::Ready(Ok(1))
    ));
    assert!(call.is_terminated());
    assert!(!call.is_cancelled());
    let shown = format!("{call:?}");
    assert!(shown.contains("terminated: true"), "{shown}");
}
