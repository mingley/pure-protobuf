//! Tower layers around native services.
//!
//! Layers work on HTTP requests, native services on [`Rpc`]. A layered call
//! becomes an HTTP request, and [`RpcService`] turns it back into an [`Rpc`]
//! over an in-memory HTTP/2 stream. The inner half continues the accepted
//! call: it shares the cancellation and deadline state, hooks and observers.

use super::connection::{ConnectionInfo, serve_io_in};
use super::dispatch::{Dispatch, DynService, Handler, Service};
use super::rpc::{Rpc, end_call};
use crate::config::ServerConfig;
use crate::limits::ByteBudgetTracker;
use crate::metadata::Metadata;
use crate::status::Status;
use crate::telemetry::{CallLabels, CallRole, DiagnosticConfig, LifecycleObserver};
use crate::tls::PeerIdentity;
use crate::tower_server::{TowerBody, bridge_inline, status_response};
use crate::transport::h2::{RecvStream, SendResponse};
use crate::transport::{RecvStream as _, SendResponse as _, SendStream as _};
use bytes::{Buf, Bytes};
use http_body::{Body, Frame};
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::{Future, poll_fn};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::watch;

type BoxError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// The Tower service inside a layer: it runs the gRPC service.
///
/// [`crate::ServiceExt::layer`] and [`crate::Router::layer`] pass it to your
/// layer. It takes any request body, so a layer may replace the body. Keep the
/// request extensions, because they carry the call. One RPC can reach the
/// service once.
#[derive(Clone)]
pub struct RpcService {
    service: Arc<dyn DynService>,
}

impl std::fmt::Debug for RpcService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RpcService").finish_non_exhaustive()
    }
}

impl RpcService {
    pub(super) fn new(service: Arc<dyn DynService>) -> Self {
        Self { service }
    }
}

impl<B> tower::Service<http::Request<B>> for RpcService
where
    B: Body + Send + Unpin + 'static,
    B::Data: Buf,
    B::Error: std::fmt::Display,
{
    type Response = http::Response<TowerBody>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut request: http::Request<B>) -> Self::Future {
        let service = Arc::clone(&self.service);
        let extensions = std::mem::take(request.extensions_mut());
        let carried = match extensions.get::<Handoff>() {
            None => Err("a layer removed the request extensions"),
            Some(handoff) => handoff
                .0
                .take()
                .ok_or("a layer sent one RPC to the service twice"),
        };
        Box::pin(async move {
            let carried = match carried {
                Ok(carried) => carried,
                Err(message) => return Ok(status_response(Status::internal(message))),
            };
            let config = Arc::new(carried.config.for_bridge());
            let dispatch = Arc::new(OneCall {
                service,
                resume: Once::new(Resume {
                    carried: *carried,
                    uri: request.uri().clone(),
                    extensions,
                }),
            });
            let response = bridge_inline(request, BRIDGE_BUFFER, |io| async move {
                let (_open, goaway) = watch::channel(false);
                let info = ConnectionInfo::default();
                serve_io_in::<crate::rt::TokioRuntime, _, _>(
                    dispatch, io, info, config, goaway, None,
                )
                .await
                .ok();
            })
            .await;
            Ok(response.unwrap_or_else(status_response))
        })
    }
}

const BRIDGE_BUFFER: usize = 256 * 1024;

/// Travels in the request extensions from the accepted call to the service.
#[derive(Clone)]
struct Handoff(Arc<Once<Box<Carried>>>);

/// A value that one caller can take.
#[allow(
    clippy::disallowed_types,
    reason = "held only to move the value out, never across an await"
)]
struct Once<T>(std::sync::Mutex<Option<T>>);

impl<T> Once<T> {
    #[allow(clippy::disallowed_types, reason = "see the type")]
    fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(Some(value)))
    }

    fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).take()
    }
}

/// State of the accepted call that HTTP cannot express.
struct Carried {
    accepted_at: tokio::time::Instant,
    call_cancel: Arc<super::drain::CancelFlag>,
    config: Arc<ServerConfig>,
    remote_addr: Option<SocketAddr>,
    local_addr: Option<SocketAddr>,
    peer_identity: Option<PeerIdentity>,
    peer_cred: Option<super::accept::PeerCred>,
    transport_scheme: Option<&'static str>,
    diagnostic_config: Option<DiagnosticConfig>,
    timeout: Option<Duration>,
    response_interceptor: Option<crate::interceptor::ResponseHook>,
    byte_budget: ByteBudgetTracker,
    observer: Option<Arc<dyn LifecycleObserver>>,
    binlog: Option<crate::binlog::CallLogger>,
    channelz_server: Option<crate::channelz::ServerId>,
    channelz_socket: Option<crate::channelz::SocketId>,
}

