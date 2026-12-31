//! Tonic server and client. Routing, transport and handlers are the same
//! code for every codec, written the way Tonic's generated stubs write it.
use crate::{arms::Method, for_each_method, os};
use std::{
    collections::HashMap,
    convert::Infallible,
    future::Future,
    marker::PhantomData,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tonic::{
    Request, Response, Status,
    body::Body,
    codegen::{Service, http::uri::PathAndQuery},
    server::NamedService,
    transport::{Channel, Endpoint, Server},
};

type HttpFuture = Pin<Box<dyn Future<Output = Result<http::Response<Body>, Infallible>> + Send>>;
type Route = fn(http::Request<Body>) -> HttpFuture;

struct Unary<M>(PhantomData<M>);
impl<M: Method> tonic::server::UnaryService<M::Request> for Unary<M> {
    type Response = M::Reply;
    type Future = Pin<Box<dyn Future<Output = Result<Response<M::Reply>, Status>> + Send>>;
    fn call(&mut self, request: Request<M::Request>) -> Self::Future {
        Box::pin(async move { Ok(Response::new(M::reply(request.get_ref(), 0))) })
    }
}
struct Streaming<M>(PhantomData<M>);
impl<M: Method> tonic::server::ServerStreamingService<M::Request> for Streaming<M> {
    type Response = M::Reply;
    type ResponseStream =
        Pin<Box<dyn tokio_stream::Stream<Item = Result<M::Reply, Status>> + Send>>;
    type Future =
        Pin<Box<dyn Future<Output = Result<Response<Self::ResponseStream>, Status>> + Send>>;
    fn call(&mut self, request: Request<M::Request>) -> Self::Future {
        Box::pin(async move {
            let request = request.into_inner();
            let replies = (0..M::REPLIES).map(move |i| Ok(M::reply(&request, i)));
            Ok(Response::new(
                Box::pin(tokio_stream::iter(replies)) as Self::ResponseStream
            ))
        })
    }
}

fn route<M: Method>(request: http::Request<Body>) -> HttpFuture {
    Box::pin(async move {
        let mut grpc = tonic::server::Grpc::new(M::Server::default());
        Ok(if M::REPLIES == 1 {
            grpc.unary(Unary::<M>(PhantomData), request).await
        } else {
            grpc.server_streaming(Streaming::<M>(PhantomData), request)
                .await
        })
    })
}

#[derive(Clone)]
struct Bench(Arc<HashMap<String, Route>>);
impl NamedService for Bench {
    const NAME: &'static str = "bench.Bench";
}
impl Service<http::Request<Body>> for Bench {
    type Response = http::Response<Body>;
    type Error = Infallible;
    type Future = HttpFuture;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, request: http::Request<Body>) -> HttpFuture {
        match self.0.get(request.uri().path()) {
            Some(route) => route(request),
            None => Box::pin(async {
                // The client asks for the allocation totals this way.
                let (calls, bytes) = os::allocations();
                Ok(http::Response::builder()
                    .header("content-type", "application/grpc")
                    .header("grpc-status", "0")
                    .header("alloc-calls", calls)
                    .header("alloc-bytes", bytes)
                    .body(Body::empty())
                    .expect("static response"))
            }),
        }
    }
}

fn path<M: Method>() -> String {
    format!("/bench.Bench/{}_{}", M::CODEC, M::SHAPE)
}
fn add_route<M: Method>(routes: &mut HashMap<String, Route>) {
    let _ = routes.insert(path::<M>(), route::<M>);
}

/// Serve every codec from one thread until stdin closes.
pub fn serve() {
    let mut routes: HashMap<String, Route> = HashMap::new();
    for_each_method!(add_route(&mut routes));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        println!("{}", listener.local_addr().expect("address"));
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let _ = std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            let _ = stop.send(());
        });
        let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
        Server::builder()
            .add_service(Bench(Arc::new(routes)))
            .serve_with_incoming_shutdown(tcp_nodelay(incoming), async {
                let _ = stopped.await;
            })
            .await
            .expect("serve");
    });
}

fn tcp_nodelay(
    incoming: tokio_stream::wrappers::TcpListenerStream,
) -> impl tokio_stream::Stream<Item = std::io::Result<tokio::net::TcpStream>> {
    use tokio_stream::StreamExt as _;
    incoming.map(|s| {
        s.inspect(|s| {
            let _ = s.set_nodelay(true);
        })
    })
}

