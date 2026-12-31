//! Load balancing policies written outside this crate.
//!
//! The channel dials endpoints, backs off after failures and follows health
//! checks. A policy only chooses among the endpoints that can take a call.

use super::{HealthSignal, KeyedPick, KeyedRoundRobin, Pick, Readiness, Selection};
use crate::metadata::Metadata;
use crate::orca::OrcaLoadReport;
use crate::resolver::{ResolvedAddress, ResolvedEndpoint};
use crate::short_lock::Mutex;
use crate::status::{Code, Status};
use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;
use tokio::sync::watch;
use tokio::time::Instant;

/// A load balancing policy for one channel, or for one part of it when it is
/// the child of another policy.
///
/// [`LbPolicyFactory::build`](super::LbPolicyFactory::build) creates it from
/// the options in the service config. State that must outlive a change of
/// endpoints, such as counters, belongs here, and state for one set of
/// endpoints in the [`EndpointPicker`].
pub trait LoadBalancer: Send + Sync + 'static {
    /// Prepare to pick among `endpoints`, which is never empty and follows
    /// the resolver's order.
    ///
    /// The channel calls this again whenever an endpoint is added, removed,
    /// fails to connect, becomes eligible for another attempt or changes its
    /// health. Connections are made when an endpoint is first picked, so an
    /// endpoint here may not be connected yet.
    fn picker(&self, endpoints: &[ResolvedEndpoint]) -> Box<dyn EndpointPicker>;
}

/// Chooses an endpoint for each attempt of each call.
pub trait EndpointPicker: Send + Sync + 'static {
    /// Pick from the endpoints that this picker was made for. This runs on
    /// the path of every call and must not block.
    fn pick(&self, call: &PickContext<'_>) -> PickResult;
}

/// The call that needs an endpoint.
pub struct PickContext<'a> {
    request: Option<crate::client::pool::RequestMetadata<'a>>,
}

impl PickContext<'_> {
    /// The method path, such as `/helloworld.Greeter/SayHello`. Empty when
    /// the policy is used without a call.
    #[must_use]
    pub fn path(&self) -> &str {
        self.request.as_ref().map_or("", |request| request.path())
    }

    /// The request metadata, after the channel's interceptors ran.
    #[must_use]
    pub fn metadata(&self) -> Cow<'_, Metadata> {
        match &self.request {
            Some(request) => request.metadata(),
            None => Cow::Owned(Metadata::new()),
        }
    }
}

impl fmt::Debug for PickContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Metadata can hold credentials.
        f.debug_struct("PickContext")
            .field("path", &self.path())
            .finish_non_exhaustive()
    }
}

/// What an [`EndpointPicker`] decided.
pub struct PickResult(Choice);

enum Choice {
    Endpoint {
        index: usize,
        finished: Option<Finished>,
    },
    Wait,
    Fail(Status),
}

impl PickResult {
    /// Send the call to the endpoint at `index` in the slice that
    /// [`LoadBalancer::picker`] received.
    #[must_use]
    pub fn endpoint(index: usize) -> Self {
        Self(Choice::Endpoint {
            index,
            finished: None,
        })
    }

    /// Like [`Self::endpoint`], and run `finished` once when the attempt is
    /// over. Policies that track load use this to count calls in progress.
    #[must_use]
    pub fn endpoint_with(
        index: usize,
        finished: impl FnOnce(&PickOutcome<'_>) + Send + Sync + 'static,
    ) -> Self {
        Self(Choice::Endpoint {
            index,
            finished: Some(Finished(Some(Box::new(finished)))),
        })
    }

    /// No endpoint suits this call now. A wait-for-ready call waits for the
    /// next picker. Other calls fail with `UNAVAILABLE`.
    #[must_use]
    pub fn wait() -> Self {
        Self(Choice::Wait)
    }

    /// Fail the call. A wait-for-ready call tries again.
    #[must_use]
    pub fn fail(status: Status) -> Self {
        Self(Choice::Fail(status))
    }
}

impl fmt::Debug for PickResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Choice::Endpoint { index, .. } => f.debug_tuple("Endpoint").field(index).finish(),
            Choice::Wait => f.write_str("Wait"),
            Choice::Fail(status) => f.debug_tuple("Fail").field(status).finish(),
        }
    }
}

/// How an attempt ended.
#[derive(Debug)]
pub struct PickOutcome<'a> {
    code: Option<Code>,
    load: Option<&'a OrcaLoadReport>,
}

impl PickOutcome<'_> {
    /// The final status code. `None` when the attempt ended without one:
    /// the connection could not be made, or the caller gave up.
    #[must_use]
    pub fn code(&self) -> Option<Code> {
        self.code
    }

    /// The ORCA load report in the trailers, if the backend sent one.
    #[must_use]
    pub fn load(&self) -> Option<&OrcaLoadReport> {
        self.load
    }
}