struct Resume {
    carried: Carried,
    uri: http::Uri,
    extensions: http::Extensions,
}

impl Resume {
    fn apply(self, rpc: &mut Rpc) {
        let Carried {
            accepted_at,
            call_cancel,
            config,
            remote_addr,
            local_addr,
            peer_identity,
            peer_cred,
            transport_scheme,
            diagnostic_config,
            timeout,
            response_interceptor,
            byte_budget,
            observer,
            binlog,
            channelz_server,
            channelz_socket,
        } = self.carried;
        rpc.accepted_at = accepted_at;
        rpc.call_cancel = call_cancel;
        rpc.config = config;
        rpc.remote_addr = remote_addr;
        rpc.local_addr = local_addr;
        rpc.peer_identity = peer_identity;
        rpc.peer_cred = peer_cred;
        rpc.transport_scheme = transport_scheme;
        rpc.diagnostic_config = diagnostic_config;
        rpc.timeout = timeout;
        rpc.response_interceptor = response_interceptor;
        rpc.byte_budget = byte_budget;
        rpc.observer = observer;
        rpc.binlog = binlog;
        rpc.channelz_server = channelz_server;
        rpc.channelz_socket = channelz_socket;
        *rpc.request.uri_mut() = self.uri;
        rpc.extensions = crate::lazy_ext::LazyExt::from_extensions(self.extensions);
        // A layer may have shortened `grpc-timeout`.
        let _deadline = rpc.deadline();
    }
}

struct OneCall {
    service: Arc<dyn DynService>,
    resume: Once<Resume>,
}

impl Dispatch for OneCall {
    fn dispatch(&self, mut rpc: Rpc) -> impl Future<Output = ()> + Send {
        let Some(resume) = self.resume.take() else {
            rpc.unimplemented();
            return Handler::Done;
        };
        resume.apply(&mut rpc);
        Handler::Call(self.service.dispatch(rpc))
    }
}

/// Request body that a layer receives.
pub struct RequestBody {
    recv: Option<RecvStream>,
    data_done: bool,
}

impl std::fmt::Debug for RequestBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestBody").finish_non_exhaustive()
    }
}

impl Body for RequestBody {
    type Data = Bytes;
    type Error = Status;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Status>>> {
        let this = &mut *self;
        let Some(recv) = this.recv.as_mut() else {
            return Poll::Ready(None);
        };
        if !this.data_done {
            match std::task::ready!(recv.poll_data_released(cx)) {
                Some(Ok(data)) => return Poll::Ready(Some(Ok(Frame::data(data)))),
                Some(Err(error)) => {
                    this.recv = None;
                    return Poll::Ready(Some(Err(Status::from_error(error))));
                }
                None => this.data_done = true,
            }
        }
        let trailers = std::task::ready!(recv.poll_trailers(cx));
        this.recv = None;
        Poll::Ready(match trailers {
            Ok(trailers) => trailers.map(|trailers| Ok(Frame::trailers(trailers))),
            Err(error) => Some(Err(Status::from_error(error))),
        })
    }

    fn is_end_stream(&self) -> bool {
        self.recv.as_ref().is_none_or(|recv| recv.is_end_stream())
    }
}

/// A service inside a Tower layer. See [`crate::ServiceExt::layer`].
#[derive(Debug)]
pub struct Layered<S, T> {
    service: Arc<S>,
    stack: T,
}

impl<S, T: Clone> Clone for Layered<S, T> {
    fn clone(&self) -> Self {
        Self {
            service: Arc::clone(&self.service),
            stack: self.stack.clone(),
        }
    }
}

impl<S: Service, T> Layered<S, T> {
    pub(crate) fn new<L>(service: S, layer: &L) -> Self
    where
        L: tower::Layer<RpcService, Service = T>,
    {
        let service = Arc::new(service);
        let inner: Arc<dyn DynService> = Arc::<S>::clone(&service);
        Self {
            stack: layer.layer(RpcService::new(inner)),
            service,
        }
    }
}

