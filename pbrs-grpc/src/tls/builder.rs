//! Assemble [`ClientTls`] and [`ServerTls`] from trust, identity and
//! revocation settings, any of which can come from files.

use super::crl::{CrlProvider, RevocationPolicy};
use super::reload::{ConfigSource, KeySource, REFRESH_INTERVAL, TrustSource, certified};
use super::spiffe::{SpiffeBundleMap, SpiffeUri};
use super::verify::{ChainVerifier, ClientVerifier, Expected, Revocation, ServerVerifier, Trust};
use super::{
    ALPN_H2, ClientTls, Identity, ServerTls, provider, roots_from_pem, server_name, webpki_roots,
};
use crate::status::Status;
use rustls::server::{NoServerSessionStorage, ResolvesServerCertUsingSni};
use rustls::sign::{CertifiedKey, SingleCertAndKey};
use rustls::{ClientConfig, ServerConfig};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Settings that both ends have.
struct Common {
    identity: Option<IdentityInput>,
    trust: Option<TrustInput>,
    /// A second source of trust was set. Picking one could trust too much.
    ambiguous: bool,
    ids: Vec<String>,
    revocation: Option<Revocation>,
    refresh: Duration,
}

enum IdentityInput {
    Fixed(Identity),
    Files { certificate: PathBuf, key: PathBuf },
}

enum TrustInput {
    Ca(Vec<u8>),
    CaFile(PathBuf),
    Spiffe(SpiffeBundleMap),
    SpiffeFile(PathBuf),
}

/// The checked form of [`Common`].
struct Checked {
    identity: Option<KeySource>,
    trust: Option<TrustSource>,
    expected: Expected,
    revocation: Option<Revocation>,
    refresh: Duration,
}

impl Common {
    fn new() -> Self {
        Self {
            identity: None,
            trust: None,
            ambiguous: false,
            ids: Vec::new(),
            revocation: None,
            refresh: REFRESH_INTERVAL,
        }
    }

    fn trust(&mut self, trust: TrustInput) {
        self.ambiguous |= self.trust.replace(trust).is_some();
    }

    fn check(self) -> Result<Checked, Status> {
        if self.ambiguous {
            return Err(Status::invalid_argument(
                "TLS: more than one source of trusted certificates",
            ));
        }
        if let Some(id) = self.ids.iter().find(|id| SpiffeUri::parse(id).is_none()) {
            return Err(Status::invalid_argument(format!(
                "invalid SPIFFE ID {id:?}"
            )));
        }
        let trust = match self.trust {
            None => None,
            Some(TrustInput::Ca(pem)) => {
                let trust = Trust::Roots(roots_from_pem(&pem)?);
                Some(TrustSource::Fixed(Arc::new(trust)))
            }
            Some(TrustInput::CaFile(path)) => Some(TrustSource::CaFile(path)),
            Some(TrustInput::Spiffe(map)) => Some(TrustSource::Fixed(Arc::new(Trust::Spiffe(map)))),
            Some(TrustInput::SpiffeFile(path)) => Some(TrustSource::SpiffeFile(path)),
        };
        let identity = match self.identity {
            None => None,
            Some(IdentityInput::Fixed(identity)) => {
                Some(KeySource::Fixed(Arc::new(certified(identity)?)))
            }
            Some(IdentityInput::Files { certificate, key }) => {
                Some(KeySource::Files { certificate, key })
            }
        };
        Ok(Checked {
            identity,
            trust,
            expected: if self.ids.is_empty() {
                Expected::Default
            } else {
                Expected::Ids(self.ids.into())
            },
            revocation: self.revocation,
            refresh: self.refresh,
        })
    }
}

/// Settings of a [`ClientTls`]. Create one with [`ClientTls::builder`].
///
/// A server must have a certificate for the server name that chains to one of
/// Mozilla's roots, unless the settings here say otherwise.
///
/// ```no_run
/// # use pbrs_grpc::{Channel, ClientTls};
/// # async fn example() -> Result<(), pbrs_grpc::Status> {
/// let tls = ClientTls::builder("orders.example.org")
///     .spiffe_bundles_file("/run/spiffe/bundles.json")
///     .spiffe_id("spiffe://example.org/orders")
///     .identity_files("/run/spiffe/svid.pem", "/run/spiffe/svid.key")
///     .build()
///     .await?;
/// let channel = Channel::connect_tls("orders.example.org:443", tls).await?;
/// # let _ = channel;
/// # Ok(())
/// # }
/// ```
#[must_use = "call build"]
pub struct ClientTlsBuilder {
    server_name: String,
    common: Common,
}

