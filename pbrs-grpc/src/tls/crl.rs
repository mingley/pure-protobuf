//! Where certificate revocation lists come from (A69).

use super::{crls_from_pem, der_tlv};
use crate::status::Status;
use std::collections::HashMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;
use tokio::sync::watch;
use webpki::{CertRevocationList, OwnedCertRevocationList};

/// Supplies the certificate revocation list of an issuer
/// ([A69](https://github.com/grpc/proposal/blob/master/A69-crl-enhancements.md)).
///
/// [`StaticCrlProvider`] and [`DirectoryCrlProvider`] cover most needs. An
/// implementation of your own only looks lists up: signatures, dates and
/// serial numbers are checked for you.
///
/// It is called during handshakes, so it must answer from memory. Load lists
/// elsewhere.
pub trait CrlProvider: Send + Sync + 'static {
    /// The current lists of the issuer of a certificate: one, or several if
    /// the issuer splits its list by scope. If none covers the certificate,
    /// its status is undetermined, and [`RevocationPolicy`] decides.
    fn crls(&self, query: &CrlQuery<'_>) -> Vec<Arc<Crl>>;
}

/// The certificate that a [`CrlProvider`] is asked about. Its chain is not
/// verified yet.
#[derive(Clone, Copy)]
pub struct CrlQuery<'a> {
    pub(super) certificate: &'a [u8],
    pub(super) issuer: &'a [u8],
}

impl fmt::Debug for CrlQuery<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CrlQuery").finish_non_exhaustive()
    }
}

impl<'a> CrlQuery<'a> {
    /// The certificate, DER-encoded.
    #[must_use]
    pub fn certificate(&self) -> &'a [u8] {
        self.certificate
    }

    /// Name of the issuer. It equals [`Crl::issuer`] of the list to return.
    #[must_use]
    pub fn issuer(&self) -> &'a [u8] {
        self.issuer
    }
}

/// A parsed certificate revocation list.
///
/// Delta and indirect lists are rejected, as is any critical extension that
/// cannot be honored.
pub struct Crl {
    pub(super) list: CertRevocationList<'static>,
    /// `YYYYMMDDHHMMSSZ`, which sorts by time.
    issued: String,
}

impl fmt::Debug for Crl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Crl")
            .field("issued", &self.issued)
            .finish_non_exhaustive()
    }
}

impl Crl {
    /// Parse one DER-encoded list.
    pub fn from_der(der: &[u8]) -> Result<Self, Status> {
        let list = OwnedCertRevocationList::from_der(der)
            .map_err(|error| Status::invalid_argument(format!("CRL: {error}")))?;
        let issued =
            this_update(der).ok_or_else(|| Status::invalid_argument("CRL: bad thisUpdate"))?;
        Ok(Self {
            list: list.into(),
            issued,
        })
    }

    /// Parse the contents of a file: any number of PEM blocks, or one DER
    /// list.
    pub fn from_file_contents(contents: &[u8]) -> Result<Vec<Self>, Status> {
        const PEM: &[u8] = b"-----BEGIN";
        if contents.windows(PEM.len()).any(|text| text == PEM) {
            crls_from_pem(contents)?
                .iter()
                .map(|der| Self::from_der(der))
                .collect()
        } else {
            Self::from_der(contents).map(|crl| vec![crl])
        }
    }

    /// Name of the issuer, as [`CrlQuery::issuer`] has it.
    #[must_use]
    pub fn issuer(&self) -> &[u8] {
        self.list.issuer()
    }
}

/// Read when a list was issued. The list is known to be well formed.
fn this_update(mut der: &[u8]) -> Option<String> {
    let (_, mut list) = der_tlv(&mut der)?;
    let (_, mut fields) = der_tlv(&mut list)?;
    // Optional version, then the signature algorithm and the issuer.
    if fields.first() == Some(&0x02) {
        der_tlv(&mut fields)?;
    }
    der_tlv(&mut fields)?;
    der_tlv(&mut fields)?;
    let (tag, time) = der_tlv(&mut fields)?;
    let time = std::str::from_utf8(time).ok()?;
    match tag {
        // UTCTime has two digits for the years 1950 to 2049.
        0x17 => Some(format!("{}{time}", if time < "50" { "20" } else { "19" })),
        0x18 => Some(time.to_owned()),
        _ => None,
    }
}

/// What to do about a certificate that is not known to be good (A69).
///
/// The default refuses it. A revoked certificate is refused in any case, as is
/// one whose issuer's list has a bad signature.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RevocationPolicy {
    pub(super) allow_undetermined: bool,
    pub(super) allow_expired_crls: bool,
}

impl RevocationPolicy {
    /// Refuse every certificate that is not known to be good.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Accept certificates whose issuer has no list. This fails open: losing
    /// a list disables revocation for its issuer.
    #[must_use]
    pub fn allow_undetermined(mut self, allow: bool) -> Self {
        self.allow_undetermined = allow;
        self
    }

