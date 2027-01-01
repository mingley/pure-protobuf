//! Reports of TLS handshakes, whether they succeed or fail (A118).

use super::{ClientTls, ServerTls, TcpStats};
use crate::status::Status;
use rustls::{
    AlertDescription, CertificateError, Error as RustlsError, HandshakeKind, PeerIncompatible,
    PeerMisbehaved,
};
use std::error::Error;
use std::io;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::Instant;

/// How a TLS handshake ended
/// ([A118](https://github.com/grpc/proposal/blob/master/A118-tls-telemetry.md)).
///
/// If the peer refused this end's certificate, the peer's reason is reported
/// as far as its alert tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TlsHandshakeResult {
    /// None of the other reasons is known to apply.
    UnknownFailure,
    /// The connection is usable.
    Success,
    /// A certificate was refused for a reason not listed below.
    CertificateVerificationFailed,
    /// A certificate is revoked.
    CertificateRevoked,
    /// A certificate has expired.
    CertificateExpired,
    /// A certificate is not valid yet.
    CertificateNotYetValid,
    /// The chain does not end at a trusted certificate.
    CertificateAuthorityInvalid,
    /// The certificate is for another name.
    CertificateHostnameMismatch,
    /// A certificate could not be parsed.
    CertificateMalformed,
    /// No cipher suite in common.
    CipherSuiteMismatch,
    /// No TLS version in common.
    ProtocolVersionUnsupported,
    /// The peer negotiated an older version than both ends support.
    InappropriateFallback,
    /// The peer does not speak HTTP/2 on this port.
    NoApplicationProtocol,
    /// A signature is wrong.
    SignatureVerificationFailed,
    /// A record could not be decrypted.
    DecryptionFailed,
    /// No key exchange group in common, or a bad key share.
    KeyExchangeFailure,
    /// The peer sent something else than the handshake calls for.
    UnexpectedMessage,
    /// The handshake took too long.
    HandshakeTimeout,
    /// The peer closed the connection.
    PeerConnectionClosed,
}