/// Settings of a [`ServerTls`]. Create one with [`ServerTls::builder`].
///
/// Clients are asked for a certificate if a source of trusted certificates is
/// set, and must then have one.
///
/// ```no_run
/// # use pbrs_grpc::ServerTls;
/// # async fn example() -> Result<ServerTls, pbrs_grpc::Status> {
/// let tls = ServerTls::builder()
///     .identity_files("/etc/tls/tls.crt", "/etc/tls/tls.key")
///     .client_ca_file("/etc/tls/ca.crt")
///     .build()
///     .await?;
/// # Ok(tls)
/// # }
/// ```
#[must_use = "call build"]
pub struct ServerTlsBuilder {
    common: Common,
    optional: bool,
}

impl fmt::Debug for ClientTlsBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientTlsBuilder")
            .field("server_name", &self.server_name)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ServerTlsBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerTlsBuilder").finish_non_exhaustive()
    }
}

impl ClientTls {
    /// Combine trust, identity and revocation settings, and read any of them
    /// from files that can change while the client runs.
    ///
    /// `server_name` is the name that the server's certificate must have. It
    /// is also sent as SNI.
    pub fn builder(server_name: impl Into<String>) -> ClientTlsBuilder {
        ClientTlsBuilder {
            server_name: server_name.into(),
            common: Common::new(),
        }
    }
}

impl ServerTls {
    /// Combine identity, client authentication and revocation settings, and
    /// read any of them from files that can change while the server runs.
    pub fn builder() -> ServerTlsBuilder {
        ServerTlsBuilder {
            common: Common::new(),
            optional: false,
        }
    }
}

impl ClientTlsBuilder {
    /// Present this certificate to servers that ask for one.
    pub fn identity(mut self, identity: Identity) -> Self {
        self.common.identity = Some(IdentityInput::Fixed(identity));
        self
    }

    /// Present the certificate in these PEM files, and
    /// [read them again](Self::refresh_interval) as they age.
    pub fn identity_files(
        mut self,
        certificate: impl Into<PathBuf>,
        key: impl Into<PathBuf>,
    ) -> Self {
        self.common.identity = Some(IdentityInput::Files {
            certificate: certificate.into(),
            key: key.into(),
        });
        self
    }

    /// Trust these PEM certificates instead of Mozilla's roots.
    pub fn ca(mut self, ca_pem: impl AsRef<[u8]>) -> Self {
        let pem = ca_pem.as_ref().to_vec();
        self.common.trust(TrustInput::Ca(pem));
        self
    }

    /// Trust the certificates in this PEM file, and
    /// [read it again](Self::refresh_interval) as it ages.
    pub fn ca_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.common.trust(TrustInput::CaFile(path.into()));
        self
    }

    /// Trust the certificates of the trust domain that the server's SPIFFE ID
    /// names (A87). A server without a SPIFFE ID is refused.
    ///
    /// The certificate must also be valid for the server name, unless
    /// [`Self::spiffe_id`] says which ID to expect.
    pub fn spiffe_bundles(mut self, bundles: SpiffeBundleMap) -> Self {
        self.common.trust(TrustInput::Spiffe(bundles));
        self
    }

    /// [`Self::spiffe_bundles`] from a JSON file, which is
    /// [read again](Self::refresh_interval) as it ages.
    pub fn spiffe_bundles_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.common.trust(TrustInput::SpiffeFile(path.into()));
        self
    }

    /// Require the server to have this SPIFFE ID as its only URI name.
    ///
    /// This replaces the check of the server name, because workload
    /// certificates often have no DNS name. Call it again to accept several.
    pub fn spiffe_id(mut self, id: impl Into<String>) -> Self {
        self.common.ids.push(id.into());
        self
    }

    /// Check that no certificate in the server's chain is revoked (A69).
    /// Sessions are then not resumed, because resuming would skip the check.
    pub fn crls(mut self, provider: Arc<dyn CrlProvider>, policy: RevocationPolicy) -> Self {
        self.common.revocation = Some(Revocation { provider, policy });
        self
    }

    /// Age at which files are read again, ten minutes by default. The next
    /// new connection does it. Open connections keep what they started with.
    ///
    /// A certificate and key that cannot be read or do not match stay as they
    /// were, as do trusted certificates that cannot be read. The connection
    /// after that tries again.
    pub fn refresh_interval(mut self, interval: Duration) -> Self {
        self.common.refresh = interval;
        self
    }

    /// Read the files and check the settings.
    ///
    /// Contradictory or malformed settings are
    /// [`InvalidArgument`](crate::Code::InvalidArgument), and unusable files
    /// [`Unavailable`](crate::Code::Unavailable).
    pub async fn build(self) -> Result<ClientTls, Status> {
        server_name(&self.server_name)?;
        let checked = self.common.check()?;
        let trust = checked
            .trust
            .unwrap_or_else(|| TrustSource::Fixed(Arc::new(Trust::Roots(webpki_roots()))));
        let (expected, revocation) = (checked.expected, checked.revocation);
        let resumable = revocation.is_none();
        let source = ConfigSource::new(
            checked.identity,
            Some(trust),
            checked.refresh,
            move |material| {
                let trust = material.trust.ok_or_else(missing)?;
                let mut config = client_config(material.identity, true, |algorithms| {
                    Arc::new(ServerVerifier {
                        chain: ChainVerifier::new(trust, revocation.clone(), algorithms),
                        expected: expected.clone(),
                    })
                })?;
                if resumable {
                    config.resumption = rustls::client::Resumption::in_memory_sessions(256);
                }
                Ok(config)
            },
        );
        source.config().await?;
        ClientTls::from_source(&self.server_name, Arc::new(source))
    }
}

