//! TLS that a cluster asks for (A29, A65, A82, A101).
//!
//! A cluster names certificate providers from the bootstrap document and says
//! which names a backend's certificate may carry. A setting that cannot be
//! honored rejects the cluster. Dropping it would accept backends that the
//! control plane meant to exclude.

use super::bootstrap::XdsBootstrap;
use super::proto::envoy::config::core::v3 as core_pb;
use super::proto::envoy::extensions::transport_sockets::tls::v3 as tls_pb;
use super::resource::{
    Invalid, TextMatcher, TextPattern, decode, parse_text_matcher, text, url_is,
};
use crate::short_lock::Mutex;
use crate::status::Status;
use crate::tls::{self, ClientTls, Identity, ServerTls};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, DnsName, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// TLS settings of one cluster.
#[derive(Debug, PartialEq)]
pub(super) struct Security {
    roots: Roots,
    /// Provider of the certificate this client presents.
    identity: Option<String>,
    sni: Option<String>,
    names: Names,
}

#[derive(Debug, PartialEq)]
enum Roots {
    Provider(String),
    System,
}

/// Which certificates are acceptable, once the chain is.
#[derive(Debug, PartialEq)]
enum Names {
    /// Any that the configured CA issued.
    Any,
    /// One DNS name must cover this host.
    Host(String),
    /// At least one name must match at least one rule.
    Match(Vec<NameMatcher>),
}

#[derive(Debug, PartialEq)]
struct NameMatcher {
    /// Tag of the only kind of name this rule reads. `None` reads all.
    kind: Option<u8>,
    rule: TextMatcher,
}

const EMAIL: u8 = 0x81;
const DNS: u8 = 0x82;
const URI: u8 = 0x86;
const IP: u8 = 0x87;

/// Read a cluster's `transport_socket`. `dns_host` is the host of a
/// LOGICAL_DNS cluster.
pub(super) fn parse(
    socket: &core_pb::TransportSocket,
    dns_host: Option<&str>,
) -> Result<Security, Invalid> {
    const KIND: &str = "envoy.extensions.transport_sockets.tls.v3.UpstreamTlsContext";
    let any = socket.typed_config();
    let url = text(any.type_url());
    if url.rsplit('/').next() != Some(KIND) {
        return Err(format!("unsupported transport_socket type {url:?}"));
    }
    let context: tls_pb::UpstreamTlsContext = decode(&any, "UpstreamTlsContext")?;
    if !context.has_common_tls_context() {
        return Err("UpstreamTlsContext has no common_tls_context".to_owned());
    }
    let Common {
        identity,
        roots,
        names: rules,
    } = parse_common(&context.common_tls_context())?;
    let roots = roots.ok_or("TLS settings name no source of root certificates")?;

    let mut sni = Some(text(context.sni())).filter(|name| !name.is_empty());
    if context.auto_host_sni() {
        // The name of an EDS endpoint is not read, so `sni` applies there.
        sni = dns_host.map(str::to_owned).or(sni);
    }
    if let Some(name) = &sni {
        if name.len() > 255 || DnsName::try_from(name.as_str()).is_err() {
            return Err(format!("sni {name:?} is not a DNS name"));
        }
    }
    let names = match &sni {
        Some(host) if context.auto_sni_san_validation() => Names::Host(host.clone()),
        _ if !rules.is_empty() => Names::Match(rules),
        _ if context.auto_sni_san_validation() => {
            return Err("auto_sni_san_validation needs an sni".to_owned());
        }
        // Every public site has a certificate that the system trusts.
        _ if roots == Roots::System => {
            return Err(
                "system_root_certs needs match_subject_alt_names or auto_sni_san_validation"
                    .to_owned(),
            );
        }
        _ => Names::Any,
    };
    Ok(Security {
        roots,
        identity,
        sni,
        names,
    })
}

