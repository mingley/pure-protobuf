//! Certificate checks for trust bundles, revocation lists and SPIFFE IDs.
//!
//! Everything here builds a chain to a trusted certificate first. The other
//! checks can only refuse more.

use super::crl::{Crl, CrlProvider, CrlQuery, RevocationPolicy};
use super::spiffe::{self, SpiffeBundleMap};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertRevocationListError, CertificateError, DigitallySignedStruct, DistinguishedName,
    Error as RustlsError, OtherError, RootCertStore, SignatureScheme,
};
use std::fmt;
use std::sync::Arc;
use webpki::{
    Cert, CertRevocationList, EndEntityCert, ExpirationPolicy, KeyUsage, RevocationCheckDepth,
    RevocationOptionsBuilder, UnknownStatusPolicy, VerifiedPath,
};

/// Which certificates may end a chain.
#[derive(Debug)]
pub(crate) enum Trust {
    Roots(RootCertStore),
    /// The roots depend on the trust domain that the peer names (A87).
    Spiffe(SpiffeBundleMap),
}

/// Checks revocation of every certificate below the trusted one (A69).
#[derive(Clone)]
pub(crate) struct Revocation {
    pub(super) provider: Arc<dyn CrlProvider>,
    pub(super) policy: RevocationPolicy,
}

pub(crate) struct ChainVerifier {
    trust: Arc<Trust>,
    revocation: Option<Revocation>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl fmt::Debug for ChainVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChainVerifier")
            .field("trust", &self.trust)
            .field("revocation", &self.revocation.as_ref().map(|r| r.policy))
            .finish_non_exhaustive()
    }
}

impl ChainVerifier {
    pub(crate) fn new(
        trust: Arc<Trust>,
        revocation: Option<Revocation>,
        algorithms: WebPkiSupportedAlgorithms,
    ) -> Self {
        Self {
            trust,
            revocation,
            algorithms,
        }
    }

    pub(crate) fn verify_server(
        &self,
        leaf: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<(), RustlsError> {
        self.verify(leaf, intermediates, now, KeyUsage::server_auth())
    }

    fn verify(
        &self,
        leaf: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
        usage: KeyUsage,
    ) -> Result<(), RustlsError> {
        let roots = match &*self.trust {
            Trust::Roots(roots) => roots,
            Trust::Spiffe(bundles) => {
                let id =
                    spiffe::id_of(leaf).ok_or(CertificateError::ApplicationVerificationFailure)?;
                bundles
                    .roots(id.trust_domain)
                    .ok_or(CertificateError::UnknownIssuer)?
            }
        };
        let certificate = EndEntityCert::try_from(leaf).map_err(refusal)?;
        let found = match &self.revocation {
            None => Vec::new(),
            Some(revocation) => revocation.lists(leaf, intermediates),
        };
        let lists: Vec<&CertRevocationList<'_>> = found.iter().map(|crl| &crl.list).collect();
        let options = match (&self.revocation, RevocationOptionsBuilder::new(&lists)) {
            (Some(Revocation { policy, .. }), Ok(options)) => Some(
                options
                    .with_depth(RevocationCheckDepth::Chain)
                    .with_status_policy(if policy.allow_undetermined {
                        UnknownStatusPolicy::Allow
                    } else {
                        UnknownStatusPolicy::Deny
                    })
                    .with_expiration_policy(if policy.allow_expired_crls {
                        ExpirationPolicy::Ignore
                    } else {
                        ExpirationPolicy::Enforce
                    })
                    .build(),
            ),
            // The builder takes no empty set. It is handled below.
            _ => None,
        };
        // Only the first list that covers a certificate was consulted for it.
        // Several can, if the certificate does not say which one is its own.
        let named_by_none = |path: &VerifiedPath<'_>| {
            let leaf: &Cert<'_> = path.end_entity();
            for certificate in std::iter::once(leaf).chain(path.intermediate_certificates()) {
                for list in &lists {
                    if list.issuer() == certificate.issuer()
                        && list.find_serial(certificate.serial())?.is_some()
                    {
                        return Err(webpki::Error::CertRevoked);
                    }
                }
            }
            Ok(())
        };
        certificate
            .verify_for_usage(
                self.algorithms.all,
                &roots.roots,
                intermediates,
                now,
                usage,
                options,
                Some(&named_by_none),
            )
            .map_err(refusal)?;
        let undetermined = lists.is_empty()
            && self
                .revocation
                .as_ref()
                .is_some_and(|revocation| !revocation.policy.allow_undetermined);
        if undetermined {
            return Err(CertificateError::UnknownRevocationStatus.into());
        }
        Ok(())
    }