impl<S, T, B> Service for Layered<S, T>
where
    S: Service,
    T: tower::Service<http::Request<RequestBody>, Response = http::Response<B>>
        + Clone
        + Send
        + Sync
        + 'static,
    T::Future: Send,
    T::Error: Into<BoxError>,
    B: Body + Send + 'static,
    B::Data: Buf + Send,
    B::Error: Into<BoxError>,
{
    const NAME: &'static str = S::NAME;
    const ALIASES: &'static [&'static str] = S::ALIASES;

    fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
        run(self.stack.clone(), rpc)
    }

    fn mount_config(&self) -> Option<ServerConfig> {
        self.service.mount_config()
    }

    fn check_members(&self, server: &ServerConfig) -> Result<(), Status> {
        self.service.check_members(server)
    }
}

/// A layer of a whole router, applied when serving starts.
pub(super) type RouterLayer = dyn Fn(Arc<dyn DynService>) -> Arc<dyn DynService> + Send + Sync;

pub(super) fn router_layer<L, B>(layer: L, inside: Option<Arc<RouterLayer>>) -> Arc<RouterLayer>
where
    L: tower::Layer<RpcService> + Send + Sync + 'static,
    L::Service: tower::Service<http::Request<RequestBody>, Response = http::Response<B>>
        + Clone
        + Send
        + Sync
        + 'static,
    <L::Service as tower::Service<http::Request<RequestBody>>>::Future: Send,
    <L::Service as tower::Service<http::Request<RequestBody>>>::Error: Into<BoxError>,
    B: Body + Send + 'static,
    B::Data: Buf + Send,
    B::Error: Into<BoxError>,
{
    Arc::new(move |service| {
        let layered: Arc<dyn DynService> = Arc::new(Stack(layer.layer(RpcService::new(service))));
        // The layer added first stays outermost.
        match &inside {
            Some(outer) => outer(layered),
            None => layered,
        }
    })
}

struct Stack<T>(T);

impl<T, B> DynService for Stack<T>
where
    T: tower::Service<http::Request<RequestBody>, Response = http::Response<B>>
        + Clone
        + Send
        + Sync
        + 'static,
    T::Future: Send,
    T::Error: Into<BoxError>,
    B: Body + Send + 'static,
    B::Data: Buf + Send,
    B::Error: Into<BoxError>,
{
    fn dispatch<'a>(&'a self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(run(self.0.clone(), rpc))
    }
}

/// The routes of a router as one service.
pub(super) struct Routes(pub(super) Arc<HashMap<&'static str, Arc<dyn DynService>>>);

impl DynService for Routes {
    fn dispatch<'a>(&'a self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        match self.0.get(rpc.service()) {
            Some(service) => service.dispatch(rpc),
            None => {
                rpc.unimplemented();
                Box::pin(std::future::ready(()))
            }
        }
    }
}

/// Reports a call that ends outside of the native service.
struct Report {
    call: Arc<super::drain::CancelFlag>,
    observer: Option<Arc<dyn LifecycleObserver>>,
    binlog: Option<crate::binlog::CallLogger>,
    channelz_server: Option<crate::channelz::ServerId>,
    channelz_socket: Option<crate::channelz::SocketId>,
    uri: http::Uri,
    accepted_at: tokio::time::Instant,
}

impl Report {
    /// Does nothing if the service has reported the call.
    fn end(&self, status: &Status) {
        if self.call.deadline.ended() {
            return;
        }
        if let Some(tap) = &self.binlog {
            tap.log_trailer(&Metadata::new(), status);
        }
        let labels = CallLabels::new(
            self.uri.path(),
            self.uri.authority().map(http::uri::Authority::as_str),
            CallRole::Server,
        );
        end_call(
            &self.call,
            self.observer.as_deref(),
            Some(&labels),
            self.channelz_server,
            self.channelz_socket,
            status,
            || self.accepted_at.elapsed(),
        );
    }
}