/// What both ends of a connection read from a `CommonTlsContext`.
struct Common {
    identity: Option<String>,
    roots: Option<Roots>,
    names: Vec<NameMatcher>,
}

fn parse_common(common: &tls_pb::CommonTlsContext) -> Result<Common, Invalid> {
    if common.has_tls_params() {
        return Err("tls_params is not supported".to_owned());
    }
    if common.has_custom_handshaker() {
        return Err("custom_handshaker is not supported".to_owned());
    }
    if common.has_validation_context_sds_secret_config() {
        return Err("validation_context_sds_secret_config is not supported".to_owned());
    }

    // Each setting has a current field and a deprecated one that older
    // control planes still send.
    let identity = if common.has_tls_certificate_provider_instance() {
        Some(text(
            common.tls_certificate_provider_instance().instance_name(),
        ))
    } else if common.has_tls_certificate_certificate_provider_instance() {
        Some(text(
            common
                .tls_certificate_certificate_provider_instance()
                .instance_name(),
        ))
    } else if !common.tls_certificates().is_empty()
        || !common.tls_certificate_sds_secret_configs().is_empty()
    {
        return Err("certificates must come from a certificate provider".to_owned());
    } else {
        None
    };

    let combined = common.combined_validation_context();
    let context_rules = if common.has_validation_context() {
        common.validation_context()
    } else {
        combined.default_validation_context()
    };
    let roots = if context_rules.has_ca_certificate_provider_instance() {
        Some(Roots::Provider(text(
            context_rules
                .ca_certificate_provider_instance()
                .instance_name(),
        )))
    } else if context_rules.has_system_root_certs() {
        Some(Roots::System)
    } else if combined.has_validation_context_certificate_provider_instance() {
        Some(Roots::Provider(text(
            combined
                .validation_context_certificate_provider_instance()
                .instance_name(),
        )))
    } else if common.has_validation_context_certificate_provider_instance() {
        Some(Roots::Provider(text(
            common
                .validation_context_certificate_provider_instance()
                .instance_name(),
        )))
    } else {
        None
    };
    Ok(Common {
        identity,
        roots,
        names: parse_names(&context_rules)?,
    })
}

fn parse_names(rules: &tls_pb::CertificateValidationContext) -> Result<Vec<NameMatcher>, Invalid> {
    for (set, name) in [
        (
            !rules.verify_certificate_spki().is_empty(),
            "verify_certificate_spki",
        ),
        (
            !rules.verify_certificate_hash().is_empty(),
            "verify_certificate_hash",
        ),
        (
            rules.require_signed_certificate_timestamp().value(),
            "require_signed_certificate_timestamp",
        ),
        (rules.has_crl(), "crl"),
        (
            rules.has_custom_validator_config(),
            "custom_validator_config",
        ),
    ] {
        if set {
            return Err(format!("{name} is not supported"));
        }
    }
    let typed = rules.match_typed_subject_alt_names();
    let untyped = rules.match_subject_alt_names();
    if !typed.is_empty() && !untyped.is_empty() {
        return Err(
            "match_typed_subject_alt_names and match_subject_alt_names are both set".to_owned(),
        );
    }
    let mut names = Vec::new();
    for rule in untyped {
        names.push(NameMatcher {
            kind: None,
            rule: parse_text_matcher(&rule)?,
        });
    }
    for rule in typed {
        use tls_pb::subject_alt_name_matcher::SanType;
        names.push(NameMatcher {
            kind: Some(match rule.san_type() {
                SanType::Email => EMAIL,
                SanType::Dns => DNS,
                SanType::Uri => URI,
                SanType::IpAddress => IP,
                other => return Err(format!("unsupported san_type {}", other.0)),
            }),
            rule: parse_text_matcher(&rule.matcher())?,
        });
    }
    Ok(names)
}