impl ServerTlsBuilder {
    /// Serve with this certificate.
    pub fn identity(mut self, identity: Identity) -> Self {
        self.common.identity = Some(IdentityInput::Fixed(identity));
        self
    }

    /// Serve with the certificate in these PEM files, and
    /// [read them again](Self::refresh_interval) as they age.
    pub fn identity_files(
        mut self,
        certificate: impl Into<PathBuf>,
        key: impl Into<PathBuf>,
    ) -> Self {
        self.common.identity = Some(IdentityInput::Files {
            certificate: certificate.into(),
            key: key.into(),
        });
        self
    }

    /// Require a client certificate from one of these PEM certificates.
    pub fn client_ca(mut self, ca_pem: impl AsRef<[u8]>) -> Self {
        let pem = ca_pem.as_ref().to_vec();
        self.common.trust(TrustInput::Ca(pem));
        self
    }

    /// Require a client certificate from one of the certificates in this PEM
    /// file, and [read it again](Self::refresh_interval) as it ages.
    pub fn client_ca_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.common.trust(TrustInput::CaFile(path.into()));
        self
    }

    /// Require a client certificate from the trust domain that its SPIFFE ID
    /// names (A87). A client without a SPIFFE ID is refused.
    ///
    /// Any workload in those domains is let in. Narrow it with
    /// [`Self::client_spiffe_id`], or for each call with an authorization
    /// policy.
    pub fn client_spiffe_bundles(mut self, bundles: SpiffeBundleMap) -> Self {
        self.common.trust(TrustInput::Spiffe(bundles));
        self
    }

    /// [`Self::client_spiffe_bundles`] from a JSON file, which is
    /// [read again](Self::refresh_interval) as it ages.
    pub fn client_spiffe_bundles_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.common.trust(TrustInput::SpiffeFile(path.into()));
        self
    }

    /// Require clients to have this SPIFFE ID as their only URI name. Call it
    /// again to accept several.
    pub fn client_spiffe_id(mut self, id: impl Into<String>) -> Self {
        self.common.ids.push(id.into());
        self
    }

    /// Also accept clients that present no certificate. One that is presented
    /// is still checked, and [`Rpc::peer_identity`](crate::Rpc::peer_identity)
    /// tells the two apart.
    pub fn client_certificate_optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// Check that no certificate in a client's chain is revoked (A69).
    /// Sessions are then not resumed, because resuming would skip the check.
    pub fn crls(mut self, provider: Arc<dyn CrlProvider>, policy: RevocationPolicy) -> Self {
        self.common.revocation = Some(Revocation { provider, policy });
        self
    }

    /// Age at which files are read again, ten minutes by default. The next
    /// new connection does it. Open connections keep what they started with.
    ///
    /// A certificate and key that cannot be read or do not match stay as they
    /// were, as do trusted certificates that cannot be read. The connection
    /// after that tries again.
    pub fn refresh_interval(mut self, interval: Duration) -> Self {
        self.common.refresh = interval;
        self
    }

    /// Read the files and check the settings.
    ///
    /// Contradictory or malformed settings are
    /// [`InvalidArgument`](crate::Code::InvalidArgument), and unusable files
    /// [`Unavailable`](crate::Code::Unavailable).
    pub async fn build(self) -> Result<ServerTls, Status> {
        let common = &self.common;
        if common.identity.is_none() {
            return Err(Status::invalid_argument("TLS: a server needs an identity"));
        }
        let checks_clients = self.optional || !common.ids.is_empty() || common.revocation.is_some();
        if checks_clients && common.trust.is_none() {
            return Err(Status::invalid_argument(
                "TLS: client settings need a source of trusted certificates",
            ));
        }
        let Checked {
            identity,
            trust,
            expected,
            revocation,
            refresh,
        } = self.common.check()?;
        let clients = ClientChecks {
            expected,
            revocation,
            optional: self.optional,
        };
        let source = server_source(identity, trust, refresh, clients);
        source.config().await?;
        ServerTls::from_source(Arc::new(source))
    }
}