/// Send one accepted call through `stack`.
///
/// Dropping this future on a reset or an expired deadline drops the layers
/// and the service with it.
async fn run<T, B>(mut stack: T, rpc: Rpc)
where
    T: tower::Service<http::Request<RequestBody>, Response = http::Response<B>> + Send,
    T::Future: Send,
    T::Error: Into<BoxError>,
    B: Body + Send + 'static,
    B::Data: Buf + Send,
    B::Error: Into<BoxError>,
{
    let buffer = rpc.config.send_buffer_size();
    #[cfg(feature = "grpc-web")]
    let web = rpc.web;
    let (request, mut respond, report) = match open(rpc) {
        Ok(opened) => opened,
        Err(rejected) => {
            let (rpc, status) = *rejected;
            rpc.reject(status);
            return;
        }
    };
    let response = async {
        poll_fn(|cx| stack.poll_ready(cx))
            .await
            .map_err(layer_error)?;
        stack.call(request).await.map_err(layer_error)
    }
    .await;
    let response = match response {
        Ok(response) => response,
        Err(status) => {
            let status = super::drain::send_rejection(
                &mut respond,
                status,
                #[cfg(feature = "grpc-web")]
                web,
            );
            report.end(&status);
            return;
        }
    };
    let (parts, body) = response.into_parts();
    let end = body.is_end_stream();
    let header_status = end.then(|| final_status(parts.status, &parts.headers));
    let http_status = parts.status;
    let Ok(mut send) = respond.send_response(http::Response::from_parts(parts, ()), end) else {
        report.end(&Status::cancelled());
        return;
    };
    if let Some(status) = header_status {
        report.end(&status);
        return;
    }
    let mut body = std::pin::pin!(body);
    let result = async {
        loop {
            #[cfg(feature = "grpc-web")]
            if web.is_some() {
                // An expired deadline must reset instead of appending a frame
                // to a body that this task has only partly forwarded.
                report.call.deadline.web_frame_started();
            }
            let frame = poll_fn(|cx| {
                if send.poll_reset(cx).is_ready() {
                    return Poll::Ready(Err(Status::cancelled()));
                }
                body.as_mut()
                    .poll_frame(cx)
                    .map(|frame| frame.transpose().map_err(layer_error))
            })
            .await?;
            let Some(frame) = frame else {
                send.send_data(Bytes::new(), true)
                    .map_err(Status::from_h2_send)?;
                return Ok(final_status(http_status, &http::HeaderMap::new()));
            };
            match frame.into_data() {
                Ok(mut data) => {
                    let data = data.copy_to_bytes(data.remaining());
                    crate::wire::send::send_bytes(&mut send, data, false, buffer).await?;
                }
                Err(frame) => {
                    if let Ok(trailers) = frame.into_trailers() {
                        let status = final_status(http_status, &trailers);
                        send.send_trailers(trailers).map_err(Status::from_h2_send)?;
                        return Ok(status);
                    }
                }
            }
        }
    }
    .await;
    match result {
        Ok(status) => report.end(&status),
        Err(status) => {
            if let Ok(trailers) = crate::wire::grpc_trailers(&status) {
                send.send_trailers(trailers).ok();
            }
            report.end(&status);
        }
    }
}

type Opened = (http::Request<RequestBody>, SendResponse, Report);

/// Split an accepted call into the request for the layers and the rest.
fn open(mut rpc: Rpc) -> Result<Opened, Box<(Rpc, Status)>> {
    let mut headers = rpc.metadata.all_headers().clone();
    if rpc.metadata_borrowed_mut || rpc.metadata.is_mutated() {
        // Start without user headers, or a removed one would come back.
        let original = Metadata::from_headers(&headers);
        for name in original.keys() {
            headers.remove(name);
        }
        if let Err(status) = rpc.metadata.write_to(&mut headers) {
            return Err(Box::new((rpc, status)));
        }
        // An interceptor may have replaced the whole map with another one.
        for (name, value) in [
            (http::header::CONTENT_TYPE, "application/grpc"),
            (http::header::TE, "trailers"),
        ] {
            headers
                .entry(name)
                .or_insert_with(|| http::HeaderValue::from_static(value));
        }
    }
    let mut extensions = std::mem::take(rpc.extensions_mut());
    let Rpc {
        accepted_at,
        call_cancel,
        request,
        respond,
        config,
        remote_addr,
        local_addr,
        peer_identity,
        peer_cred,
        transport_scheme,
        diagnostic_config,
        timeout,
        response_interceptor,
        byte_budget,
        observer,
        binlog,
        channelz_server,
        channelz_socket,
        ..
    } = rpc;
    let uri = request.uri().clone();
    let recv = request.into_body();
    let report = Report {
        call: Arc::clone(&call_cancel),
        observer: observer.clone(),
        binlog: binlog.clone(),
        channelz_server,
        channelz_socket,
        uri: uri.clone(),
        accepted_at,
    };
    extensions.insert(Handoff(Arc::new(Once::new(Box::new(Carried {
        accepted_at,
        call_cancel,
        config,
        remote_addr,
        local_addr,
        peer_identity,
        peer_cred,
        transport_scheme,
        diagnostic_config,
        timeout,
        response_interceptor,
        byte_budget,
        observer,
        binlog,
        channelz_server,
        channelz_socket,
    })))));
    let mut request = http::Request::new(RequestBody {
        recv: Some(recv),
        data_done: false,
    });
    *request.method_mut() = http::Method::POST;
    *request.version_mut() = http::Version::HTTP_2;
    *request.uri_mut() = uri;
    *request.headers_mut() = headers;
    *request.extensions_mut() = extensions;
    Ok((request, respond, report))
}