impl Names {
    /// `names` are the leaf certificate's subject alternative names.
    fn accept(&self, names: &[(u8, &[u8])]) -> bool {
        match self {
            Self::Any => true,
            Self::Host(host) => names.iter().any(|(kind, name)| {
                *kind == DNS && std::str::from_utf8(name).is_ok_and(|name| covers(name, host))
            }),
            Self::Match(rules) => names.iter().any(|(kind, name)| {
                let Some(name) = display_name(*kind, name) else {
                    return false;
                };
                rules.iter().any(|rule| rule.matches(*kind, &name))
            }),
        }
    }
}

impl NameMatcher {
    fn matches(&self, kind: u8, name: &str) -> bool {
        if self.kind.is_some_and(|only| only != kind) {
            return false;
        }
        match &self.rule.pattern {
            // An exact DNS rule is a host that the certificate must cover.
            TextPattern::Exact(host) if kind == DNS => covers(name, host),
            _ => self.rule.matches(name),
        }
    }
}

fn display_name(kind: u8, name: &[u8]) -> Option<String> {
    match kind {
        EMAIL | DNS | URI => std::str::from_utf8(name).ok().map(str::to_owned),
        IP => <[u8; 4]>::try_from(name)
            .map(|octets| Ipv4Addr::from(octets).to_string())
            .or_else(|_| {
                <[u8; 16]>::try_from(name).map(|octets| Ipv6Addr::from(octets).to_string())
            })
            .ok(),
        _ => None,
    }
}

/// Whether the certificate name `pattern` covers `host`. A wildcard stands
/// for exactly one whole label, the first.
fn covers(pattern: &str, host: &str) -> bool {
    let pattern = pattern.strip_suffix('.').unwrap_or(pattern);
    let host = host.strip_suffix('.').unwrap_or(host);
    match pattern.strip_prefix("*.") {
        None => !pattern.contains('*') && pattern.eq_ignore_ascii_case(host),
        Some(parent) => {
            !parent.is_empty()
                && !parent.contains('*')
                && host.split_once('.').is_some_and(|(label, rest)| {
                    !label.is_empty() && rest.eq_ignore_ascii_case(parent)
                })
        }
    }
}

/// The `file_watcher` certificate provider (A65).
#[derive(Clone, Debug)]
pub(super) struct CertificateFiles {
    pub(super) ca: Option<PathBuf>,
    /// Certificate and private key.
    pub(super) identity: Option<(PathBuf, PathBuf)>,
    pub(super) refresh: Duration,
}

impl Security {
    /// Look up the providers this cluster names.
    fn providers<'a>(
        &self,
        bootstrap: &'a XdsBootstrap,
    ) -> Result<(Option<&'a CertificateFiles>, Option<&'a CertificateFiles>), Invalid> {
        let find = |name: &String| {
            bootstrap
                .certificates(name)
                .ok_or_else(|| format!("bootstrap has no usable certificate provider {name:?}"))
        };
        let roots = match &self.roots {
            Roots::System => None,
            Roots::Provider(name) => {
                let files = find(name)?;
                if files.ca.is_none() {
                    return Err(format!(
                        "certificate provider {name:?} has no ca_certificate_file"
                    ));
                }
                Some(files)
            }
        };
        let identity = self.identity.as_ref().map(find).transpose()?;
        if identity.is_some_and(|files| files.identity.is_none()) {
            return Err("the client certificate provider has no certificate_file".to_owned());
        }
        Ok((roots, identity))
    }

    /// Reject a cluster whose providers the bootstrap does not have.
    pub(super) fn check(&self, bootstrap: &XdsBootstrap) -> Result<(), Invalid> {
        self.providers(bootstrap).map(|_| ())
    }

    pub(super) fn client_tls(
        self: &Arc<Self>,
        bootstrap: &XdsBootstrap,
    ) -> Result<ClientTls, Status> {
        let (roots, identity) = self.providers(bootstrap).map_err(Status::unavailable)?;
        let refresh = [roots, identity].into_iter().flatten().map(|f| f.refresh);
        ClientTls::from_source(
            // Without an SNI the name is never sent or checked.
            self.sni.as_deref().unwrap_or("xds.invalid"),
            Arc::new(TlsSource {
                security: Arc::clone(self),
                ca: roots.and_then(|files| files.ca.clone()),
                identity: identity.and_then(|files| files.identity.clone()),
                current: Refreshing::new(refresh.min().unwrap_or(Duration::MAX)),
            }),
        )
    }
}

