//! One aggregated discovery stream (A27, A46).
//!
//! The task owns the connection and the per-type protocol state: version,
//! nonce and subscribed names. It reconnects with backoff and replays the
//! subscriptions. What the resources mean is up to the driver, which answers
//! every response with an ACK or a NACK.

use super::bootstrap::Server;
use super::proto::envoy::config::core::v3 as core_pb;
use super::proto::envoy::service::discovery::v3 as discovery_pb;
use super::resource::Kind;
use crate::lb::SharedRng;
use crate::pb::status_pb;
use crate::resolver::ResolverTask;
use crate::status::Status;
use crate::{Request, StreamSender};
use discovery_pb::{AggregatedDiscoveryServiceClient, DiscoveryRequest};
use pbrs::wkt::Any;
use std::collections::BTreeSet;
use std::time::Duration;
use tokio::sync::mpsc;

/// From the driver to the stream.
#[derive(Debug)]
pub(super) enum Command {
    /// The complete set of names wanted for one type.
    Subscribe { kind: Kind, names: BTreeSet<String> },
    /// The verdict on one response. `error` turns the ACK into a NACK.
    Answer {
        kind: Kind,
        version: String,
        nonce: String,
        error: Option<String>,
    },
}

/// From the stream to the driver.
#[derive(Debug)]
pub(super) enum Event {
    /// The connection is up and the subscriptions were sent.
    Connected,
    Response {
        kind: Kind,
        version: String,
        nonce: String,
        resources: Vec<Any>,
    },
    /// The stream ended. `heard` says whether it had delivered a response:
    /// a server may end a working stream, for example to rebalance (A57).
    Lost { status: Status, heard: bool },
}

/// Which stream an event came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Source {
    pub(super) authority: Option<String>,
    /// Position in the authority's server list.
    pub(super) server: usize,
}

/// A running stream. Dropping it closes the connection.
#[derive(Debug)]
pub(super) struct Ads {
    commands: mpsc::UnboundedSender<Command>,
    _task: ResolverTask,
}

impl Ads {
    pub(super) fn start(
        server: Server,
        node: core_pb::Node,
        source: Source,
        events: mpsc::Sender<(Source, Event)>,
    ) -> Self {
        let (commands, inbox) = mpsc::unbounded_channel();
        let worker = Worker {
            server,
            node,
            source,
            events,
            inbox,
            types: Default::default(),
        };
        Self {
            commands,
            _task: ResolverTask::new(tokio::spawn(worker.run())),
        }
    }

    pub(super) fn send(&self, command: Command) {
        // The task only ends with this handle or with the driver.
        self.commands.send(command).ok();
    }
}

#[derive(Default)]
struct TypeState {
    names: BTreeSet<String>,
    /// Last accepted version. It survives reconnects.
    version: String,
    /// Last nonce on the current stream.
    nonce: String,
    /// Whether the current stream has carried a request for this type.
    requested: bool,
    /// Rejection to report with the next request.
    error: Option<String>,
    dirty: bool,
}

struct Worker {
    server: Server,
    node: core_pb::Node,
    source: Source,
    events: mpsc::Sender<(Source, Event)>,
    inbox: mpsc::UnboundedReceiver<Command>,
    types: [TypeState; 4],
}

/// The driver is gone, so the task should end.
struct Closed;

/// The delay before the next connection attempt (A27).
pub(super) struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(Duration::from_secs(1))
    }
}

impl Backoff {
    /// 80% to 120% of the nominal delay, which then grows.
    pub(super) fn next(&mut self, rng: &SharedRng) -> Duration {
        let percent = u32::try_from(80 + rng.below(41)).unwrap_or(100);
        let delay = self.0 * percent / 100;
        self.0 = self.0.mul_f64(1.6).min(Duration::from_secs(120));
        delay
    }
}

impl Worker {
    async fn run(mut self) {
        let rng = SharedRng::seed();
        let mut backoff = Backoff::default();
        loop {
            let mut heard = false;
            let Err(status) = self.session(&mut heard).await else {
                return;
            };
            if heard {
                backoff = Backoff::default();
            }
            let lost = Event::Lost { status, heard };
            if self.emit(lost).await.is_err() {
                return;
            }
            let wait = tokio::time::sleep(backoff.next(&rng));
            tokio::pin!(wait);
            loop {
                tokio::select! {
                    () = &mut wait => break,
                    command = self.inbox.recv() => match command {
                        Some(command) => self.absorb(command),
                        None => return,
                    },
                }
            }
        }
    }

    async fn emit(&self, event: Event) -> Result<(), Closed> {
        self.events
            .send((self.source.clone(), event))
            .await
            .map_err(|_| Closed)
    }