impl TlsHandshakeResult {
    /// The name in A118, such as `CERTIFICATE_EXPIRED`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownFailure => "UNKNOWN_FAILURE",
            Self::Success => "SUCCESS",
            Self::CertificateVerificationFailed => "CERTIFICATE_VERIFICATION_FAILED",
            Self::CertificateRevoked => "CERTIFICATE_REVOKED",
            Self::CertificateExpired => "CERTIFICATE_EXPIRED",
            Self::CertificateNotYetValid => "CERTIFICATE_NOT_YET_VALID",
            Self::CertificateAuthorityInvalid => "CERTIFICATE_AUTHORITY_INVALID",
            Self::CertificateHostnameMismatch => "CERTIFICATE_HOSTNAME_MISMATCH",
            Self::CertificateMalformed => "CERTIFICATE_MALFORMED",
            Self::CipherSuiteMismatch => "CIPHER_SUITE_MISMATCH",
            Self::ProtocolVersionUnsupported => "PROTOCOL_VERSION_UNSUPPORTED",
            Self::InappropriateFallback => "INAPPROPRIATE_FALLBACK",
            Self::NoApplicationProtocol => "NO_APPLICATION_PROTOCOL",
            Self::SignatureVerificationFailed => "SIGNATURE_VERIFICATION_FAILED",
            Self::DecryptionFailed => "DECRYPTION_FAILED",
            Self::KeyExchangeFailure => "KEY_EXCHANGE_FAILURE",
            Self::UnexpectedMessage => "UNEXPECTED_MESSAGE",
            Self::HandshakeTimeout => "HANDSHAKE_TIMEOUT",
            Self::PeerConnectionClosed => "PEER_CONNECTION_CLOSED",
        }
    }

    /// Find the reason in an error or in what caused it.
    fn of(error: &(dyn Error + 'static)) -> Self {
        let mut next = Some(error);
        while let Some(error) = next {
            if let Some(error) = error.downcast_ref::<RustlsError>() {
                return Self::of_rustls(error);
            }
            if let Some(error) = error.downcast_ref::<io::Error>() {
                return match error.get_ref().and_then(|e| e.downcast_ref()) {
                    Some(error) => Self::of_rustls(error),
                    None => Self::of_io(error.kind()),
                };
            }
            next = error.source();
        }
        Self::UnknownFailure
    }

    fn of_io(kind: io::ErrorKind) -> Self {
        match kind {
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::NotConnected => Self::PeerConnectionClosed,
            io::ErrorKind::TimedOut => Self::HandshakeTimeout,
            // Only the check of the negotiated protocol fails this way
            // without an error from rustls.
            io::ErrorKind::InvalidData => Self::NoApplicationProtocol,
            _ => Self::UnknownFailure,
        }
    }

    fn of_rustls(error: &RustlsError) -> Self {
        match error {
            RustlsError::InvalidCertificate(error) => Self::of_certificate(error),
            RustlsError::InvalidCertRevocationList(_) | RustlsError::NoCertificatesPresented => {
                Self::CertificateVerificationFailed
            }
            RustlsError::PeerIncompatible(error) => match error {
                PeerIncompatible::NoCipherSuitesInCommon => Self::CipherSuiteMismatch,
                PeerIncompatible::NoKxGroupsInCommon
                | PeerIncompatible::NamedGroupsExtensionRequired
                | PeerIncompatible::KeyShareExtensionRequired => Self::KeyExchangeFailure,
                PeerIncompatible::ServerDoesNotSupportTls12Or13
                | PeerIncompatible::ServerTlsVersionIsDisabledByOurConfig
                | PeerIncompatible::SupportedVersionsExtensionRequired
                | PeerIncompatible::Tls12NotOffered
                | PeerIncompatible::Tls12NotOfferedOrEnabled => Self::ProtocolVersionUnsupported,
                _ => Self::UnknownFailure,
            },
            RustlsError::PeerMisbehaved(error) => match error {
                PeerMisbehaved::AttemptedDowngradeToTls12WhenTls13IsSupported => {
                    Self::InappropriateFallback
                }
                PeerMisbehaved::InvalidKeyShare
                | PeerMisbehaved::MissingKeyShare
                | PeerMisbehaved::WrongGroupForKeyShare
                | PeerMisbehaved::SelectedUnofferedKxGroup => Self::KeyExchangeFailure,
                PeerMisbehaved::SelectedUnofferedCipherSuite => Self::CipherSuiteMismatch,
                PeerMisbehaved::SelectedUnofferedApplicationProtocol => Self::NoApplicationProtocol,
                _ => Self::UnknownFailure,
            },
            RustlsError::NoApplicationProtocol => Self::NoApplicationProtocol,
            RustlsError::DecryptError => Self::DecryptionFailed,
            RustlsError::InappropriateMessage { .. }
            | RustlsError::InappropriateHandshakeMessage { .. }
            | RustlsError::InvalidMessage(_) => Self::UnexpectedMessage,
            RustlsError::AlertReceived(alert) => Self::of_alert(*alert),
            _ => Self::UnknownFailure,
        }
    }

    fn of_certificate(error: &CertificateError) -> Self {
        match error {
            CertificateError::BadEncoding => Self::CertificateMalformed,
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                Self::CertificateExpired
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                Self::CertificateNotYetValid
            }
            CertificateError::Revoked => Self::CertificateRevoked,
            CertificateError::UnknownIssuer => Self::CertificateAuthorityInvalid,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                Self::CertificateHostnameMismatch
            }
            CertificateError::BadSignature => Self::SignatureVerificationFailed,
            _ => Self::CertificateVerificationFailed,
        }
    }

    fn of_alert(alert: AlertDescription) -> Self {
        match alert {
            AlertDescription::BadCertificate
            | AlertDescription::UnsupportedCertificate
            | AlertDescription::CertificateUnknown
            | AlertDescription::CertificateRequired
            | AlertDescription::NoCertificate
            | AlertDescription::AccessDenied => Self::CertificateVerificationFailed,
            AlertDescription::CertificateRevoked => Self::CertificateRevoked,
            AlertDescription::CertificateExpired => Self::CertificateExpired,
            AlertDescription::UnknownCA => Self::CertificateAuthorityInvalid,
            AlertDescription::ProtocolVersion => Self::ProtocolVersionUnsupported,
            AlertDescription::InappropriateFallback => Self::InappropriateFallback,
            AlertDescription::NoApplicationProtocol => Self::NoApplicationProtocol,
            AlertDescription::DecryptError => Self::SignatureVerificationFailed,
            AlertDescription::BadRecordMac | AlertDescription::DecryptionFailed => {
                Self::DecryptionFailed
            }
            AlertDescription::UnexpectedMessage => Self::UnexpectedMessage,
            AlertDescription::CloseNotify | AlertDescription::UserCanceled => {
                Self::PeerConnectionClosed
            }
            _ => Self::UnknownFailure,
        }
    }
}