/// TLS settings of one filter chain.
#[derive(Debug, PartialEq)]
pub(super) struct ServerSecurity {
    /// Provider of the certificate this server presents.
    identity: String,
    /// Provider of the CA that issues client certificates.
    clients: Option<String>,
    require_client: bool,
}

/// Read a filter chain's `transport_socket`.
pub(super) fn parse_server(socket: &core_pb::TransportSocket) -> Result<ServerSecurity, Invalid> {
    const KIND: &str = "envoy.extensions.transport_sockets.tls.v3.DownstreamTlsContext";
    let any = socket.typed_config();
    if !url_is(&any, KIND) {
        return Err(format!(
            "unsupported transport_socket type {:?}",
            text(any.type_url())
        ));
    }
    let context: tls_pb::DownstreamTlsContext = decode(&any, "DownstreamTlsContext")?;
    if !context.has_common_tls_context() {
        return Err("DownstreamTlsContext has no common_tls_context".to_owned());
    }
    if context.require_sni().value() {
        return Err("require_sni is not supported".to_owned());
    }
    if context.ocsp_staple_policy()
        != tls_pb::downstream_tls_context::OcspStaplePolicy::LenientStapling
    {
        return Err("ocsp_staple_policy is not supported".to_owned());
    }
    let common = parse_common(&context.common_tls_context())?;
    if !common.names.is_empty() {
        // An RBAC filter does this on a server.
        return Err("servers cannot match client certificate names here; use RBAC".to_owned());
    }
    let clients = match common.roots {
        None => None,
        Some(Roots::Provider(name)) => Some(name),
        Some(Roots::System) => {
            return Err("servers cannot use system_root_certs".to_owned());
        }
    };
    let require_client = context.require_client_certificate().value();
    if require_client && clients.is_none() {
        return Err("require_client_certificate needs a source of root certificates".to_owned());
    }
    Ok(ServerSecurity {
        identity: common
            .identity
            .ok_or("a server needs a tls_certificate_provider_instance")?,
        clients,
        require_client,
    })
}

struct ServerFiles {
    /// Certificate chain and private key.
    identity: (PathBuf, PathBuf),
    ca: Option<PathBuf>,
    refresh: Duration,
}

impl ServerSecurity {
    /// Look up the providers this chain names.
    fn files(&self, bootstrap: &XdsBootstrap) -> Result<ServerFiles, Invalid> {
        let find = |name: &str| {
            bootstrap
                .certificates(name)
                .ok_or_else(|| format!("bootstrap has no usable certificate provider {name:?}"))
        };
        let own = find(&self.identity)?;
        let identity = own.identity.clone().ok_or_else(|| {
            format!(
                "certificate provider {:?} has no certificate_file",
                self.identity
            )
        })?;
        let mut refresh = own.refresh;
        let mut ca = None;
        if let Some(name) = &self.clients {
            let files = find(name)?;
            refresh = refresh.min(files.refresh);
            ca = Some(files.ca.clone().ok_or_else(|| {
                format!("certificate provider {name:?} has no ca_certificate_file")
            })?);
        }
        Ok(ServerFiles {
            identity,
            ca,
            refresh,
        })
    }

    /// Reject a chain whose providers the bootstrap does not have.
    pub(super) fn check(&self, bootstrap: &XdsBootstrap) -> Result<(), Invalid> {
        self.files(bootstrap).map(|_| ())
    }