/// How a server treats the certificates of clients.
pub(crate) struct ClientChecks {
    expected: Expected,
    revocation: Option<Revocation>,
    optional: bool,
}

impl ClientChecks {
    #[cfg(feature = "xds")]
    pub(crate) fn any(optional: bool) -> Self {
        Self {
            expected: Expected::Default,
            revocation: None,
            optional,
        }
    }
}

pub(crate) fn server_source(
    identity: Option<KeySource>,
    trust: Option<TrustSource>,
    refresh: Duration,
    clients: ClientChecks,
) -> ConfigSource<ServerConfig> {
    ConfigSource::new(identity, trust, refresh, move |material| {
        let provider = provider()?;
        let algorithms = provider.signature_verification_algorithms;
        let builder = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| Status::internal(format!("tls versions: {error}")))?;
        let builder = match material.trust {
            None => builder.with_no_client_auth(),
            Some(trust) => builder.with_client_cert_verifier(Arc::new(ClientVerifier::new(
                ChainVerifier::new(trust, clients.revocation.clone(), algorithms),
                clients.expected.clone(),
                clients.optional,
            ))),
        };
        let identity = SingleCertAndKey::from(material.identity.ok_or_else(missing)?);
        let mut config = builder.with_cert_resolver(Arc::new(identity));
        config.alpn_protocols = vec![ALPN_H2.to_vec()];
        if clients.revocation.is_some() {
            // A resumed session would skip the check, by ticket or by ID.
            config.session_storage = Arc::new(NoServerSessionStorage {});
            config.send_tls13_tickets = 0;
        } else {
            #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
            {
                config.ticketer = rustls_graviola::Ticketer::new()
                    .map_err(|error| Status::internal(format!("tls ticketer: {error}")))?;
            }
        }
        Ok(config)
    })
}

/// Stands in where a [`ConfigSource`] supplies the real configuration. It has
/// no certificate, so using it by mistake would only fail.
pub(super) fn unusable_server() -> Result<ServerConfig, Status> {
    let mut config = ServerConfig::builder_with_provider(provider()?)
        .with_safe_default_protocol_versions()
        .map_err(|error| Status::internal(format!("tls versions: {error}")))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(ResolvesServerCertUsingSni::new()));
    config.alpn_protocols = vec![ALPN_H2.to_vec()];
    Ok(config)
}

/// An `h2` client configuration whose verifier the caller builds. Sessions
/// are not resumed, because resuming skips that verifier.
pub(crate) fn client_config(
    identity: Option<Arc<CertifiedKey>>,
    enable_sni: bool,
    verifier: impl FnOnce(
        rustls::crypto::WebPkiSupportedAlgorithms,
    ) -> Arc<dyn rustls::client::danger::ServerCertVerifier>,
) -> Result<ClientConfig, Status> {
    let provider = provider()?;
    let verifier = verifier(provider.signature_verification_algorithms);
    let builder = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| Status::internal(format!("tls versions: {error}")))?
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    let mut config = match identity {
        None => builder.with_no_client_auth(),
        Some(key) => builder.with_client_cert_resolver(Arc::new(SingleCertAndKey::from(key))),
    };
    config.alpn_protocols = vec![ALPN_H2.to_vec()];
    config.enable_sni = enable_sni;
    config.resumption = rustls::client::Resumption::disabled();
    Ok(config)
}

fn missing() -> Status {
    Status::internal("TLS source without its material")
}
