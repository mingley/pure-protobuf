//! TLS configurations built from files that are read again as they age.

use super::spiffe::SpiffeBundleMap;
use super::verify::Trust;
use super::{Identity, provider, roots_from_pem};
use crate::short_lock::Mutex;
use crate::status::Status;
use rustls::sign::CertifiedKey;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// Default of the `file_watcher` certificate provider.
pub(crate) const REFRESH_INTERVAL: Duration = Duration::from_secs(600);

pub(crate) enum KeySource {
    Fixed(Arc<CertifiedKey>),
    Files { certificate: PathBuf, key: PathBuf },
}

pub(crate) enum TrustSource {
    Fixed(Arc<Trust>),
    CaFile(PathBuf),
    SpiffeFile(PathBuf),
    #[cfg(feature = "xds")]
    System,
}

/// What a configuration is made of.
#[derive(Clone)]
pub(crate) struct Material {
    pub(crate) identity: Option<Arc<CertifiedKey>>,
    pub(crate) trust: Option<Arc<Trust>>,
}

/// Supplies the configuration of each new connection.
///
/// The certificate and the trusted roots are read independently. If one is
/// damaged, its last good version stays in use and the other still changes.
/// New material makes a new configuration, so no session from before a change
/// is resumed after it.
pub(crate) struct ConfigSource<C> {
    identity: Option<KeySource>,
    trust: Option<TrustSource>,
    assemble: Assemble<C>,
    current: Refreshing<Loaded<C>>,
}

type Assemble<C> = Box<dyn Fn(Material) -> Result<C, Status> + Send + Sync>;

struct Loaded<C> {
    identity: Option<Kept<CertifiedKey>>,
    trust: Option<Kept<Trust>>,
    config: Arc<C>,
}

impl<C> Clone for Loaded<C> {
    fn clone(&self) -> Self {
        Self {
            identity: self.identity.clone(),
            trust: self.trust.clone(),
            config: Arc::clone(&self.config),
        }
    }
}

/// A parsed value and the contents of the files it came from.
struct Kept<T> {
    contents: Arc<[Vec<u8>]>,
    value: Arc<T>,
}

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Self {
            contents: Arc::clone(&self.contents),
            value: Arc::clone(&self.value),
        }
    }
}

impl<T> Kept<T> {
    fn fixed(value: &Arc<T>) -> Self {
        Self {
            contents: Arc::from([]),
            value: Arc::clone(value),
        }
    }
}

fn same<T>(left: Option<&Kept<T>>, right: Option<&Kept<T>>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => Arc::ptr_eq(&left.value, &right.value),
        _ => false,
    }
}

impl<C> fmt::Debug for ConfigSource<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfigSource").finish_non_exhaustive()
    }
}

impl<C> ConfigSource<C> {
    pub(crate) fn new(
        identity: Option<KeySource>,
        trust: Option<TrustSource>,
        refresh: Duration,
        assemble: impl Fn(Material) -> Result<C, Status> + Send + Sync + 'static,
    ) -> Self {
        Self {
            identity,
            trust,
            assemble: Box::new(assemble),
            current: Refreshing::new(refresh),
        }
    }

    pub(crate) async fn config(&self) -> Result<Arc<C>, Status> {
        let load = async |previous: Option<Loaded<C>>| self.load(previous).await;
        self.current.get(load).await.map(|loaded| loaded.config)
    }

    async fn load(&self, previous: Option<Loaded<C>>) -> Result<(Loaded<C>, bool), Status> {
        let (old_identity, old_trust) = match &previous {
            None => (None, None),
            Some(loaded) => (loaded.identity.as_ref(), loaded.trust.as_ref()),
        };
        let mut complete = true;
        let identity = match &self.identity {
            None => None,
            Some(KeySource::Fixed(key)) => Some(Kept::fixed(key)),
            Some(KeySource::Files { certificate, key }) => {
                let (kept, fresh) = refresh(&[certificate, key], old_identity, parse_key).await?;
                complete &= fresh;
                Some(kept)
            }
        };
        let trust = match &self.trust {
            None => None,
            Some(TrustSource::Fixed(trust)) => Some(Kept::fixed(trust)),
            Some(TrustSource::CaFile(path)) => {
                let parse = |files: &[Vec<u8>]| {
                    roots_from_pem(files.first().map_or(&[], Vec::as_slice)).map(Trust::Roots)
                };
                let (kept, fresh) = refresh(&[path], old_trust, parse).await?;
                complete &= fresh;
                Some(kept)
            }
            Some(TrustSource::SpiffeFile(path)) => {
                let parse = |files: &[Vec<u8>]| {
                    SpiffeBundleMap::from_json(files.first().map_or(&[], Vec::as_slice))
                        .map(Trust::Spiffe)
                };
                let (kept, fresh) = refresh(&[path], old_trust, parse).await?;
                complete &= fresh;
                Some(kept)
            }
            #[cfg(feature = "xds")]
            Some(TrustSource::System) => {
                let roots = tokio::task::spawn_blocking(super::system_roots)
                    .await
                    .unwrap_or_else(|error| {
                        Err(Status::internal(format!("system roots: {error}")))
                    });
                let (kept, fresh) = keep(
                    roots.map(|roots| Kept::fixed(&Arc::new(Trust::Roots(roots)))),
                    old_trust,
                )?;
                complete &= fresh;
                Some(kept)
            }
        };
        if let Some(previous) = &previous {
            if same(old_identity, identity.as_ref()) && same(old_trust, trust.as_ref()) {
                return Ok((previous.clone(), complete));
            }
        }
        let config = (self.assemble)(Material {
            identity: identity.as_ref().map(|kept| Arc::clone(&kept.value)),
            trust: trust.as_ref().map(|kept| Arc::clone(&kept.value)),
        });
        let loaded = config.map(|config| Loaded {
            identity,
            trust,
            config: Arc::new(config),
        });
        let (loaded, fresh) = keep(loaded.map_err(unusable), previous.as_ref())?;
        Ok((loaded, complete && fresh))
    }
}