    fn state(&mut self, kind: Kind) -> &mut TypeState {
        let [listener, route, cluster, endpoints] = &mut self.types;
        match kind {
            Kind::Listener => listener,
            Kind::Route => route,
            Kind::Cluster => cluster,
            Kind::Endpoints => endpoints,
        }
    }

    fn absorb(&mut self, command: Command) {
        match command {
            Command::Subscribe { kind, names } => {
                let state = self.state(kind);
                if state.names != names {
                    state.names = names;
                    state.dirty = true;
                }
            }
            Command::Answer {
                kind,
                version,
                nonce,
                error,
            } => {
                let state = self.state(kind);
                // An answer that outlived its stream has no one to go to,
                // but an accepted version is still the latest one seen.
                if error.is_none() {
                    state.version = version;
                }
                if state.nonce == nonce {
                    state.error = error;
                    state.dirty = true;
                }
            }
        }
    }

    /// Run one stream. `Ok` means the driver is gone.
    async fn session(&mut self, heard: &mut bool) -> Result<(), Status> {
        for state in &mut self.types {
            state.nonce.clear();
            state.requested = false;
            state.error = None;
            state.dirty = !state.names.is_empty();
        }
        let server = self.server.clone();
        let connect = server.connect();
        tokio::pin!(connect);
        let channel = loop {
            tokio::select! {
                channel = &mut connect => break channel?,
                command = self.inbox.recv() => match command {
                    Some(command) => self.absorb(command),
                    None => return Ok(()),
                },
            }
        };
        let client = AggregatedDiscoveryServiceClient::new(channel);
        let (outbound, call) = client.stream_aggregated_resources(Request::new(()));
        tokio::pin!(call);
        let mut inbound = None;
        let mut first = true;
        self.flush(&outbound, &mut first).await?;
        if self.emit(Event::Connected).await.is_err() {
            return Ok(());
        }
        loop {
            // Servers may hold back their headers until the first response.
            let next = async {
                match &mut inbound {
                    Some(stream) => crate::Streaming::message(stream).await.map(Next::Message),
                    None => (&mut call)
                        .await
                        .map(|response| Next::Open(response.into_inner())),
                }
            };
            let next = tokio::select! {
                command = self.inbox.recv() => {
                    let Some(command) = command else { return Ok(()) };
                    self.absorb(command);
                    // Several changes often arrive together. One request
                    // per type covers them all.
                    while let Ok(command) = self.inbox.try_recv() {
                        self.absorb(command);
                    }
                    self.flush(&outbound, &mut first).await?;
                    continue;
                }
                next = next => next?,
            };
            match next {
                Next::Open(stream) => inbound = Some(stream),
                Next::Message(None) => {
                    return Err(Status::unavailable("the server closed the stream"));
                }
                Next::Message(Some(response)) => {
                    *heard = true;
                    let url = response.type_url().to_cow_lossy();
                    let Some(kind) = Kind::from_type_url(&url) else {
                        continue;
                    };
                    let nonce = response.nonce().to_cow_lossy().into_owned();
                    self.state(kind).nonce.clone_from(&nonce);
                    let event = Event::Response {
                        kind,
                        version: response.version_info().to_cow_lossy().into_owned(),
                        nonce,
                        resources: response
                            .resources()
                            .into_iter()
                            .map(|any| Any::clone(&any))
                            .collect(),
                    };
                    if self.emit(event).await.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Send one request for each type that changed.
    async fn flush(
        &mut self,
        outbound: &StreamSender<DiscoveryRequest>,
        first: &mut bool,
    ) -> Result<(), Status> {
        for kind in Kind::ALL {
            let state = self.state(kind);
            if !std::mem::take(&mut state.dirty) {
                continue;
            }
            // Before any names were sent, an empty list would subscribe to
            // everything. Afterwards it unsubscribes.
            if state.names.is_empty() && !state.requested {
                continue;
            }
            state.requested = true;
            let mut request = DiscoveryRequest::new();
            request.set_type_url(kind.type_url());
            request.set_version_info(state.version.as_str());
            request.set_response_nonce(state.nonce.as_str());
            for name in &state.names {
                request.resource_names_mut().push(name.as_str());
            }
            if let Some(error) = state.error.take() {
                let mut detail = status_pb::Status::new();
                detail.set_code(3);
                detail.set_message(error);
                request.set_error_detail(detail);
            }
            if std::mem::take(first) {
                request.set_node(self.node.clone());
            }
            outbound.send(request).await?;
        }
        Ok(())
    }
}

enum Next {
    Open(crate::Streaming<discovery_pb::DiscoveryResponse>),
    Message(Option<discovery_pb::DiscoveryResponse>),
}