    pub(super) fn source(&self, bootstrap: &XdsBootstrap) -> Result<ServerTlsSource, Status> {
        let files = self.files(bootstrap).map_err(Status::unavailable)?;
        Ok(ServerTlsSource {
            identity: files.identity,
            ca: files.ca,
            require_client: self.require_client,
            current: Refreshing::new(files.refresh),
        })
    }
}

/// Builds the TLS configuration of a filter chain. Reads the files again once
/// they are older than their refresh interval.
#[derive(Debug)]
pub(super) struct ServerTlsSource {
    identity: (PathBuf, PathBuf),
    ca: Option<PathBuf>,
    require_client: bool,
    current: Refreshing<ServerTls>,
}

impl ServerTlsSource {
    pub(super) async fn tls(&self) -> Result<ServerTls, Status> {
        self.current
            .get(async || {
                let (certificate, key) = &self.identity;
                let identity = Identity::from_pem(read(certificate).await?, read(key).await?)
                    .map_err(unavailable)?;
                match &self.ca {
                    None => ServerTls::new(identity),
                    Some(ca) if self.require_client => ServerTls::mtls(identity, read(ca).await?),
                    Some(ca) => ServerTls::optional_mtls(identity, read(ca).await?),
                }
                .map_err(unavailable)
            })
            .await
    }
}

/// A value read from files, and when.
#[derive(Debug)]
struct Refreshing<T> {
    interval: Duration,
    current: Mutex<Option<(Instant, T)>>,
}

impl<T: Clone> Refreshing<T> {
    fn new(interval: Duration) -> Self {
        Self {
            interval,
            current: Mutex::new(None),
        }
    }

    /// Connections that find the value expired at the same moment each load
    /// it. None holds the lock meanwhile, because a connection whose caller
    /// stopped polling would then block the others.
    async fn get(&self, load: impl AsyncFnOnce() -> Result<T, Status>) -> Result<T, Status> {
        let previous = self.current.lock().await.clone();
        if let Some((loaded, value)) = &previous {
            if loaded.elapsed() < self.interval {
                return Ok(value.clone());
            }
        }
        let started = Instant::now();
        match (load().await, previous) {
            (Ok(value), _) => {
                let mut current = self.current.lock().await;
                // Keep the result of a load that began later.
                if current.as_ref().is_none_or(|(other, _)| *other <= started) {
                    *current = Some((started, value.clone()));
                }
                Ok(value)
            }
            // A rotation can be caught half way. The next connection retries.
            (Err(error), Some((_, value))) => {
                tracing::warn!(%error, "keeping the previous xDS certificates");
                Ok(value)
            }
            (Err(error), None) => Err(error),
        }
    }
}

async fn read(path: &PathBuf) -> Result<Vec<u8>, Status> {
    tokio::fs::read(path)
        .await
        .map_err(|error| Status::unavailable(format!("{}: {error}", path.display())))
}

/// Builds the TLS configuration for each new connection, and reads the
/// certificate files again once they are older than their refresh interval.
pub(crate) struct TlsSource {
    security: Arc<Security>,
    /// `None` trusts the system roots.
    ca: Option<PathBuf>,
    identity: Option<(PathBuf, PathBuf)>,
    current: Refreshing<Arc<ClientConfig>>,
}

impl fmt::Debug for TlsSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsSource")
            .field("security", &self.security)
            .finish_non_exhaustive()
    }
}

impl TlsSource {
    pub(crate) async fn config(&self) -> Result<Arc<ClientConfig>, Status> {
        self.current.get(async || self.load().await).await
    }

    async fn load(&self) -> Result<Arc<ClientConfig>, Status> {
        let roots = match &self.ca {
            Some(path) => tls::roots_from_pem(&read(path).await?),
            None => tokio::task::spawn_blocking(tls::system_roots)
                .await
                .map_err(|error| Status::internal(format!("system roots: {error}")))?,
        }
        .map_err(unavailable)?;
        let identity = match &self.identity {
            Some((certificate, key)) => Some(
                Identity::from_pem(read(certificate).await?, read(key).await?)
                    .map_err(unavailable)?,
            ),
            None => None,
        };
        tls::client_config(identity, self.security.sni.is_some(), |algorithms| {
            Arc::new(PeerVerifier {
                roots,
                algorithms,
                security: Arc::clone(&self.security),
            })
        })
        .map_err(unavailable)
    }
}

