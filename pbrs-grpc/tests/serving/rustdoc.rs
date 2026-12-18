const CLIENT: &str = concat!(
    include_str!("../../src/client.rs"),
    include_str!("../../src/client/channel.rs"),
    include_str!("../../src/client/call.rs"),
    include_str!("../../src/client/config_glue.rs"),
    include_str!("../../src/client/pool.rs"),
    include_str!("../../src/client/retry.rs"),
    include_str!("../../src/client/streaming.rs"),
    include_str!("../../src/client/unary.rs"),
);

#[test]
fn channel_call_apis_document_hand_written_services() {
    let source = CLIENT;
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in [
        "crate::Service",
        "Self::from_io",
        "Self::max_encoding_message_size",
        "Self::max_decoding_message_size",
        "Code::ResourceExhausted",
    ] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn official_interop_rustdoc_names_every_transport() {
    let source = concat!(include_str!("../../src/testing.rs"),);
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in [
        "TestServiceClient",
        "TestServiceServer",
        "InteropTestService",
        "crate::Outgoing",
        "crate::ResponseParts",
        "crate::Status",
    ] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn client_tls_webpki_documents_tls_config_with_verifier() {
    let src = include_str!("../../src/tls.rs");
    assert!(
        src.contains(
            "tonic `Endpoint::tls_config_with_verifier` replaces WebPKI with a custom\n    /// rustls `ServerCertVerifier`. This constructor always verifies against\n    /// Mozilla's CA set. [`Self::from_rustls`] retains a trusted application's\n    /// configuration and verification policy; it cannot certify a custom\n    /// verifier's security. `ClientTls::native_roots` uses operating-system\n    /// roots with the `native-roots` feature, and [`Self::ca`] pins a CA.\n    /// Disabling verification is unsupported."
        ),
        "ClientTls::webpki rustdoc must distinguish WebPKI verify from tonic tls_config_with_verifier"
    );
    assert_eq!(
        src.matches("tonic `Endpoint::tls_config_with_verifier` replaces WebPKI")
            .count(),
        1,
        "ClientTls::webpki_mtls must not copy the tls_config_with_verifier comparison"
    );
}

#[test]
fn health_reporter_documents_with_disable_health_check() {
    let src = include_str!("../../src/health.rs");
    assert!(
        src.contains(
            "There is no grpc-go `WithDisableHealthCheck`: that disables LB channel\n/// health checking for all SubConns. This reporter is `grpc.health.v1`\n/// serving status; [`crate::Channel`] does not run LB health probes.\n/// Distinct from [`Self::shutdown`] (serving status, not a DialOption).\n/// Distinct from [`crate::Server::serve_with_shutdown`] (drain wait, not\n/// health probes). Distinct from [`crate::Channel::connect`] (one duplex,\n/// no SubConns)."
        ),
        "HealthReporter rustdoc must distinguish grpc.health.v1 serving status from grpc-go WithDisableHealthCheck"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithDisableHealthCheck`")
            .count(),
        1,
        "HealthReporter::shutdown must not copy the WithDisableHealthCheck comparison"
    );
}

#[test]
fn channel_config_documents_with_default_service_config() {
    let source = include_str!("../../src/config.rs");
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in ["crate::Channel", "crate::ServiceConfig"] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn channel_config_max_connection_idle_documents_with_idle_timeout() {
    let source = include_str!("../../src/config.rs");
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in [
        "Self::max_connection_age",
        "ServerConfig::max_connection_idle",
    ] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn channel_documents_with_max_call_attempts() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithMaxCallAttempts`: that caps retries and hedging\n/// per call (default 5; values below 2 become 5). Here `maxAttempts` comes\n/// from the method's `retryPolicy`/`hedgingPolicy` (values above 5 count as\n/// 5); transparent retry is at most once on top and cannot be raised.\n/// Distinct from [`Code::is_retryable`] (application retries at the call\n/// site, unbounded by this kernel)."
        ),
        "Channel rustdoc must distinguish at-most-once transparent retry from grpc-go WithMaxCallAttempts"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithMaxCallAttempts`")
            .count(),
        1,
        "Channel::connect must not copy the WithMaxCallAttempts comparison"
    );
}

#[test]
fn channel_origin_documents_with_authority() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithAuthority`: that sets `:authority` and the\n    /// TLS authentication server name. This overlay is `:authority` only.\n    /// Distinct from [`crate::ClientTls`] (SNI / certificate name). Distinct\n    /// from [`Endpoint::origin`] (URI, also `:scheme`). There is no\n    /// `CallAuthority`: interceptors cannot override `:authority` per call."
        ),
        "Channel::origin rustdoc must distinguish :authority-only overlay from grpc-go WithAuthority TLS server name"
    );
    assert!(
        src.contains(
            "[`Endpoint::origin`] takes a `Uri` and sets a logical scheme as well.\n    /// This authority-only setter preserves that logical scheme, if present;\n    /// otherwise the request scheme follows [`Self::connect_tls`] or\n    /// [`Self::https_scheme`]."
        ),
        "Channel::origin rustdoc must preserve the logical scheme from Endpoint::origin"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithAuthority`").count(),
        1,
        "Channel::authority must not copy the WithAuthority comparison"
    );
}

#[test]
fn channel_connect_with_documents_with_connect_params() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithConnectParams`: that is exponential reconnect\n    /// backoff plus `MinConnectTimeout` for creating and maintaining\n    /// connections. A dead slot is redialed on the next RPC with no\n    /// channel-level reconnect backoff. There is no `WithBackoffMaxDelay` /\n    /// `WithBackoffConfig` (deprecated aliases). Distinct from\n    /// [`Self::wait_for_ready`] (handshake retries at `[20, 40, 80, 160, 320,\n    /// 640, 1000]` ms, not channel reconnect). Distinct from\n    /// [`ChannelConfig::connect_timeout`] (max dial bound, default 20 s; not\n    /// grpc-go `MinConnectTimeout`, also default 20 s). Distinct from\n    /// transparent retry (one redial of the same RPC, not connect backoff)."
        ),
        "Channel::connect_with rustdoc must distinguish next-RPC redial from grpc-go WithConnectParams reconnect backoff"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithConnectParams`")
            .count(),
        1,
        "Channel::connect must not copy the WithConnectParams comparison"
    );
}

#[test]
fn channel_documents_with_no_proxy() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithNoProxy`: grpc-go honors `HTTPS_PROXY` by\n/// default; that DialOption disables it. TCP dials consult `HTTPS_PROXY`\n/// / `NO_PROXY` and tunnel through HTTP CONNECT; there is no per-channel\n/// proxy disable. There is no\n/// `WithLocalDNSResolution`: that resolves locally so the proxy CONNECT\n/// sees an IP. Distinct from [`Self::from_io`] (already-connected bytes,\n/// not a proxy bypass). Distinct from [`Self::connect_unix`] (filesystem\n/// path; this dialer is skipped). Distinct from\n/// [`ChannelConfig::local_address`] (source bind, not proxy)."
        ),
        "Channel rustdoc must distinguish direct TCP dial from grpc-go WithNoProxy HTTPS_PROXY"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithNoProxy`").count(),
        1,
        "Channel::connect must not copy the WithNoProxy comparison"
    );
}

#[test]
fn channel_connect_tls_documents_with_insecure() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithInsecure`: modern grpc-go `NewClient` requires\n    /// credentials (`insecure.NewCredentials()` or TLS). [`Self::connect`] is\n    /// h2c by default; TLS is this constructor. There is no\n    /// `WithTransportCredentials` DialOption (TLS is this constructor plus\n    /// [`crate::ClientTls`]). Distinct from a skip-verify constructor (there\n    /// is none). Distinct from [`Self::https_scheme`] (`from_io` label; it\n    /// does not handshake)."
        ),
        "Channel::connect_tls rustdoc must distinguish h2c-default connect from grpc-go WithInsecure credentials"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithInsecure`").count(),
        1,
        "Channel::connect_tls_with must not copy the WithInsecure comparison"
    );
}

#[test]
fn client_interceptor_documents_with_unary_interceptor() {
    let source = concat!(include_str!("../../src/interceptor.rs"),);
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in [
        "crate::Channel::intercept",
        "Interceptor",
        "ResponseInterceptor",
    ] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn channel_documents_with_default_call_options() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithDefaultCallOptions`: that is a DialOption bag of\n/// per-call options (`WaitForReady`, `MaxCallRecvMsgSize`, compressor, …)\n/// applied as channel defaults. These methods are typed overlays on this\n/// clone, not a `CallOption` list and not a DialOption. Distinct from\n/// grpc-go `WithDefaultServiceConfig` (JSON service config, not CallOptions).\n/// Distinct from [`ChannelConfig`] (handshake `Copy` fields). Distinct from\n/// [`Self::intercept`] (per-RPC mutation after connect)."
        ),
        "Channel rustdoc must distinguish typed clone overlays from grpc-go WithDefaultCallOptions bag"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithDefaultCallOptions`")
            .count(),
        1,
        "Channel::timeout must not copy the WithDefaultCallOptions comparison"
    );
}

#[test]
fn channel_send_compressed_documents_with_compressor() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithCompressor`: that is a DialOption plugging a\n    /// custom `encoding.Compressor` (deprecated; `encoding.RegisterCompressor`\n    /// is global). This overlay is gzip on or off, not a compressor plugin.\n    /// There is no `WithDecompressor` (deprecated inbound plugin). Distinct\n    /// from encodings other than gzip (`UNIMPLEMENTED`, not a plugin). Distinct\n    /// from [`Self::gzip_compression_level`] (deflate effort, not a plugin).\n    /// Distinct from grpc-go `UseCompressor` (a CallOption name, not this\n    /// overlay)."
        ),
        "Channel::send_compressed rustdoc must distinguish gzip on/off from grpc-go WithCompressor plugin"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithCompressor`").count(),
        1,
        "Channel::gzip_compression_level must not copy the WithCompressor comparison"
    );
}

#[test]
fn channel_connect_lazy_documents_with_context_dialer() {
    let src = CLIENT;
    assert!(
        src.contains(
            "There is no grpc-go `WithContextDialer`: that is a DialOption plugging a\n    /// custom `func(context.Context, string) (net.Conn, error)` that still\n    /// dials. `WithDialer` is the deprecated context-less form. The first RPC\n    /// still dials TCP `host:port`; there is no replacement hook. Distinct from\n    /// tonic `Endpoint::connect_with_connector` (tower `Service<Uri>` that still\n    /// dials). Distinct from [`Self::from_io`] (already-connected bytes; it\n    /// does not dial). Distinct from [`Self::connect_unix`] (filesystem path,\n    /// not a custom TCP dialer). Distinct from [`ChannelConfig::local_address`]\n    /// (source bind, still this kernel's TCP dialer). Distinct from grpc-go\n    /// `WithNoProxy` (proxy bypass, not a dial function). Distinct from grpc-go\n    /// `WithBlock` (handshake wait, not a dial function)."
        ),
        "Channel::connect_lazy rustdoc must distinguish kernel TCP dial from grpc-go WithContextDialer"
    );
    assert_eq!(
        src.matches("There is no grpc-go `WithContextDialer`")
            .count(),
        1,
        "Channel::from_io must not copy the WithContextDialer comparison"
    );
}

#[test]
fn client_tls_documents_with_per_rpc_credentials() {
    let source = concat!(include_str!("../../src/tls.rs"),);
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in ["Self::webpki", "Self::from_rustls"] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn server_tls_mtls_documents_client_auth_optional() {
    let src = include_str!("../../src/tls.rs");
    assert!(
        src.contains(
            "Use [`Self::optional_mtls`] for tonic-style optional client auth. This\n    /// constructor always requires a client certificate issued by that CA.\n    /// Distinct from [`Self::new`] (clients are not asked). Distinct from a\n    /// skip-verify constructor (there is none). Distinct from\n    /// [`ClientTls::ca_mtls`] / [`ClientTls::webpki_mtls`] (client presents;\n    /// this is the server require)."
        ),
        "ServerTls::mtls rustdoc must distinguish required client cert from tonic client_auth_optional"
    );
    assert_eq!(
        src.matches("Use [`Self::optional_mtls`] for tonic-style optional client auth.")
            .count(),
        1,
        "ServerTls::new must not copy the client_auth_optional comparison"
    );
}

#[test]
fn server_tls_documents_server_tls_config_timeout() {
    let src = include_str!("../../src/tls.rs");
    assert!(
        src.contains(
            "There is no tonic `ServerTlsConfig::timeout`: that is a TLS-handshake-only\n/// timeout on the tonic acceptor. This type has no timeout setter; the bound is\n/// [`crate::ServerConfig::handshake_timeout`] (20 s TLS accept and 20 s HTTP/2\n/// preface, separately). Distinct from grpc-go `ConnectionTimeout` (one 120 s\n/// deadline covering both). Distinct from [`crate::ChannelConfig::connect_timeout`]\n/// (client whole dial). Distinct from tonic `ClientTlsConfig::timeout` (client\n/// TLS handshake). Distinct from [`crate::ServerConfig::timeout`] (RPC deadline\n/// overlay)."
        ),
        "ServerTls rustdoc must distinguish sequential handshake caps from tonic ServerTlsConfig::timeout TLS-only"
    );
    assert_eq!(
        src.matches("There is no tonic `ServerTlsConfig::timeout`")
            .count(),
        1,
        "ServerTls::mtls must not copy the ServerTlsConfig::timeout comparison"
    );
}

#[test]
fn server_tls_new_documents_use_key_log() {
    let src = include_str!("../../src/tls.rs");
    assert!(
        src.contains(
            "This constructor does not enable rustls key logging; call\n    /// [`Self::key_log_file`] to opt into `SSLKEYLOGFILE` for local debugging.\n    /// Distinct from tonic `ClientTlsConfig::use_key_log` (client handshake).\n    /// Distinct from [`Self::mtls`] (client cert require) and\n    /// [`Self::optional_mtls`] (client cert requested but optional). Distinct\n    /// from a skip-verify constructor (there is none)."
        ),
        "ServerTls::new rustdoc must distinguish no key log from tonic ServerTlsConfig::use_key_log"
    );
    assert_eq!(
        src.matches("to opt into `SSLKEYLOGFILE` for local debugging.")
            .count(),
        1,
        "ServerTls::mtls must not copy the use_key_log comparison"
    );
}

#[test]
fn server_documents_trace_fn() {
    let src = concat!(
        include_str!("../../src/server.rs"),
        include_str!("../../src/server/accept.rs"),
        include_str!("../../src/server/connection.rs"),
        include_str!("../../src/server/dispatch.rs"),
        include_str!("../../src/server/drain.rs"),
        include_str!("../../src/server/router.rs"),
        include_str!("../../src/server/rpc.rs"),
    );
    assert!(
        src.contains(
            "There is no tonic `Server::trace_fn`: that intercepts inbound headers and\n/// installs a `tracing::Span` on each response future. This type has no span\n/// installer. Distinct from [`crate::Interceptor`] (envelope mutation, not a\n/// span). Distinct from grpc.stats `Handler` (Begin/End/payload). Distinct from\n/// binary logging (`grpc.binarylog.v1`). Distinct from OpenTelemetry. Distinct\n/// from tonic `Server::layer` (tower)."
        ),
        "Server rustdoc must distinguish no span installer from tonic Server::trace_fn"
    );
    assert_eq!(
        src.matches("There is no tonic `Server::trace_fn`").count(),
        1,
        "Router must not copy the Server::trace_fn comparison"
    );
}

#[test]
fn client_tls_ca_documents_assume_http2() {
    let src = include_str!("../../src/tls.rs");
    assert!(
        src.contains(
            "There is no tonic `ClientTlsConfig::assume_http2`: that skips ALPN and\n    /// still treats the socket as HTTP/2. This constructor always requires ALPN\n    /// `h2` after handshake. Distinct from [`crate::Channel::connect`] (h2c, no\n    /// TLS). Distinct from grpc-web / HTTP/1.1 (not prior-knowledge HTTP/2 on\n    /// TLS). Distinct from [`crate::ServerTls`] (server ALPN require; this is\n    /// the client require). Distinct from a skip-verify constructor (there is\n    /// none)."
        ),
        "ClientTls::ca rustdoc must distinguish required ALPN h2 from tonic ClientTlsConfig::assume_http2"
    );
    assert_eq!(
        src.matches("There is no tonic `ClientTlsConfig::assume_http2`")
            .count(),
        1,
        "ClientTls::webpki must not copy the assume_http2 comparison"
    );
}

#[test]
fn channel_config_connect_timeout_documents_every_call_shape() {
    let source = include_str!("../../src/config.rs");
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in [
        "crate::Channel",
        "crate::ServiceConfig",
        "Self::tcp_keepalive",
        "Self::keep_alive_interval",
        "Self::max_concurrent_rpcs",
    ] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn server_and_router_config_document_every_call_shape() {
    let source = concat!(
        include_str!("../../src/server.rs"),
        include_str!("../../src/server/accept.rs"),
        include_str!("../../src/server/connection.rs"),
        include_str!("../../src/server/dispatch.rs"),
        include_str!("../../src/server/drain.rs"),
        include_str!("../../src/server/router.rs"),
        include_str!("../../src/server/rpc.rs"),
    );
    let docs = source
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            line.strip_prefix("///")
                .or_else(|| line.strip_prefix("//!"))
        })
        .collect::<String>();
    for api in [
        "Self::max_send_buffer_size",
        "Self::max_concurrent_rpcs",
        "Self::serve_with_shutdown",
    ] {
        assert!(
            docs.contains(&format!("[`{api}`]")),
            "missing API link: {api}"
        );
    }
}

#[test]
fn request_deadline_documents_every_transport() {
    let src = include_str!("../../src/request.rs");
    assert!(
        src.contains(
            "onto a downstream call preserves the remaining budget. Stamped on\n    /// every call shape, including over TLS, mTLS, Unix, and\n    /// [`crate::Channel::from_io`]. The Instant elapses while the handler\n    /// runs; [`Self::timeout`] stays the duration stamped at dispatch."
        ),
        "Request::deadline must name every transport and that the Instant elapses"
    );
    assert!(
        src.contains(
            "Passing `false` opts out of a later [`crate::Server::send_compressed`]\n    /// overlay on every call shape, including over TLS, mTLS, Unix, and\n    /// [`crate::Channel::from_io`]."
        ),
        "Response::set_compress must name handler opt-out of send_compressed on every transport"
    );
    assert!(
        src.contains(
            "Passing `false` opts out of a later [`crate::Channel::send_compressed`]\n    /// overlay on every call shape, including over TLS, mTLS, Unix, and\n    /// [`crate::Channel::from_io`]."
        ),
        "Request::set_compress must name call-site opt-out of send_compressed on every transport"
    );
    assert!(
        src.contains(
            "A default server (no [`crate::Server::send_compressed`])\n    /// leaves this `None` on every call shape, including over TLS, mTLS, Unix,\n    /// and [`crate::Channel::from_io`]."
        ),
        "Response::encoding must name default identity on every transport"
    );
    assert!(
        src.contains(
            "A `-bin` trailer must not appear as a header, including over TLS,\n    /// mTLS, Unix, and [`crate::Channel::from_io`]."
        ),
        "Response::trailers rustdoc must name -bin trailers on every transport"
    );
    assert!(
        src.contains("They are not headers and they are not\n    /// on the wire. Distinct from [`Self::metadata`]."),
        "Response::extensions must distinguish local typed context from metadata"
    );
    assert!(
        src.contains("A received reply starts empty: the peer\n    /// cannot insert here."),
        "Response::extensions must name that a received reply starts empty"
    );
    assert!(
        src.contains(
            "A [`crate::ResponseInterceptor`]\n    /// can read this map and stamp [`Self::metadata`] that does go on the\n    /// wire."
        ),
        "Response::extensions must name ResponseInterceptor as the wire stamp"
    );
    assert!(
        src.contains("A [`crate::Channel::on_response`] hook can insert after a"),
        "Response::extensions must name Channel::on_response as the receive-side insert"
    );
    assert!(
        src.contains(
            "stays live until that drain, including over TLS, mTLS, Unix, and\n    /// [`crate::Server::serve_connection`]."
        ),
        "Request::cancelled must name spawned producer drain on every transport"
    );
    assert!(
        src.contains("settles, including over TLS, mTLS, Unix, and [`crate::Channel::from_io`]."),
        "CallHandle rustdoc must name cancel_after_begin on every transport"
    );
}