    /// Keep using a list after its `nextUpdate`, as other gRPC
    /// implementations do. The certificates it names stay revoked, and later
    /// revocations are missed until a new list arrives.
    #[must_use]
    pub fn allow_expired_crls(mut self, allow: bool) -> Self {
        self.allow_expired_crls = allow;
        self
    }
}

/// Lists by issuer, the latest first. An issuer may split its list by scope,
/// such as leaves and CA certificates. Of two with one scope, the later wins.
#[derive(Clone, Debug, Default)]
struct Lists(HashMap<Box<[u8]>, Vec<Arc<Crl>>>);

impl Lists {
    fn add(&mut self, mut crl: Arc<Crl>) {
        let lists = self.0.entry(crl.issuer().into()).or_default();
        let same = |other: &Arc<Crl>| {
            other.list.issuing_distribution_point() == crl.list.issuing_distribution_point()
        };
        if let Some(index) = lists.iter().position(same) {
            let other = lists.remove(index);
            if other.issued > crl.issued {
                crl = other;
            }
        }
        let place = lists.partition_point(|other| other.issued > crl.issued);
        lists.insert(place, crl);
    }

    fn get(&self, query: &CrlQuery<'_>) -> Vec<Arc<Crl>> {
        self.0.get(query.issuer).cloned().unwrap_or_default()
    }
}

/// Revocation lists that never change (A69).
#[derive(Debug)]
pub struct StaticCrlProvider {
    lists: Lists,
}

impl StaticCrlProvider {
    /// Parse the contents of CRL files, in PEM or DER. One that does not
    /// parse is an error.
    pub fn new<I>(files: I) -> Result<Self, Status>
    where
        I: IntoIterator,
        I::Item: AsRef<[u8]>,
    {
        let mut lists = Lists::default();
        for file in files {
            for crl in Crl::from_file_contents(file.as_ref())? {
                lists.add(Arc::new(crl));
            }
        }
        Ok(Self { lists })
    }
}

impl CrlProvider for StaticCrlProvider {
    fn crls(&self, query: &CrlQuery<'_>) -> Vec<Arc<Crl>> {
        self.lists.get(query)
    }
}

type OnError = Box<dyn Fn(&Status) + Send>;

/// Revocation lists from a directory that is read again periodically (A69).
///
/// Every file in the directory must be a CRL, in PEM or DER, under any name.
/// Subdirectories are skipped. Replace files by renaming, so that none is
/// read half written.
///
/// If every file can be read, the directory is the truth: a list that is gone
/// from it is dropped. If one cannot, the others are still updated and no list
/// is dropped, because nobody knows whose list the bad file was.
///
/// Reading happens on a thread of its own, which stops when the provider is
/// dropped.
///
/// ```no_run
/// # use pbrs_grpc::{DirectoryCrlProvider, Identity, RevocationPolicy, ServerTls};
/// # use std::{sync::Arc, time::Duration};
/// # async fn example(identity: Identity, ca: &[u8]) -> Result<(), pbrs_grpc::Status> {
/// let crls = DirectoryCrlProvider::builder("/etc/crls")
///     .refresh_interval(Duration::from_secs(600))
///     .on_error(|error| eprintln!("{error}"))
///     .start()?;
/// let tls = ServerTls::builder()
///     .identity(identity)
///     .client_ca(ca)
///     .crls(Arc::new(crls), RevocationPolicy::new())
///     .build()
///     .await?;
/// # Ok(())
/// # }
/// ```
pub struct DirectoryCrlProvider {
    lists: watch::Receiver<Lists>,
    /// Dropping it stops the thread.
    _running: mpsc::Sender<()>,
}

impl fmt::Debug for DirectoryCrlProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectoryCrlProvider")
            .field("lists", &self.lists.borrow().0.len())
            .finish_non_exhaustive()
    }
}

impl DirectoryCrlProvider {
    /// Read lists from `directory`, every hour unless told otherwise.
    pub fn builder(directory: impl Into<PathBuf>) -> DirectoryCrlProviderBuilder {
        DirectoryCrlProviderBuilder {
            directory: directory.into(),
            interval: Duration::from_secs(3600),
            on_error: None,
        }
    }
}

impl CrlProvider for DirectoryCrlProvider {
    fn crls(&self, query: &CrlQuery<'_>) -> Vec<Arc<Crl>> {
        self.lists.borrow().get(query)
    }
}

/// Settings of a [`DirectoryCrlProvider`].
#[must_use = "call start"]
pub struct DirectoryCrlProviderBuilder {
    directory: PathBuf,
    interval: Duration,
    on_error: Option<OnError>,
}

impl fmt::Debug for DirectoryCrlProviderBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DirectoryCrlProviderBuilder")
            .field("directory", &self.directory)
            .field("interval", &self.interval)
            .finish_non_exhaustive()
    }
}

impl DirectoryCrlProviderBuilder {
    /// Time between two readings of the directory.
    pub fn refresh_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// Be told what went wrong, at most once per reading, with every file
    /// that failed. Failures are also logged. The first reading reports from
    /// [`Self::start`], later ones from the provider's thread.
    pub fn on_error(mut self, callback: impl Fn(&Status) + Send + 'static) -> Self {
        self.on_error = Some(Box::new(callback));
        self
    }