/// One finished TLS handshake, successful or not (A118).
///
/// Given to [`ClientTls::observe_handshakes`] and
/// [`ServerTls::observe_handshakes`]. It holds no key material.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TlsHandshakeEvent {
    /// How it ended.
    pub result: TlsHandshakeResult,
    /// Details of a failure. Parts of it can come from the peer, so do not
    /// use it as a metric label.
    pub error: Option<String>,
    /// Whether an earlier session was resumed. Unknown after a failure.
    pub resumed: Option<bool>,
    /// Target of the channel. A server has none.
    pub target: Option<Arc<str>>,
    /// The xDS cluster that the connection is for.
    pub backend_service: Option<Arc<str>>,
    /// Time since the TCP connection was handed over.
    pub duration: Duration,
    /// Addresses of the connection.
    pub tcp: TcpStats,
}

type Observer = Arc<dyn Fn(&TlsHandshakeEvent) + Send + Sync>;

/// Who to tell about handshakes, and what to say about their purpose.
#[derive(Clone, Default)]
pub(super) struct Reports {
    observers: Vec<Observer>,
    target: Option<Arc<str>>,
    backend_service: Option<Arc<str>>,
}

impl Reports {
    fn start(
        &self,
        tcp: impl FnOnce() -> TcpStats,
        begun: Instant,
        limit: Duration,
    ) -> Option<Box<Pending<'_>>> {
        (!self.observers.is_empty()).then(|| {
            Box::new(Pending {
                reports: self,
                tcp: tcp(),
                started: Instant::now(),
                begun,
                limit,
                reported: false,
            })
        })
    }
}

/// A handshake in progress.
struct Pending<'a> {
    reports: &'a Reports,
    tcp: TcpStats,
    started: Instant,
    /// When the time limit started, which can be before TLS did.
    begun: Instant,
    limit: Duration,
    reported: bool,
}

impl Pending<'_> {
    fn report(
        &mut self,
        result: TlsHandshakeResult,
        error: Option<String>,
        kind: Option<HandshakeKind>,
    ) {
        self.reported = true;
        let event = TlsHandshakeEvent {
            result,
            error,
            resumed: kind.map(|kind| kind == HandshakeKind::Resumed),
            target: self.reports.target.clone(),
            backend_service: self.reports.backend_service.clone(),
            duration: self.started.elapsed(),
            tcp: self.tcp.clone(),
        };
        for observer in &self.reports.observers {
            observer(&event);
        }
    }

    fn finish<T, E: Error + 'static>(
        &mut self,
        outcome: &Result<T, E>,
        kind: impl FnOnce(&T) -> Option<HandshakeKind>,
    ) {
        match outcome {
            Ok(stream) => self.report(TlsHandshakeResult::Success, None, kind(stream)),
            Err(error) => {
                let result = TlsHandshakeResult::of(error);
                self.report(result, Some(error.to_string()), None);
            }
        }
    }
}