async fn call<M: Method>(channel: &Channel, path: PathAndQuery, n: u64) -> u64 {
    let mut grpc = tonic::client::Grpc::new(channel.clone());
    grpc.ready().await.expect("ready");
    let request = Request::new(M::request(n));
    if M::REPLIES == 1 {
        let reply = grpc
            .unary(request, path, M::Client::default())
            .await
            .expect("unary");
        M::read(reply.get_ref())
    } else {
        let mut replies = grpc
            .server_streaming(request, path, M::Client::default())
            .await
            .expect("stream")
            .into_inner();
        let (mut sum, mut count) = (0, 0);
        while let Some(reply) = replies.message().await.expect("reply") {
            sum += M::read(&reply);
            count += 1;
        }
        assert_eq!(count, M::REPLIES, "reply count");
        sum
    }
}

pub struct Load {
    pub channels: Vec<Channel>,
    pub in_flight: usize,
    /// Stop after this long, or after a call count when one is given.
    pub time: Duration,
    pub calls: Option<u64>,
}

pub struct Outcome {
    pub calls: u64,
    pub seconds: f64,
    pub latencies: Vec<u32>,
    pub checksum: u64,
}

type Runner = for<'a> fn(&'a Load) -> Pin<Box<dyn Future<Output = Outcome> + 'a>>;

pub struct Cell {
    pub codec: &'static str,
    pub shape: &'static str,
    pub run: Runner,
}

fn drive<M: Method>(load: &Load) -> Pin<Box<dyn Future<Output = Outcome> + '_>> {
    Box::pin(async move {
        let next = Arc::new(AtomicU64::new(0));
        let start = Instant::now();
        let deadline = start + load.time;
        let limit = load.calls.unwrap_or(u64::MAX);
        let mut tasks = Vec::new();
        for i in 0..load.in_flight {
            let channel = load.channels[i % load.channels.len()].clone();
            let next = next.clone();
            tasks.push(tokio::spawn(async move {
                let path: PathAndQuery = path::<M>().parse().expect("path");
                let mut latencies = Vec::with_capacity(8192);
                let mut checksum = 0_u64;
                loop {
                    let begin = Instant::now();
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n >= limit || begin >= deadline {
                        return (latencies, checksum);
                    }
                    checksum = checksum.wrapping_add(call::<M>(&channel, path.clone(), n).await);
                    latencies.push(begin.elapsed().as_nanos().min(u128::from(u32::MAX)) as u32);
                }
            }));
        }
        let (mut latencies, mut checksum) = (Vec::new(), 0_u64);
        for task in tasks {
            let (l, c) = task.await.expect("caller");
            latencies.extend(l);
            checksum = checksum.wrapping_add(c);
        }
        let seconds = start.elapsed().as_secs_f64();
        latencies.sort_unstable();
        Outcome {
            calls: latencies.len() as u64,
            seconds,
            latencies,
            checksum,
        }
    })
}

fn add_cell<M: Method>(cells: &mut Vec<Cell>) {
    cells.push(Cell {
        codec: M::CODEC,
        shape: M::SHAPE,
        run: drive::<M>,
    });
}
pub fn cells() -> Vec<Cell> {
    let mut cells = Vec::new();
    for_each_method!(add_cell(&mut cells));
    cells
}

pub async fn connect(address: &str, connections: usize) -> Vec<Channel> {
    let mut channels = Vec::new();
    for _ in 0..connections {
        channels.push(
            Endpoint::from_shared(format!("http://{address}"))
                .expect("address")
                .tcp_nodelay(true)
                .connect()
                .await
                .expect("connect"),
        );
    }
    channels
}

/// Allocation calls and bytes in the server so far.
pub async fn server_allocations(channel: &mut Channel) -> (u64, u64) {
    std::future::poll_fn(|cx| Service::poll_ready(channel, cx))
        .await
        .expect("ready");
    let request = http::Request::post("/bench.Bench/allocations")
        .body(Body::empty())
        .expect("request");
    let response = Service::call(channel, request).await.expect("allocations");
    let read = |name| {
        let value = response.headers().get(name).and_then(|v| v.to_str().ok());
        value
            .and_then(|v| v.parse().ok())
            .expect("allocation header")
    };
    (read("alloc-calls"), read("alloc-bytes"))
}