fn layer_error(error: impl Into<BoxError>) -> Status {
    let error = error.into();
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error.as_ref());
    while let Some(current) = cause {
        if current.is::<tower::timeout::error::Elapsed>() {
            return Status::deadline_exceeded();
        }
        if current.is::<tower::load_shed::error::Overloaded>() {
            return Status::resource_exhausted("service overloaded");
        }
        cause = current.source();
    }
    Status::from_error(error)
}

fn final_status(http: http::StatusCode, headers: &http::HeaderMap) -> Status {
    // A layer can answer with plain HTTP. Report what the client makes of it.
    Status::from_header_map(headers)
        .unwrap_or_else(|| crate::wire::frame_reader::status_from_http_error(http, headers))
}

/// Serve one request that another HTTP server accepted.
pub(crate) fn serve_http(
    router: super::Router,
    slots: Option<Arc<tokio::sync::Semaphore>>,
    extensions: http::Extensions,
) -> Result<impl FnOnce(tokio::io::DuplexStream) -> BoxServe, Status> {
    let (router, config) = router.into_dispatch()?;
    let info = outer_connection(&extensions);
    let dispatch = Arc::new(OuterCall {
        router,
        extensions: Once::new(extensions),
    });
    Ok(move |io| -> BoxServe {
        Box::pin(async move {
            let (_open, goaway) = watch::channel(false);
            serve_io_in::<crate::rt::TokioRuntime, _, _>(
                dispatch,
                io,
                info,
                Arc::new(config),
                goaway,
                slots,
            )
            .await
            .ok();
        })
    })
}

type BoxServe = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What the outer server says about its connection.
fn outer_connection(extensions: &http::Extensions) -> ConnectionInfo {
    use crate::{TcpConnectInfo, TlsConnectInfo};
    let info = ConnectionInfo::new();
    let addresses =
        |info: ConnectionInfo, remote: Option<SocketAddr>, local: Option<SocketAddr>| {
            let info = remote.map_or(info.clone(), |addr| info.with_remote_addr(addr));
            local.map_or(info.clone(), |addr| info.with_local_addr(addr))
        };
    if let Some(tls) = extensions.get::<TlsConnectInfo>() {
        let info = addresses(info, tls.get_ref().remote_addr, tls.get_ref().local_addr);
        let info = match tls.peer_identity() {
            Some(identity) => info.with_peer_identity(identity.clone()),
            None => info,
        };
        return info.with_scheme("https");
    }
    if let Some(tcp) = extensions.get::<TcpConnectInfo>() {
        return addresses(info, tcp.remote_addr, tcp.local_addr);
    }
    #[cfg(feature = "tonic")]
    {
        use tonic::transport::server as tonic;
        if let Some(tls) = extensions.get::<tonic::TlsConnectInfo<tonic::TcpConnectInfo>>() {
            let tcp = tls.get_ref();
            let info = addresses(info, tcp.remote_addr, tcp.local_addr);
            let certs = tls.peer_certs();
            let identity = certs.and_then(|certs| PeerIdentity::from_der_certs(certs.iter()));
            let info = match identity {
                Some(identity) => info.with_peer_identity(identity),
                None => info,
            };
            return info.with_scheme("https");
        }
        if let Some(tcp) = extensions.get::<tonic::TcpConnectInfo>() {
            return addresses(info, tcp.remote_addr, tcp.local_addr);
        }
    }
    info
}

struct OuterCall {
    router: super::Router,
    extensions: Once<http::Extensions>,
}

impl Dispatch for OuterCall {
    fn executor(&self) -> &crate::executor::TaskExecutor {
        Dispatch::executor(&self.router)
    }

    fn dispatch(&self, mut rpc: Rpc) -> impl Future<Output = ()> + Send {
        if let Some(extensions) = self.extensions.take().filter(|map| !map.is_empty()) {
            rpc.extensions_mut().extend(extensions);
        }
        self.router.dispatch(rpc)
    }

    #[cfg(feature = "xds")]
    fn reject(&self, rpc: Rpc, status: Status) {
        self.router.reject(rpc, status);
    }

    fn byte_budget(&self) -> ByteBudgetTracker {
        Dispatch::byte_budget(&self.router)
    }

    fn observer(&self) -> Option<&Arc<dyn LifecycleObserver>> {
        Dispatch::observer(&self.router)
    }

    fn channelz_server(&self) -> Option<crate::channelz::ServerId> {
        self.router.channelz_server()
    }
}
