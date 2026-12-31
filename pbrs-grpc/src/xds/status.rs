//! The client status discovery service, which shows what a process received
//! from its control planes (A40).
//!
//! Each cache answers for itself, in its own task. An unused service costs
//! nothing but the received resources that each cache keeps.

use super::lrs::Lock;
use super::proto::envoy::service::status::v3 as status_pb;
use crate::server::{Rpc, Service};
use crate::status::Status;
use crate::stream::Streaming;
use crate::{Request, Response};
use futures_util::future::join_all;
use status_pb::{
    ClientConfig, ClientStatusDiscoveryService, ClientStatusDiscoveryServiceServer,
    ClientStatusRequest, ClientStatusResponse,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};

/// A cache whose task is stuck is left out after this long.
const PATIENCE: Duration = Duration::from_secs(5);

/// A request for the state of one cache.
pub(super) struct Question {
    /// Whether to include the resources themselves.
    pub(super) contents: bool,
    reply: oneshot::Sender<ClientConfig>,
}

impl Question {
    pub(super) fn answer(self, config: ClientConfig) {
        self.reply.send(config).ok();
    }
}

fn caches() -> &'static Lock<Vec<mpsc::Sender<Question>>> {
    static CACHES: OnceLock<Lock<Vec<mpsc::Sender<Question>>>> = OnceLock::new();
    CACHES.get_or_init(Lock::default)
}

/// Add a cache. It leaves by dropping the receiver.
pub(super) fn register() -> mpsc::Receiver<Question> {
    let (sender, receiver) = mpsc::channel(1);
    caches().with(|caches| {
        caches.retain(|cache| !cache.is_closed());
        caches.push(sender);
    });
    receiver
}

pub(super) fn timestamp(at: SystemTime) -> pbrs::wkt::Timestamp {
    let elapsed = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut out = pbrs::wkt::Timestamp::new();
    out.set_seconds(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX));
    out.set_nanos(i32::try_from(elapsed.subsec_nanos()).unwrap_or_default());
    out
}

async fn ask(cache: mpsc::Sender<Question>, contents: bool) -> Option<ClientConfig> {
    let (reply, answer) = oneshot::channel();
    let exchange = async {
        cache.send(Question { contents, reply }).await.ok()?;
        answer.await.ok()
    };
    tokio::time::timeout(PATIENCE, exchange).await.ok()?
}

async fn collect(request: &ClientStatusRequest) -> Result<ClientStatusResponse, Status> {
    if !request.node_matchers().is_empty() {
        return Err(Status::invalid_argument("node_matchers are not supported"));
    }
    let contents = !request.exclude_resource_contents();
    let caches = caches().with(|caches| caches.clone());
    let answers = join_all(caches.into_iter().map(|cache| ask(cache, contents))).await;
    let mut response = ClientStatusResponse::new();
    for config in answers.into_iter().flatten() {
        response.config_mut().push(config);
    }
    Ok(response)
}

struct Csds;

impl ClientStatusDiscoveryService for Csds {
    async fn stream_client_status(
        &self,
        request: Request<Streaming<ClientStatusRequest>>,
    ) -> Result<Response<Streaming<ClientStatusResponse>>, Status> {
        let mut requests = request.into_inner();
        let (sender, stream) = Streaming::channel(1);
        tokio::spawn(async move {
            loop {
                let answer = match requests.message().await {
                    Ok(Some(request)) => collect(&request).await,
                    Ok(None) => return,
                    Err(status) => Err(status),
                };
                match answer {
                    Ok(answer) => {
                        if sender.send(answer).await.is_err() {
                            return;
                        }
                    }
                    Err(status) => {
                        sender.fail(status).await;
                        return;
                    }
                }
            }
        });
        Ok(Response::new(stream))
    }

    async fn fetch_client_status(
        &self,
        request: Request<ClientStatusRequest>,
    ) -> Result<Response<ClientStatusResponse>, Status> {
        collect(request.get_ref()).await.map(Response::new)
    }
}

/// Shows the xDS configuration of this process to tools such as `grpcdebug`
/// (CSDS, A40).
///
/// The answer has the resources of every `xds:` channel and xDS server, with
/// their versions and what was wrong with rejected ones. Serve it only where
/// callers may see that.
///
/// ```
/// use pbrs_grpc::Router;
/// use pbrs_grpc::xds::XdsStatusService;
///
/// let router = Router::new().add_service(XdsStatusService::new());
/// ```
pub struct XdsStatusService(ClientStatusDiscoveryServiceServer<Csds>);

impl std::fmt::Debug for XdsStatusService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("XdsStatusService").finish()
    }
}

impl Default for XdsStatusService {
    fn default() -> Self {
        Self::new()
    }
}

impl XdsStatusService {
    /// The service for this process.
    #[must_use]
    pub fn new() -> Self {
        Self(ClientStatusDiscoveryServiceServer::new(Csds))
    }
}

impl Service for XdsStatusService {
    const NAME: &'static str = <ClientStatusDiscoveryServiceServer<Csds> as Service>::NAME;

    fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
        self.0.call(rpc)
    }

    fn call_boxed(&self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.0.call_boxed(rpc)
    }
}