type OnFinish = Box<dyn FnOnce(&PickOutcome<'_>) + Send + Sync>;

/// Runs the policy's callback once, at the latest when dropped.
pub(crate) struct Finished(Option<OnFinish>);

impl Finished {
    pub(crate) fn run(mut self, code: Code, load: Option<&OrcaLoadReport>) {
        if let Some(finished) = self.0.take() {
            finished(&PickOutcome {
                code: Some(code),
                load,
            });
        }
    }
}

impl Drop for Finished {
    fn drop(&mut self) {
        if let Some(finished) = self.0.take() {
            finished(&PickOutcome {
                code: None,
                load: None,
            });
        }
    }
}

/// A running [`LoadBalancer`] with the connection state it relies on.
pub struct CustomPolicy {
    name: String,
    balancer: Arc<dyn LoadBalancer>,
    /// Tracks which addresses can take calls. Its rotation is not used.
    core: KeyedRoundRobin<ResolvedAddress>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    endpoints: Vec<ResolvedEndpoint>,
    current: Option<Current>,
}

struct Current {
    generation: u64,
    /// When an endpoint that failed becomes eligible again.
    expires: Option<Instant>,
    ready: Vec<ResolvedAddress>,
    picker: Option<Box<dyn EndpointPicker>>,
}

impl fmt::Debug for CustomPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomPolicy")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl CustomPolicy {
    pub(super) fn new(name: &str, balancer: Arc<dyn LoadBalancer>) -> Arc<Self> {
        Arc::new(Self {
            name: name.to_owned(),
            balancer,
            core: KeyedRoundRobin::new(),
            state: Mutex::default(),
        })
    }

    /// The policy's name in `loadBalancingConfig`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(super) async fn update_endpoints(&self, endpoints: Vec<ResolvedEndpoint>) {
        let mut state = self.state.lock().await;
        if state.endpoints == endpoints {
            return;
        }
        let addresses = endpoints.iter().map(|e| e.address.clone()).collect();
        state.endpoints = endpoints;
        // Weights can change while the addresses stay the same.
        state.current = None;
        self.core.update(addresses).await;
    }

    pub(super) async fn pick_tracked(&self, selection: Option<&mut Selection<'_>>) -> Pick {
        let mut state = self.state.lock().await;
        let generation = self.core.generation();
        let stale = state.current.as_ref().is_none_or(|current| {
            current.generation != generation
                || current.expires.is_some_and(|at| at <= Instant::now())
        });
        if stale {
            let (eligible, expires) = self.core.eligible().await;
            let ready: Vec<_> = state
                .endpoints
                .iter()
                .filter(|endpoint| eligible.contains(&endpoint.address))
                .cloned()
                .collect();
            state.current = Some(Current {
                generation,
                expires,
                picker: (!ready.is_empty()).then(|| self.balancer.picker(&ready)),
                ready: ready.into_iter().map(|endpoint| endpoint.address).collect(),
            });
        }
        let Some(Current {
            ready,
            picker: Some(picker),
            ..
        }) = &state.current
        else {
            return match self.core.pick().await {
                KeyedPick::Fail(status) => Pick::Fail(status),
                KeyedPick::Wait => Pick::Wait,
                // It became eligible just now. The next picker includes it.
                KeyedPick::Use(address) => Pick::Use(address),
            };
        };
        let context = PickContext {
            request: selection.as_ref().and_then(|selection| selection.request),
        };
        match picker.pick(&context).0 {
            Choice::Wait => Pick::Wait,
            Choice::Fail(status) => Pick::Fail(status),
            Choice::Endpoint { index, finished } => match ready.get(index) {
                Some(address) => {
                    if let Some(selection) = selection {
                        selection.reports.finished = finished;
                    }
                    Pick::Use(address.clone())
                }
                None => Pick::Fail(Status::internal(format!(
                    "load balancing policy {:?} picked endpoint {index} of {}",
                    self.name,
                    ready.len()
                ))),
            },
        }
    }

    pub(super) fn watch(&self) -> watch::Receiver<u64> {
        self.core.watch()
    }

    pub(super) async fn readiness(&self) -> Readiness {
        self.core.readiness().await
    }

    pub(super) async fn note_success(&self, address: &ResolvedAddress) {
        self.core.note_success(address).await;
    }

    pub(super) async fn note_failure(&self, address: &ResolvedAddress, status: Status) {
        self.core.note_failure(address, status).await;
    }

    pub(super) async fn note_health_pending(&self, address: &ResolvedAddress) -> bool {
        self.core.note_health_pending(address).await
    }

    pub(super) async fn note_health_gone(&self, address: &ResolvedAddress) {
        self.core.note_health_gone(address).await;
    }

    pub(super) async fn note_health(&self, address: &ResolvedAddress, signal: HealthSignal) {
        self.core.note_health(address, signal).await;
    }

    pub(super) async fn health_of(&self, address: &ResolvedAddress) -> Option<HealthSignal> {
        self.core.health_of(address).await
    }
}
