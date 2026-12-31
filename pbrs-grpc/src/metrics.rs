//! What happens to a channel's connections and in its load balancing, for
//! metrics (A78, A89, A91, A94).
//!
//! `otel::channel::observe` adds a recorder for the whole process. Until then
//! nothing here does more than read one flag, and never for each call. Without
//! the `otel` feature the flag is a constant.

use crate::resolver::ResolvedAddress;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

/// Where an endpoint is, as metric labels. Empty if not known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) backend_service: Arc<str>,
    pub(crate) locality: Arc<str>,
}

/// The labels of one channel.
#[derive(Debug)]
pub(crate) struct Scope {
    target: Arc<str>,
    secure: bool,
    #[expect(
        clippy::disallowed_types,
        reason = "held only to copy or replace the map"
    )]
    places: std::sync::RwLock<Places>,
}

#[derive(Debug, Default)]
struct Places {
    /// For calls that did not reach an endpoint.
    default: Arc<Place>,
    endpoints: HashMap<ResolvedAddress, Arc<Place>>,
}

impl Scope {
    pub(crate) fn new(target: &str, secure: bool) -> Arc<Self> {
        Arc::new(Self {
            target: Arc::from(target),
            secure,
            places: Default::default(),
        })
    }

    #[cfg(feature = "xds")]
    pub(crate) fn locate(
        &self,
        default: Arc<Place>,
        endpoints: HashMap<ResolvedAddress, Arc<Place>>,
    ) {
        let mut places = self
            .places
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *places = Places { default, endpoints };
    }

    /// Labels for the endpoint at `address`, or for none in particular.
    pub(crate) fn place(&self, address: Option<&ResolvedAddress>) -> Arc<Place> {
        let places = self
            .places
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let found = address.and_then(|address| places.endpoints.get(address));
        Arc::clone(found.unwrap_or(&places.default))
    }
}

#[cfg_attr(not(feature = "otel"), expect(dead_code, reason = "nothing reads it"))]
pub(crate) enum Event<'a> {
    Connected {
        secure: bool,
    },
    ConnectFailed,
    Disconnected {
        secure: bool,
        error: &'a str,
    },
    /// A weighted round robin schedule was built. Unusable weights are zero.
    Schedule {
        weights: &'a [f64],
        not_yet_usable: u64,
        stale: u64,
        fallback: bool,
    },
    /// Outlier detection found an endpoint, and why it did not eject it.
    Ejection {
        method: &'static str,
        unenforced: Option<&'static str>,
    },
}

pub(crate) trait Recorder: Send + Sync {
    fn record(&self, target: &str, place: &Place, event: &Event<'_>);
}

type Recorders = Arc<[Arc<dyn Recorder>]>;

#[cfg(feature = "otel")]
mod installed {
    use super::{Recorder, Recorders};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, PoisonError};

    static RECORDING: AtomicBool = AtomicBool::new(false);
    #[expect(clippy::disallowed_types, reason = "held only to copy or replace")]
    static RECORDERS: std::sync::RwLock<Option<Recorders>> = std::sync::RwLock::new(None);

    pub(crate) fn install(recorder: Arc<dyn Recorder>) {
        let mut all = RECORDERS.write().unwrap_or_else(PoisonError::into_inner);
        let known = all.iter().flat_map(|all| all.iter().cloned());
        *all = Some(known.chain([recorder]).collect());
        RECORDING.store(true, Ordering::Release);
    }

    #[inline]
    pub(crate) fn recording() -> bool {
        RECORDING.load(Ordering::Acquire)
    }

    pub(super) fn recorders() -> Option<Recorders> {
        if !recording() {
            return None;
        }
        let all = RECORDERS.read().unwrap_or_else(PoisonError::into_inner);
        all.clone()
    }
}

#[cfg(not(feature = "otel"))]
mod installed {
    pub(crate) const fn recording() -> bool {
        false
    }

    pub(super) const fn recorders() -> Option<super::Recorders> {
        None
    }
}

#[cfg(feature = "otel")]
pub(crate) use installed::install;
use installed::recorders;
pub(crate) use installed::recording;

thread_local! {
    static CURRENT: RefCell<Option<Arc<Scope>>> = const { RefCell::new(None) };
}

/// Load balancing policies do not know their channel. They run inside this.
pub(crate) struct Entered(());

/// Attribute what policies report on this thread to `scope`. Policy calls
/// never suspend, so the thread stays the same until the result drops.
pub(crate) fn enter(scope: Option<&Arc<Scope>>) -> Option<Entered> {
    let scope = scope.filter(|_| recording())?;
    CURRENT.with_borrow_mut(|current| *current = Some(Arc::clone(scope)));
    Some(Entered(()))
}

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.with_borrow_mut(|current| *current = None);
    }
}

/// Report from a policy about the endpoint at `address`.
pub(crate) fn from_policy(address: Option<&ResolvedAddress>, event: &Event<'_>) {
    let Some(recorders) = recorders() else { return };
    let Some(scope) = CURRENT.with_borrow(Clone::clone) else {
        return;
    };
    let place = scope.place(address);
    for recorder in recorders.iter() {
        recorder.record(&scope.target, &place, event);
    }
}

/// The channel and endpoint that a dial is for.
#[derive(Clone, Debug)]
pub(crate) struct Subchannel {
    scope: Arc<Scope>,
    place: Arc<Place>,
}

impl Subchannel {
    pub(crate) fn new(scope: Arc<Scope>) -> Self {
        let place = scope.place(None);
        Self { scope, place }
    }

    pub(crate) fn scope(&self) -> &Arc<Scope> {
        &self.scope
    }

    pub(crate) fn at(&mut self, address: &ResolvedAddress) {
        if recording() {
            self.place = self.scope.place(Some(address));
        }
    }

    pub(crate) fn failed(&self) {
        for recorder in recorders().iter().flat_map(|all| all.iter()) {
            recorder.record(&self.scope.target, &self.place, &Event::ConnectFailed);
        }
    }

    pub(crate) fn connected(&self) -> Option<Open> {
        let open = Open {
            recorders: recorders()?,
            subchannel: self.clone(),
            error: "subchannel shutdown".into(),
        };
        open.record(&Event::Connected {
            secure: self.scope.secure,
        });
        Some(open)
    }
}

/// A connection that was counted as open. Only the recorders that saw it open
/// see it close, so that the number of open connections stays right.
pub(crate) struct Open {
    recorders: Recorders,
    subchannel: Subchannel,
    error: std::borrow::Cow<'static, str>,
}

impl Open {
    /// Why the connection ended, if this side did not end it.
    pub(crate) fn because(&mut self, error: impl Into<std::borrow::Cow<'static, str>>) {
        self.error = error.into();
    }

    fn record(&self, event: &Event<'_>) {
        let Subchannel { scope, place } = &self.subchannel;
        for recorder in self.recorders.iter() {
            recorder.record(&scope.target, place, event);
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.record(&Event::Disconnected {
            secure: self.subchannel.scope.secure,
            error: &self.error,
        });
    }
}