/// Bad files are the environment's fault, not the caller's.
fn unusable(error: Status) -> Status {
    match error.code() {
        crate::Code::InvalidArgument => {
            Status::unavailable(format!("TLS files: {}", error.message()))
        }
        _ => error,
    }
}

/// The new value, or the previous one if there is no new one. The flag tells
/// whether it is new.
fn keep<T: Clone>(new: Result<T, Status>, previous: Option<&T>) -> Result<(T, bool), Status> {
    match (new, previous) {
        (Ok(value), _) => Ok((value, true)),
        (Err(error), Some(previous)) => {
            tracing::warn!(%error, "keeping the previous TLS configuration");
            Ok((previous.clone(), false))
        }
        (Err(error), None) => Err(error),
    }
}

async fn refresh<T>(
    paths: &[&PathBuf],
    previous: Option<&Kept<T>>,
    parse: impl FnOnce(&[Vec<u8>]) -> Result<T, Status>,
) -> Result<(Kept<T>, bool), Status> {
    let read = async {
        let mut contents = Vec::with_capacity(paths.len());
        for path in paths {
            contents.push(read(path).await?);
        }
        if let Some(previous) = previous.filter(|previous| *previous.contents == *contents) {
            return Ok(previous.clone());
        }
        let value = parse(&contents).map_err(|error| {
            let error = unusable(error);
            let names: Vec<_> = paths.iter().map(|path| path.display()).collect();
            Status::new(error.code(), format!("{names:?}: {}", error.message()))
        })?;
        Ok(Kept {
            contents: contents.into(),
            value: Arc::new(value),
        })
    };
    keep(read.await, previous)
}

async fn read(path: &Path) -> Result<Vec<u8>, Status> {
    tokio::fs::read(path)
        .await
        .map_err(|error| Status::unavailable(format!("{}: {error}", path.display())))
}

fn parse_key(files: &[Vec<u8>]) -> Result<CertifiedKey, Status> {
    match files {
        [certificate, key] => certified(Identity::from_pem(certificate, key)?),
        _ => Err(Status::internal("an identity has two files")),
    }
}

/// Checks that the key belongs to the certificate, so a rotation caught half
/// way is noticed.
pub(super) fn certified(identity: Identity) -> Result<CertifiedKey, Status> {
    CertifiedKey::from_der(identity.certs, identity.key, &*provider()?)
        .map_err(|error| Status::invalid_argument(format!("certificate: {error}")))
}

/// A value read from files, and when.
#[derive(Debug)]
struct Refreshing<T> {
    interval: Duration,
    current: Mutex<Option<Aged<T>>>,
}

#[derive(Clone, Debug)]
struct Aged<T> {
    loaded: Instant,
    /// Not everything could be read, so the next connection retries. A
    /// rotation can be caught half way.
    complete: bool,
    value: T,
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
    async fn get(
        &self,
        load: impl AsyncFnOnce(Option<T>) -> Result<(T, bool), Status>,
    ) -> Result<T, Status> {
        let previous = self.current.lock().await.clone();
        if let Some(aged) = &previous {
            if aged.complete && aged.loaded.elapsed() < self.interval {
                return Ok(aged.value.clone());
            }
        }
        let started = Instant::now();
        let (value, complete) = load(previous.map(|aged| aged.value)).await?;
        let mut current = self.current.lock().await;
        // Keep the result of a load that began later.
        if current.as_ref().is_none_or(|other| other.loaded <= started) {
            *current = Some(Aged {
                loaded: started,
                complete,
                value: value.clone(),
            });
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::Refreshing;
    use std::time::Duration;

    #[tokio::test]
    async fn a_parked_load_blocks_no_one_and_cannot_replace_a_newer_value() {
        let cache = Refreshing::new(Duration::from_secs(60));
        let (finish, finished) = tokio::sync::oneshot::channel::<()>();
        let mut parked = std::pin::pin!(cache.get(async |_| {
            finished.await.ok();
            Ok(("old", true))
        }));
        assert!(crate::client::call::poll_now(parked.as_mut()).is_none());
        let next = cache.get(async |_| Ok(("new", true)));
        let next = tokio::time::timeout(Duration::from_secs(5), next);
        assert_eq!(next.await.expect("not blocked").expect("loaded"), "new");
        finish.send(()).expect("still waiting");
        assert_eq!(parked.await.expect("loaded"), "old");
        let cached = cache.get(async |_| Ok(("loaded again", true))).await;
        assert_eq!(cached.expect("cached"), "new");
    }

    #[tokio::test]
    async fn an_incomplete_value_is_used_and_loaded_again() {
        let cache = Refreshing::new(Duration::from_secs(60));
        let first = cache.get(async |_| Ok(("half", false))).await;
        assert_eq!(first.expect("loaded"), "half");
        let second = cache
            .get(async |previous| {
                assert_eq!(previous, Some("half"));
                Ok(("whole", true))
            })
            .await;
        assert_eq!(second.expect("loaded"), "whole");
    }
}