/// Bad files are the environment's fault, not the caller's.
fn unavailable(error: Status) -> Status {
    Status::unavailable(format!("xDS certificates: {}", error.message()))
}

/// Checks the chain as WebPKI does, then the names as the cluster asks.
#[derive(Debug)]
struct PeerVerifier {
    roots: RootCertStore,
    algorithms: WebPkiSupportedAlgorithms,
    security: Arc<Security>,
}

impl ServerCertVerifier for PeerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        rustls::client::verify_server_cert_signed_by_trust_anchor(
            &ParsedCertificate::try_from(end_entity)?,
            &self.roots,
            intermediates,
            now,
            self.algorithms.all,
        )?;
        let names = tls::subject_alternative_names(end_entity.as_ref());
        if self.security.names.accept(&names) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(CertificateError::NotValidForName.into())
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_cover_one_label() {
        for (pattern, host, want) in [
            ("a.example", "A.example.", true),
            ("*.example", "a.example", true),
            ("*.example", "b.a.example", false),
            ("*.example", "example", false),
            ("*.example", ".example", false),
            ("a*.example", "ab.example", false),
            ("*.*.example", "a.b.example", false),
            ("*", "example", false),
            ("*.", "example.", false),
        ] {
            assert_eq!(covers(pattern, host), want, "{pattern} {host}");
        }
    }

    #[test]
    fn names_match_by_kind() {
        let rule = |kind, text: &str| {
            Names::Match(vec![NameMatcher {
                kind,
                rule: TextMatcher {
                    pattern: TextPattern::Exact(text.to_owned()),
                    ignore_case: false,
                },
            }])
        };
        let names: [(u8, &[u8]); 4] = [
            (DNS, b"*.shop"),
            (URI, b"spiffe://d/ns/a"),
            (IP, &[10, 0, 0, 1]),
            (IP, &[1, 2]),
        ];
        assert!(rule(None, "cart.shop").accept(&names));
        assert!(rule(Some(DNS), "cart.shop").accept(&names));
        assert!(!rule(Some(URI), "cart.shop").accept(&names));
        assert!(rule(None, "spiffe://d/ns/a").accept(&names));
        assert!(!rule(None, "spiffe://d/ns/A").accept(&names));
        assert!(rule(Some(IP), "10.0.0.1").accept(&names));
        assert!(!rule(None, "10.0.0.1").accept(&[]));
        assert!(Names::Host("x.shop".to_owned()).accept(&names));
        assert!(!Names::Host("shop".to_owned()).accept(&names));
        assert!(Names::Any.accept(&[]));
    }
}

#[cfg(test)]
mod refreshing_tests {
    use super::Refreshing;
    use std::time::Duration;

    #[tokio::test]
    async fn a_parked_load_blocks_no_one_and_cannot_replace_a_newer_value() {
        let cache = Refreshing::new(Duration::from_secs(60));
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        let mut parked = std::pin::pin!(cache.get(async || {
            finished.await.ok();
            Ok("old")
        }));
        assert!(crate::client::call::poll_now(parked.as_mut()).is_none());
        let next = tokio::time::timeout(Duration::from_secs(5), cache.get(async || Ok("new")));
        assert_eq!(next.await.expect("not blocked").expect("loaded"), "new");
        finish.send(()).expect("still waiting");
        assert_eq!(parked.await.expect("loaded"), "old");
        let cached = cache.get(async || Ok("loaded again")).await;
        assert_eq!(cached.expect("cached"), "new");
    }
}