impl Drop for Pending<'_> {
    /// Whoever limits the time drops the handshake. So does a caller that no
    /// longer wants the connection, or found a faster one. That is no failure.
    fn drop(&mut self) {
        // The limit was set just before `begun`, so it can fire slightly early.
        const SLACK: Duration = Duration::from_millis(5);
        if !self.reported && self.begun.elapsed().saturating_add(SLACK) >= self.limit {
            self.report(TlsHandshakeResult::HandshakeTimeout, None, None);
        }
    }
}

impl ClientTls {
    /// Call `observer` after every handshake, successful or not (A118).
    ///
    /// A handshake is not reported if its caller gave up on it before the
    /// time limit, or if another address connected first. Observers add up.
    /// They run on the connecting task and must not block.
    /// `otel::Metrics::count_client_handshakes` counts them with OpenTelemetry.
    #[must_use]
    pub fn observe_handshakes(
        mut self,
        observer: impl Fn(&TlsHandshakeEvent) + Send + Sync + 'static,
    ) -> Self {
        self.reports.observers.push(Arc::new(observer));
        self
    }

    /// Report handshakes as made for this channel target.
    pub(crate) fn for_target(mut self, target: &str) -> Self {
        if !self.reports.observers.is_empty() {
            self.reports.target = Some(target.into());
        }
        self
    }

    /// Report handshakes as made for this xDS cluster.
    #[cfg(feature = "xds")]
    pub(crate) fn for_backend_service(mut self, cluster: &str) -> Self {
        if !self.reports.observers.is_empty() {
            self.reports.backend_service = Some(cluster.into());
        }
        self
    }

    /// [`Self::connect`], and report the result. The caller drops the future
    /// once `limit` has passed since `begun`.
    pub(crate) async fn connect_reported(
        &self,
        tcp: TcpStream,
        begun: Instant,
        limit: Duration,
    ) -> Result<tokio_rustls::client::TlsStream<TcpStream>, Status> {
        let mut pending = self.reports.start(|| TcpStats::of(&tcp), begun, limit);
        let outcome = self.connect(tcp).await;
        if let Some(pending) = &mut pending {
            pending.finish(&outcome, |stream| stream.get_ref().1.handshake_kind());
        }
        outcome
    }

    /// [`Self::connect_reported`] over a stream that the application opened.
    pub(crate) async fn connect_io_reported<IO>(
        &self,
        io: IO,
        begun: Instant,
        limit: Duration,
    ) -> Result<tokio_rustls::client::TlsStream<IO>, Status>
    where
        IO: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        let mut pending = self.reports.start(TcpStats::default, begun, limit);
        let outcome = self.connect_io(io).await;
        if let Some(pending) = &mut pending {
            pending.finish(&outcome, |stream| stream.get_ref().1.handshake_kind());
        }
        outcome
    }
}

impl ServerTls {
    /// Call `observer` after every handshake, successful or not (A118).
    ///
    /// Observers add up. They run on the accepting task and must not block.
    /// `otel::Metrics::count_server_handshakes` counts them with OpenTelemetry.
    #[must_use]
    pub fn observe_handshakes(
        mut self,
        observer: impl Fn(&TlsHandshakeEvent) + Send + Sync + 'static,
    ) -> Self {
        self.reports.observers.push(Arc::new(observer));
        self
    }

    /// [`Self::accept`], and report the result. The caller drops the future
    /// after `limit`.
    pub(crate) async fn accept_reported(
        &self,
        tcp: TcpStream,
        limit: Duration,
    ) -> Result<tokio_rustls::server::TlsStream<TcpStream>, io::Error> {
        let mut pending = self
            .reports
            .start(|| TcpStats::of(&tcp), Instant::now(), limit);
        let outcome = self.accept(tcp).await;
        if let Some(pending) = &mut pending {
            pending.finish(&outcome, |stream| stream.get_ref().1.handshake_kind());
        }
        outcome
    }
}