    /// Read the directory, then keep reading it in the background.
    ///
    /// This blocks for the first reading, so that no handshake can come
    /// before it. A directory that cannot be read is not an error here: it is
    /// reported like any later failure, and certificates stay undetermined.
    /// An interval of zero is [`InvalidArgument`](crate::Code::InvalidArgument).
    pub fn start(self) -> Result<DirectoryCrlProvider, Status> {
        let Self {
            directory,
            interval,
            on_error,
        } = self;
        if interval.is_zero() {
            return Err(Status::invalid_argument("CRL refresh interval is zero"));
        }
        let read = move |lists: &watch::Sender<Lists>| {
            let (found, error) = read_directory(&directory);
            // A list that changed hands during the reading would be lost, but
            // this is the only writer.
            let mut next = if error.is_some() {
                lists.borrow().clone()
            } else {
                Lists::default()
            };
            // The unreadable file may have held the latest list of an issuer
            // that has an older one in another file.
            found
                .0
                .into_values()
                .flatten()
                .for_each(|crl| next.add(crl));
            lists.send_replace(next);
            let Some(error) = error else { return };
            tracing::warn!(%error, "keeping the previous CRLs of unreadable files");
            if let Some(callback) = &on_error {
                // A panic must not end the refresh and leave old lists behind.
                if catch_unwind(AssertUnwindSafe(|| callback(&error))).is_err() {
                    tracing::error!("the CRL error callback panicked");
                }
            }
        };
        let (sender, lists) = watch::channel(Lists::default());
        read(&sender);
        let (running, stopped) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("pbrs-grpc-crls".to_owned())
            .spawn(move || {
                while stopped.recv_timeout(interval) == Err(RecvTimeoutError::Timeout) {
                    read(&sender);
                }
            })
            .map_err(|error| Status::unavailable(format!("CRL thread: {error}")))?;
        Ok(DirectoryCrlProvider {
            lists,
            _running: running,
        })
    }
}

/// The lists that could be read, and the files that could not.
fn read_directory(directory: &Path) -> (Lists, Option<Status>) {
    let mut lists = Lists::default();
    let mut failures = Vec::new();
    match std::fs::read_dir(directory) {
        Err(error) => failures.push(format!("{}: {error}", directory.display())),
        Ok(entries) => {
            for entry in entries {
                let read = match entry {
                    Err(error) => Err(format!("{}: {error}", directory.display())),
                    Ok(entry) => {
                        let path = entry.path();
                        read_file(&path).map_err(|error| format!("{}: {error}", path.display()))
                    }
                };
                match read {
                    Ok(found) => found.into_iter().for_each(|crl| lists.add(Arc::new(crl))),
                    Err(error) => failures.push(error),
                }
            }
        }
    }
    let error = (!failures.is_empty())
        .then(|| Status::unavailable(format!("CRL directory: {}", failures.join("; "))));
    (lists, error)
}

fn read_file(path: &Path) -> Result<Vec<Crl>, String> {
    // Follows links, as mounted Kubernetes volumes need.
    let kind = std::fs::metadata(path).map_err(|error| error.to_string())?;
    if kind.is_dir() {
        return Ok(Vec::new());
    }
    if !kind.is_file() {
        // Reading a pipe could wait forever.
        return Err("not a regular file".to_owned());
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "runs at startup or on the provider's own thread"
    )]
    let contents = std::fs::read(path).map_err(|error| error.to_string())?;
    Crl::from_file_contents(&contents).map_err(|status| status.message().to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods, reason = "small local test files")]

    use super::*;

    #[test]
    fn an_unreadable_file_does_not_bring_back_an_older_list() {
        const OLD: &[u8] = include_bytes!("../../tests/tls_data/workload/a-none.crl");
        const NEW: &[u8] = include_bytes!("../../tests/tls_data/workload/a-revokes-app.crl");
        let directory =
            std::env::temp_dir().join(format!("pbrs-crl-rollback-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("directory");
        std::fs::write(directory.join("old"), OLD).expect("old");
        std::fs::write(directory.join("new"), NEW).expect("new");
        let (reported, failures) = mpsc::channel();
        let provider = DirectoryCrlProvider::builder(&directory)
            .refresh_interval(std::time::Duration::from_millis(10))
            .on_error(move |error| drop(reported.send(error.clone())))
            .start()
            .expect("provider");
        let issued = || {
            let lists = provider.lists.borrow();
            let list = lists.0.values().flatten().next().expect("a list");
            list.issued.clone()
        };
        let newest = issued();
        std::fs::write(directory.join("new"), "damaged").expect("damage");
        for _ in 0..3 {
            failures
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("reported");
        }
        assert_eq!(issued(), newest);
        // Removing the file is a decision, and brings the other list back.
        std::fs::remove_file(directory.join("new")).expect("remove");
        for _ in 0..1000 {
            if issued() < newest {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(issued() < newest);
        std::fs::remove_dir_all(&directory).expect("clean up");
    }
}