    pub(crate) fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    pub(crate) fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    pub(crate) fn supported_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

impl Revocation {
    /// The lists of every issuer named in what the peer sent. The chain is made
    /// of these certificates, and one that does not parse cannot be part of it.
    fn lists(&self, leaf: &CertificateDer<'_>, others: &[CertificateDer<'_>]) -> Vec<Arc<Crl>> {
        let mut lists: Vec<Arc<Crl>> = Vec::new();
        for certificate in std::iter::once(leaf).chain(others) {
            let Ok(parsed) = EndEntityCert::try_from(certificate) else {
                continue;
            };
            let issuer = parsed.issuer();
            if lists.iter().any(|crl| crl.issuer() == issuer) {
                continue;
            }
            lists.extend(self.provider.crls(&CrlQuery {
                certificate,
                issuer,
            }));
        }
        lists
    }
}

/// Say why in the terms of rustls, which picks the alert to send.
fn refusal(error: webpki::Error) -> RustlsError {
    use webpki::Error as E;
    match error {
        E::BadDer | E::BadDerTime | E::TrailingData(_) => CertificateError::BadEncoding,
        E::CertNotValidYet { time, not_before } => {
            CertificateError::NotValidYetContext { time, not_before }
        }
        E::CertExpired { time, not_after } => CertificateError::ExpiredContext { time, not_after },
        E::InvalidCertValidity => CertificateError::Expired,
        E::UnknownIssuer => CertificateError::UnknownIssuer,
        E::CertRevoked => CertificateError::Revoked,
        E::UnknownRevocationStatus => CertificateError::UnknownRevocationStatus,
        E::CrlExpired { time, next_update } => {
            CertificateError::ExpiredRevocationListContext { time, next_update }
        }
        E::InvalidSignatureForPublicKey => CertificateError::BadSignature,
        E::RequiredEkuNotFoundContext(_) => CertificateError::InvalidPurpose,
        E::InvalidCrlSignatureForPublicKey => return CertRevocationListError::BadSignature.into(),
        E::IssuerNotCrlSigner => return CertRevocationListError::IssuerInvalidForCrl.into(),
        other => CertificateError::Other(OtherError(Arc::new(other))),
    }
    .into()
}

/// Who a peer has to be, once its chain is trusted.
#[derive(Clone, Debug)]
pub(super) enum Expected {
    /// The name being connected to, for a server. Anyone, for a client.
    Default,
    /// Exactly one of these SPIFFE IDs.
    Ids(Arc<[String]>),
}

fn check_id(leaf: &CertificateDer<'_>, ids: &[String]) -> Result<(), RustlsError> {
    match spiffe::id_of(leaf) {
        Some(found) if ids.iter().any(|id| id == found.id) => Ok(()),
        _ => Err(CertificateError::NotValidForName.into()),
    }
}

/// Checks servers on behalf of a client.
#[derive(Debug)]
pub(super) struct ServerVerifier {
    pub(super) chain: ChainVerifier,
    pub(super) expected: Expected,
}

impl ServerCertVerifier for ServerVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        self.chain.verify_server(end_entity, intermediates, now)?;
        match &self.expected {
            Expected::Default => rustls::client::verify_server_name(
                &ParsedCertificate::try_from(end_entity)?,
                server_name,
            )?,
            Expected::Ids(ids) => check_id(end_entity, ids)?,
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.chain.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.chain.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.chain.supported_schemes()
    }
}

/// Checks clients on behalf of a server.
#[derive(Debug)]
pub(super) struct ClientVerifier {
    chain: ChainVerifier,
    expected: Expected,
    /// Whether a client may present no certificate at all.
    optional: bool,
    /// Names of the trusted issuers, so that a client can pick a certificate.
    hints: Vec<DistinguishedName>,
}

impl ClientVerifier {
    pub(super) fn new(chain: ChainVerifier, expected: Expected, optional: bool) -> Self {
        let hints = match &*chain.trust {
            Trust::Roots(roots) => roots.subjects(),
            Trust::Spiffe(_) => Vec::new(),
        };
        Self {
            chain,
            expected,
            optional,
            hints,
        }
    }
}

impl ClientCertVerifier for ClientVerifier {
    fn client_auth_mandatory(&self) -> bool {
        !self.optional
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &self.hints
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, RustlsError> {
        self.chain
            .verify(end_entity, intermediates, now, KeyUsage::client_auth())?;
        if let Expected::Ids(ids) = &self.expected {
            check_id(end_entity, ids)?;
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.chain.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        self.chain.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.chain.supported_schemes()
    }
}
