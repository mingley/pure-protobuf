//! SPIFFE trust bundles (A87), revocation lists (A69), handshake reports
//! (A118) and TLS files that change while in use, over loopback. Mostly the
//! cases that must fail.

#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use common::{Echo, ServerGuard, req};
use pbrs_grpc::hello::{GreeterClient, GreeterServer};
use pbrs_grpc::{
    Channel, ChannelConfig, ClientTls, ClientTlsBuilder, Code, CrlProvider, DirectoryCrlProvider,
    Identity, Request, RevocationPolicy, Router, ServerConfig, ServerTls, SpiffeBundleMap,
    StaticCrlProvider, Status, TlsHandshakeEvent, TlsHandshakeResult,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tokio::net::TcpListener;

macro_rules! file {
    ($name:literal) => {
        include_str!(concat!("tls_data/workload/", $name))
    };
}

const CA_A: &str = file!("ca-a.crt");
const CA_B: &str = file!("ca-b.crt");
const KEY: &str = file!("leaf.key");
const APP_A: &str = file!("app-a.crt");
const APP_B: &str = file!("app-b.crt");
const NONE: &str = file!("a-none.crl");
const REVOKES_APP: &str = file!("a-revokes-app.crl");
const ID_A: &str = "spiffe://a.example/app";

const OK: Code = Code::Ok;
const REFUSED: Code = Code::Unauthenticated;

/// A bundle map in which each domain has one certificate.
fn bundles(domains: &[(&str, &str)]) -> String {
    let domains: serde_json::Map<_, _> = domains
        .iter()
        .map(|(domain, pem)| {
            let der: String = pem.lines().filter(|l| !l.starts_with('-')).collect();
            let key = serde_json::json!({"kty": "EC", "use": "x509-svid", "x5c": [der]});
            let bundle = serde_json::json!({"spiffe_sequence": 1, "keys": [key]});
            ((*domain).to_owned(), bundle)
        })
        .collect();
    serde_json::json!({"trust_domains": domains}).to_string()
}

fn both() -> SpiffeBundleMap {
    let json = bundles(&[("a.example", CA_A), ("b.example", CA_B)]);
    SpiffeBundleMap::from_json(json.as_bytes()).expect("bundles")
}

fn identity(certificate: &str) -> Identity {
    Identity::from_pem(certificate, KEY).expect("identity")
}

fn client() -> ClientTlsBuilder {
    ClientTls::builder("localhost")
}

/// Files that a test can replace. Deleted at the end.
struct Files(PathBuf);

impl Files {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("pbrs-tls-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).expect("mkdir");
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, contents: &str) {
        // Replaced in one step, as every reader of such files requires.
        let mut new = self.0.clone().into_os_string();
        new.push("-new");
        std::fs::write(&new, contents).expect("write");
        std::fs::rename(&new, self.path(name)).expect("rename");
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

struct Served {
    address: String,
    _guard: ServerGuard,
}

async fn serve(tls: ServerTls) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address").to_string();
    let config = ServerConfig::default().handshake_timeout(Duration::from_millis(500));
    let guard = ServerGuard(tokio::spawn(async move {
        Router::new()
            .config(config)
            .add_service(GreeterServer::new(Echo))
            .serve_tls_with_shutdown(listener, std::future::pending(), tls)
            .await
            .ok();
    }));
    Served {
        address,
        _guard: guard,
    }
}

/// Connect anew and make a call.
async fn call(server: &Served, tls: &ClientTls) -> Code {
    let attempt = async {
        let channel = Channel::connect_tls(server.address.as_str(), tls.clone()).await?;
        GreeterClient::new(channel)
            .say_hello(Request::new(req("x")))
            .await
    };
    match attempt.await {
        Ok(_) => Code::Ok,
        // A server that refuses the client can close before the alert is read.
        Err(status) if status.code() == Code::Unavailable => {
            assert!(!status.message().contains("TLS files"), "{status}");
            REFUSED
        }
        Err(status) => status.code(),
    }
}

/// Whether `client` accepts a server that presents `certificate`.
async fn accepts_server(certificate: &str, tls: ClientTlsBuilder) -> Code {
    let tls = tls.build().await.expect("client");
    let server = serve(ServerTls::new(identity(certificate)).expect("server")).await;
    call(&server, &tls).await
}

/// Whether `server` accepts a client that presents `certificate`.
async fn accepts_client(server: &Served, certificate: &str) -> Code {
    let tls = client().ca(CA_A).identity(identity(certificate));
    call(server, &tls.build().await.expect("client")).await
}

#[tokio::test]
async fn a_client_trusts_each_domain_with_its_own_certificates_only() {
    let only_a = SpiffeBundleMap::from_json(bundles(&[("a.example", CA_A)]).as_bytes()).unwrap();
    let nobody = SpiffeBundleMap::from_json(br#"{"trust_domains": {}}"#).unwrap();
    let cases = [
        ("same domain", APP_A, both(), OK),
        ("other domain", APP_B, both(), OK),
        (
            "through an intermediate",
            file!("below-middle.crt"),
            both(),
            OK,
        ),
        (
            "signed by the wrong domain",
            file!("forged-a.crt"),
            both(),
            REFUSED,
        ),
        ("unknown domain", APP_B, only_a, REFUSED),
        ("empty map", APP_A, nobody, REFUSED),
        ("two URIs", file!("two-ids.crt"), both(), REFUSED),
        ("no URI", file!("no-id.crt"), both(), REFUSED),
        ("not a SPIFFE URI", file!("other-uri.crt"), both(), REFUSED),
        ("no DNS name", file!("no-dns.crt"), both(), REFUSED),
        ("expired", file!("expired.crt"), both(), REFUSED),
    ];
    for (case, certificate, map, want) in cases {
        let got = accepts_server(certificate, client().spiffe_bundles(map)).await;
        assert_eq!(got, want, "{case}");
    }
    // The control for "expired" and "two URIs": only those faults matter.
    assert_eq!(
        accepts_server(file!("two-ids.crt"), client().ca(CA_A)).await,
        OK
    );
}

#[tokio::test]
async fn an_expected_id_stands_in_for_the_server_name() {
    let id = |id: &str| client().spiffe_bundles(both()).spiffe_id(id);
    let nameless = file!("no-dns.crt");
    assert_eq!(accepts_server(nameless, id(ID_A)).await, OK);
    let either = id("spiffe://b.example/app").spiffe_id(ID_A);
    assert_eq!(accepts_server(nameless, either).await, OK);
    for other in [
        "spiffe://a.example/ap",
        "spiffe://a.example",
        "spiffe://b.example/app",
    ] {
        assert_eq!(
            accepts_server(nameless, id(other)).await,
            REFUSED,
            "{other}"
        );
    }
    // The ID does not replace the chain.
    assert_eq!(
        accepts_server(file!("forged-a.crt"), id(ID_A)).await,
        REFUSED
    );
    // With a plain CA the ID must be the only one, too.
    let plain = client().ca(CA_A).spiffe_id(ID_A);
    assert_eq!(accepts_server(file!("two-ids.crt"), plain).await, REFUSED);
}

#[tokio::test]
async fn a_server_checks_clients_against_bundles() {
    let tls = ServerTls::builder()
        .identity(identity(APP_A))
        .client_spiffe_bundles(both());
    let server = serve(tls.build().await.expect("server")).await;
    for (certificate, want) in [
        (APP_A, OK),
        (APP_B, OK),
        (file!("forged-a.crt"), REFUSED),
        (file!("two-ids.crt"), REFUSED),
        (file!("no-id.crt"), REFUSED),
        (file!("expired.crt"), REFUSED),
    ] {
        assert_eq!(accepts_client(&server, certificate).await, want);
    }
    let anonymous = client().ca(CA_A).build().await.expect("client");
    assert_eq!(call(&server, &anonymous).await, REFUSED);

    let tls = ServerTls::builder()
        .identity(identity(APP_A))
        .client_spiffe_bundles(both())
        .client_spiffe_id(ID_A)
        .client_certificate_optional();
    let server = serve(tls.build().await.expect("server")).await;
    assert_eq!(call(&server, &anonymous).await, OK);
    assert_eq!(accepts_client(&server, APP_A).await, OK);
    assert_eq!(accepts_client(&server, APP_B).await, REFUSED);
}

#[tokio::test]
async fn a_damaged_bundle_file_keeps_the_last_good_one() {
    let files = Files::new("bundles");
    files.write("map", &bundles(&[("b.example", CA_B)]));
    let tls = client()
        .spiffe_bundles_file(files.path("map"))
        .refresh_interval(Duration::ZERO)
        .build()
        .await
        .expect("client");
    let server = serve(ServerTls::new(identity(APP_A)).expect("server")).await;
    assert_eq!(call(&server, &tls).await, REFUSED);
    files.write("map", &bundles(&[("a.example", CA_A)]));
    assert_eq!(call(&server, &tls).await, OK);
    let one_bad_entry = bundles(&[("a.example", CA_B), ("Bad Domain", CA_A)]);
    for damage in ["", "{}", "{\"trust_domains\": []}", &one_bad_entry] {
        files.write("map", damage);
        assert_eq!(call(&server, &tls).await, OK, "{damage:?}");
    }
    std::fs::remove_file(files.path("map")).expect("remove");
    assert_eq!(call(&server, &tls).await, OK, "missing file");
    // An empty map is valid, so it takes effect.
    files.write("map", r#"{"trust_domains": {}}"#);
    assert_eq!(call(&server, &tls).await, REFUSED);

    // There is nothing to fall back on at the start.
    files.write("map", "{}");
    let tls = client().spiffe_bundles_file(files.path("map"));
    let error = tls.build().await.expect_err("no bundles");
    assert_eq!(error.code(), Code::Unavailable, "{error}");
}

#[tokio::test]
async fn certificates_change_without_a_restart() {
    let files = Files::new("rotation");
    files.write("cert", APP_A);
    files.write("key", KEY);
    files.write("clients", CA_B);
    let tls = ServerTls::builder()
        .identity_files(files.path("cert"), files.path("key"))
        .client_ca_file(files.path("clients"))
        .refresh_interval(Duration::ZERO)
        .build()
        .await
        .expect("server");
    let server = serve(tls).await;
    files.write("own", APP_B);
    files.write("own-key", KEY);
    let connect = async |ca: &str| {
        let tls = client()
            .ca(ca)
            .identity_files(files.path("own"), files.path("own-key"))
            .refresh_interval(Duration::ZERO);
        tls.build().await.expect("client")
    };
    let expects_a = connect(CA_A).await;
    let expects_b = connect(CA_B).await;
    assert_eq!(call(&server, &expects_a).await, OK);
    assert_eq!(call(&server, &expects_b).await, REFUSED);

    // Half of a rotation leaves the old pair in place, and what else changed
    // still takes effect: here, who may connect.
    files.write("key", file!("rotated.key"));
    files.write("clients", CA_A);
    assert_eq!(call(&server, &expects_a).await, REFUSED);
    // The client changes its own certificate as well.
    files.write("own", APP_A);
    assert_eq!(call(&server, &expects_a).await, OK);

    files.write("key", KEY);
    files.write("cert", APP_B);
    assert_eq!(call(&server, &expects_a).await, REFUSED);
    assert_eq!(call(&server, &expects_b).await, OK);
}

#[tokio::test]
async fn files_are_not_read_before_they_age() {
    let files = Files::new("interval");
    files.write("ca", CA_A);
    let tls = client()
        .ca_file(files.path("ca"))
        .refresh_interval(Duration::from_secs(3600))
        .build()
        .await
        .expect("client");
    files.write("ca", CA_B);
    let server = serve(ServerTls::new(identity(APP_A)).expect("server")).await;
    assert_eq!(call(&server, &tls).await, OK);
}

#[tokio::test]
async fn revocation_fails_closed_unless_told_otherwise() {
    let strict = RevocationPolicy::new();
    let open = strict.allow_undetermined(true);
    let stale = strict.allow_expired_crls(true);
    let middle = file!("middle-none.crl");
    let below = file!("below-middle.crt");
    let cases: [(&str, &str, &[&str], RevocationPolicy, Code); 16] = [
        ("listed as good", APP_A, &[NONE], strict, OK),
        ("revoked", APP_A, &[REVOKES_APP], strict, REFUSED),
        (
            "revoked, failing open",
            APP_A,
            &[REVOKES_APP],
            open,
            REFUSED,
        ),
        ("no list", APP_A, &[], strict, REFUSED),
        ("no list, failing open", APP_A, &[], open, OK),
        (
            "a list of someone else",
            APP_A,
            &[file!("b-none.crl")],
            strict,
            REFUSED,
        ),
        (
            "expired list",
            APP_A,
            &[file!("a-expired.crl")],
            strict,
            REFUSED,
        ),
        (
            "expired list, failing open",
            APP_A,
            &[file!("a-expired.crl")],
            open,
            REFUSED,
        ),
        (
            "expired list allowed",
            APP_A,
            &[file!("a-expired.crl")],
            stale,
            OK,
        ),
        // The certificate it revokes stays revoked.
        (
            "revoked by an expired list",
            file!("rotated-a.crt"),
            &[file!("a-expired.crl")],
            stale,
            REFUSED,
        ),
        (
            "signed by an impostor",
            APP_A,
            &[file!("a-impostor.crl")],
            strict,
            REFUSED,
        ),
        (
            "signed by an impostor, failing open",
            APP_A,
            &[file!("a-impostor.crl")],
            open,
            REFUSED,
        ),
        ("both issuers listed", below, &[NONE, middle], strict, OK),
        ("leaf's issuer unlisted", below, &[NONE], strict, REFUSED),
        (
            "intermediate revoked",
            below,
            &[file!("a-revokes-middle.crl"), middle],
            strict,
            REFUSED,
        ),
        // The later of two lists counts, in either order.
        ("two lists", APP_A, &[REVOKES_APP, NONE], strict, REFUSED),
    ];
    for (case, certificate, lists, policy, want) in cases {
        let crls = Arc::new(StaticCrlProvider::new(lists).expect("lists"));
        let tls = client()
            .ca(CA_A)
            .crls(crls, policy)
            .build()
            .await
            .expect("client");
        let key = if certificate == file!("rotated-a.crt") {
            file!("rotated.key")
        } else {
            KEY
        };
        let identity = Identity::from_pem(certificate, key).expect("identity");
        let server = serve(ServerTls::new(identity).expect("server")).await;
        assert_eq!(call(&server, &tls).await, want, "{case}");
    }
    let error = StaticCrlProvider::new([NONE, "nonsense"]).expect_err("not a list");
    assert_eq!(error.code(), Code::InvalidArgument);
}

/// An issuer may split its list by scope, here into leaves and authorities.
#[tokio::test]
async fn lists_of_one_issuer_with_different_scopes_all_count() {
    macro_rules! part {
        ($name:literal) => {
            include_str!(concat!("tls_data/partitioned/", $name))
        };
    }
    let (leaves, authorities) = (part!("leaves.crl"), part!("authorities.crl"));
    let later = part!("more-leaves.crl");
    let files = Files::new("scopes");
    files.write("leaves", leaves);
    files.write("authorities", authorities);
    let providers: [Arc<dyn CrlProvider>; 4] = [
        Arc::new(StaticCrlProvider::new([leaves, authorities]).expect("lists")),
        Arc::new(StaticCrlProvider::new([authorities, leaves]).expect("lists")),
        Arc::new(StaticCrlProvider::new([leaves, later]).expect("lists")),
        Arc::new(
            DirectoryCrlProvider::builder(files.path(""))
                .start()
                .expect("crls"),
        ),
    ];
    let strict = RevocationPolicy::new();
    for crls in providers {
        for (policy, certificate, want) in [
            (strict, part!("good.crt"), OK),
            (strict, part!("revoked.crt"), REFUSED),
            (
                strict.allow_undetermined(true),
                part!("revoked.crt"),
                REFUSED,
            ),
        ] {
            let tls = client()
                .ca(part!("ca.crt"))
                .crls(Arc::clone(&crls), policy)
                .build()
                .await
                .expect("client");
            let identity = Identity::from_pem(certificate, part!("leaf.key")).expect("identity");
            let server = serve(ServerTls::new(identity).expect("server")).await;
            assert_eq!(call(&server, &tls).await, want, "{policy:?}");
        }
    }
}

#[tokio::test]
async fn a_server_checks_revocation_on_every_connection() {
    let files = Files::new("server-crls");
    files.write("a", NONE);
    let crls = DirectoryCrlProvider::builder(files.path(""))
        .refresh_interval(Duration::from_millis(20))
        .start()
        .expect("crls");
    let tls = ServerTls::builder()
        .identity(identity(APP_A))
        .client_spiffe_bundles(both())
        .crls(Arc::new(crls), RevocationPolicy::new());
    let server = serve(tls.build().await.expect("server")).await;
    // One configuration, so that it would resume if the server let it.
    let tls = client().ca(CA_A).identity(identity(APP_A));
    let tls = tls.build().await.expect("client");
    assert_eq!(call(&server, &tls).await, OK);
    assert_eq!(call(&server, &tls).await, OK);
    files.write("a", REVOKES_APP);
    tokio::time::timeout(Duration::from_secs(20), async {
        while call(&server, &tls).await == OK {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the revocation takes effect");
}

/// Refresh often, and get every error report.
fn watched(files: &Files) -> (DirectoryCrlProvider, mpsc::Receiver<Status>) {
    let (errors, reported) = mpsc::channel();
    let provider = DirectoryCrlProvider::builder(files.path(""))
        .refresh_interval(Duration::from_millis(20))
        .on_error(move |error| {
            errors.send(error.clone()).ok();
            panic!("a callback that panics does not stop the refresh");
        })
        .start()
        .expect("provider");
    (provider, reported)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crl_directory_keeps_what_it_cannot_read_again() {
    let files = Files::new("directory");
    files.write("one", NONE);
    files.write("two", file!("b-none.crl"));
    std::fs::create_dir(files.path("nested")).expect("mkdir");
    let (provider, reported) = watched(&files);
    let provider = Arc::new(provider);
    let a = serve(ServerTls::new(identity(APP_A)).expect("server")).await;
    let b = serve(ServerTls::new(identity(APP_B)).expect("server")).await;
    let tls = client()
        .spiffe_bundles(both())
        .crls(
            Arc::clone(&provider) as Arc<dyn CrlProvider>,
            RevocationPolicy::new(),
        )
        .build()
        .await
        .expect("client");
    let until = async |server: &Served, want: Code| {
        tokio::time::timeout(Duration::from_secs(20), async {
            while call(server, &tls).await != want {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("refreshed");
    };
    assert_eq!(call(&a, &tls).await, OK);
    assert_eq!(call(&b, &tls).await, OK);
    assert!(reported.try_recv().is_err(), "everything was readable");

    // The damaged file's list stays, and the other file is still updated.
    files.write("two", "damaged");
    files.write("three", "also damaged");
    let error = reported
        .recv_timeout(Duration::from_secs(20))
        .expect("report");
    assert!(
        error.message().contains("two") || error.message().contains("three"),
        "{error}"
    );
    files.write("one", REVOKES_APP);
    until(&a, REFUSED).await;
    assert_eq!(call(&b, &tls).await, OK);

    // Once all can be read, a list that is gone is dropped.
    std::fs::remove_file(files.path("three")).expect("remove");
    std::fs::remove_file(files.path("two")).expect("remove");
    until(&b, REFUSED).await;
    // One report for one reading, however many files failed.
    while reported.try_recv().is_ok() {}
    std::fs::remove_dir_all(files.path("")).expect("remove");
    let error = reported
        .recv_timeout(Duration::from_secs(20))
        .expect("report");
    assert_eq!(error.code(), Code::Unavailable);
    assert_eq!(
        call(&a, &tls).await,
        REFUSED,
        "the revocation is remembered"
    );

    // Dropping the last user ends the refresh, which drops the callback.
    drop((provider, tls));
    let ended = tokio::task::spawn_blocking(move || {
        while reported.recv_timeout(Duration::from_secs(20)).is_ok() {}
        matches!(reported.try_recv(), Err(mpsc::TryRecvError::Disconnected))
    });
    assert!(ended.await.expect("join"), "the thread stopped");
}

#[tokio::test]
async fn a_missing_crl_directory_is_reported_and_fails_closed() {
    let files = Files::new("missing");
    std::fs::remove_dir_all(files.path("")).expect("remove");
    let (provider, reported) = watched(&files);
    assert!(
        reported.try_recv().is_ok(),
        "reported before start returned"
    );
    let tls = client()
        .ca(CA_A)
        .crls(Arc::new(provider), RevocationPolicy::new());
    assert_eq!(accepts_server(APP_A, tls).await, REFUSED);
    let zero = DirectoryCrlProvider::builder("/").refresh_interval(Duration::ZERO);
    assert_eq!(zero.start().unwrap_err().code(), Code::InvalidArgument);
}

#[tokio::test]
async fn settings_that_cannot_be_enforced_are_errors() {
    let own = || ServerTls::builder().identity(identity(APP_A));
    let none = || Arc::new(StaticCrlProvider::new([NONE]).expect("list"));
    let servers = [
        ("no identity", ServerTls::builder().client_ca(CA_A)),
        ("optional without a CA", own().client_certificate_optional()),
        ("ID without a CA", own().client_spiffe_id(ID_A)),
        (
            "lists without a CA",
            own().crls(none(), RevocationPolicy::new()),
        ),
        (
            "two sources",
            own().client_ca(CA_A).client_spiffe_bundles(both()),
        ),
        ("not a CA", own().client_ca("")),
        (
            "bad ID",
            own()
                .client_ca(CA_A)
                .client_spiffe_id("spiffe://A.example/app"),
        ),
    ];
    for (case, server) in servers {
        let error = server.build().await.expect_err(case);
        assert_eq!(error.code(), Code::InvalidArgument, "{case}: {error}");
    }
    let clients = [
        ("two sources", client().ca(CA_A).ca_file("ca")),
        (
            "bad ID",
            client().ca(CA_A).spiffe_id("https://a.example/app"),
        ),
        ("bad name", ClientTls::builder("not a name").ca(CA_A)),
    ];
    for (case, client) in clients {
        let error = client.build().await.expect_err(case);
        assert_eq!(error.code(), Code::InvalidArgument, "{case}: {error}");
    }
}

type Events = mpsc::Receiver<TlsHandshakeEvent>;

fn events() -> (impl Fn(&TlsHandshakeEvent) + Send + Sync + 'static, Events) {
    let (sender, receiver) = mpsc::channel();
    (
        move |event: &TlsHandshakeEvent| {
            sender.send(event.clone()).ok();
        },
        receiver,
    )
}

async fn next(events: &Events) -> TlsHandshakeEvent {
    for _ in 0..1000 {
        if let Ok(event) = events.try_recv() {
            return event;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no handshake was reported");
}

#[tokio::test]
async fn reports_say_why_a_handshake_failed_on_both_ends() {
    use TlsHandshakeResult as R;
    let (observer, server_events) = events();
    let tls = ServerTls::builder()
        .identity(identity(APP_A))
        .client_ca(CA_A)
        .build()
        .await
        .expect("server")
        .observe_handshakes(observer);
    let server = serve(tls).await;
    let good = || client().ca(CA_A).identity(identity(APP_A));
    let revoked = Arc::new(StaticCrlProvider::new([REVOKES_APP]).expect("list"));
    let other_name = ClientTls::builder("other.example").ca(CA_A);
    let cases = [
        ("good", good(), R::Success, R::Success),
        (
            "wrong CA",
            client().ca(CA_B),
            R::CertificateAuthorityInvalid,
            R::CertificateAuthorityInvalid,
        ),
        (
            "revoked",
            client().ca(CA_A).crls(revoked, RevocationPolicy::new()),
            R::CertificateRevoked,
            R::CertificateRevoked,
        ),
        (
            "wrong name",
            other_name,
            R::CertificateHostnameMismatch,
            // The alert does not carry this reason.
            R::CertificateVerificationFailed,
        ),
    ];
    for (case, tls, at_client, at_server) in cases {
        let (observer, client_events) = events();
        let tls = tls
            .build()
            .await
            .expect("client")
            .observe_handshakes(observer);
        let ok = call(&server, &tls).await == OK;
        assert_eq!(ok, at_client == R::Success, "{case}");
        let seen = next(&client_events).await;
        assert_eq!(seen.result, at_client, "{case}: {seen:?}");
        assert_eq!(seen.error.is_none(), ok, "{case}");
        assert_eq!(seen.resumed, ok.then_some(false), "{case}");
        assert_eq!(seen.target.as_deref(), Some(server.address.as_str()));
        assert!(seen.tcp.remote_addr.is_some());
        let seen = next(&server_events).await;
        assert_eq!(seen.result, at_server, "{case}: {seen:?}");
        assert_eq!(seen.target, None);
    }

    // The client finishes first, and this server then refuses its certificate.
    let (observer, client_events) = events();
    let tls = client().ca(CA_A).identity(identity(file!("expired.crt")));
    let tls = tls
        .build()
        .await
        .expect("client")
        .observe_handshakes(observer);
    assert_eq!(call(&server, &tls).await, REFUSED);
    let seen = next(&server_events).await;
    assert_eq!(seen.result, R::CertificateExpired, "{seen:?}");
    drop(client_events);

    // A peer that leaves, and one that says nothing until the time is up.
    let tcp = tokio::net::TcpStream::connect(&server.address)
        .await
        .expect("tcp");
    drop(tcp);
    assert_eq!(next(&server_events).await.result, R::PeerConnectionClosed);
    let _silent = tokio::net::TcpStream::connect(&server.address)
        .await
        .expect("tcp");
    assert_eq!(next(&server_events).await.result, R::HandshakeTimeout);
    assert!(server_events.try_recv().is_err(), "each is reported once");
}

#[tokio::test]
async fn a_client_reports_a_server_that_never_answers() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address").to_string();
    let count = Arc::new(AtomicUsize::new(0));
    let (observer, seen) = events();
    let tls = client().ca(CA_A).build().await.expect("client");
    let other = Arc::clone(&count);
    let tls = tls
        .observe_handshakes(observer)
        .observe_handshakes(move |_| {
            other.fetch_add(1, Ordering::SeqCst);
        });
    // Giving up early is no result of the handshake.
    let dial = Channel::connect_tls(address.as_str(), tls.clone());
    tokio::time::timeout(Duration::from_millis(50), dial)
        .await
        .expect_err("silent server");
    assert!(seen.try_recv().is_err());
    let config = ChannelConfig::default().connect_timeout(Duration::from_millis(200));
    let error = Channel::connect_tls_with(address.as_str(), config, tls)
        .await
        .expect_err("silent");
    assert_eq!(error.code(), Code::Unavailable, "{error}");
    assert_eq!(
        next(&seen).await.result,
        TlsHandshakeResult::HandshakeTimeout
    );
    assert_eq!(count.load(Ordering::SeqCst), 1, "observers add up");
}
