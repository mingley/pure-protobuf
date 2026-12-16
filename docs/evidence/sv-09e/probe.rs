use pbrs_grpc::{Channel, Request, Response, Router, Rpc, Service, Status, Streaming};
use std::{
    env,
    future::Future,
    net::SocketAddr,
    pin::Pin,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use tokio::net::TcpListener;

static SIZE: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
static TIMEOUT_US: AtomicUsize = AtomicUsize::new(0);
fn timeout() -> Option<std::time::Duration> {
    let us = TIMEOUT_US.load(Ordering::Relaxed);
    (us != 0).then(|| std::time::Duration::from_micros(us as u64))
}
fn request(m: Data) -> Request<Data> {
    let mut r = Request::new(m);
    if let Some(cap) = timeout() {
        r.set_timeout(cap);
    }
    r
}
fn verify(r: &Request<Data>) {
    let peer = r.peer_timeout();
    assert_eq!(r.rpc_timeout(), None);
    assert_eq!(r.timeout(), peer);
    assert_eq!(r.deadline().is_some(), peer.is_some());
    // Some clients account for elapsed budget before opening a stream.
    match (timeout(), peer) {
        (None, None) => (),
        (Some(cap), Some(sent)) => assert!(!sent.is_zero() && sent <= cap),
        pair => panic!("unexpected peer deadline {pair:?}"),
    }
}
struct Echo;
#[derive(Clone, PartialEq, prost::Message)]
struct DataPayload {
    #[prost(bytes = "vec", tag = "2")]
    body: Vec<u8>,
}
#[derive(Clone, PartialEq, prost::Message)]
struct Envelope {
    #[prost(message, optional, tag = "1")]
    payload: Option<DataPayload>,
}
type Data = pbrs_grpc::codec::prost::Message<Envelope>;
fn body(len: usize) -> Data {
    Data::new(Envelope {
        payload: Some(DataPayload {
            body: vec![b'X'; len],
        }),
    })
}
fn check(data: &Data, template: &[u8]) {
    assert_eq!(data.0.payload.as_ref().unwrap().body, template);
}
impl Service for Echo {
    const NAME: &'static str = "test.Echo";
    fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
        self.call_boxed(rpc)
    }
    fn call_boxed(&self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let fut: Pin<Box<dyn Future<Output = ()> + Send + '_>> = match rpc.method() {
            "Bidi" => Box::pin(
                rpc.bidi_streaming(|r: Request<Streaming<pbrs_grpc::HelloRequest>>| async move {
                    Ok::<_, Status>(Response::new(r.into_inner()))
                }),
            ),
            "Unary" => Box::pin(rpc.unary(|r: Request<Data>| async move {
                verify(&r);
                Ok::<_, Status>(Response::new(r.into_inner()))
            })),
            name @ ("Burst" | "Tight") => {
                let depth = if name == "Burst" { 8 } else { 1 };
                Box::pin(rpc.server_streaming(move |r: Request<Data>| async move {
                    verify(&r);
                    let request = r.into_inner();
                    let len = request.0.payload.unwrap().body.len();
                    let (tx, stream) = Streaming::channel(depth);
                    tokio::spawn(async move {
                        for _ in 0..4 {
                            if tx.send(body(len)).await.is_err() {
                                return;
                            }
                        }
                    });
                    Ok::<_, Status>(Response::new(stream))
                }))
            }
            _ => panic!("unknown method"),
        };
        SIZE.store(
            std::mem::size_of_val(fut.as_ref().get_ref()),
            Ordering::Relaxed,
        );
        CALLS.fetch_add(1, Ordering::Relaxed);
        fut
    }
}
#[inline(never)]
fn serve() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (end, ended) = tokio::sync::oneshot::channel();
    let stop = std::thread::spawn(move || {
        let _ = std::io::stdin().read_line(&mut String::new());
        let _ = end.send(());
    });
    rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let single = env::args().nth(4).as_deref() == Some("single");
        let server = single.then(|| pbrs_grpc::Server::new(Echo));
        let router = (!single).then(|| Router::new().add_service(Echo));
        println!("{}", listener.local_addr().unwrap());
        count::start();
        let cpu = cpu_ns();
        let shutdown = async { let _ = ended.await; };
        if let Some(server) = server {
            server.serve_with_shutdown(listener, shutdown).await.unwrap();
        } else {
            router.unwrap().serve_with_shutdown(listener, shutdown).await.unwrap();
        }
        let cpu = cpu_ns() - cpu;
        let (alloc, bytes) = count::stop();
        println!(
            "{} {} {} {} {}",
            CALLS.load(Ordering::Relaxed),
            SIZE.load(Ordering::Relaxed),
            alloc,
            bytes,
            cpu
        );
    });
    stop.join().unwrap();
}
async fn client(addr: SocketAddr, op: &str, n: usize, width: usize) {
    let ch = Channel::connect(addr).await.unwrap();
    let blob = "X".repeat(width);
    let mut samples = Vec::with_capacity(n);
    let cpu = cpu_ns();
    let mut window = Instant::now();
    for i in 0..n + 8 {
        if i == 8 {
            window = Instant::now();
        }
        let m = body(width);
        let t = Instant::now();
        let echo = match op {
            "unary" => ch
                .unary::<Data, Data>("/test.Echo/Unary", request(m))
                .await
                .unwrap()
                .into_inner(),
            "burst" | "tight" => {
                let path = if op == "burst" {
                    "/test.Echo/Burst"
                } else {
                    "/test.Echo/Tight"
                };
                let mut resp = ch
                    .server_streaming::<Data, Data>(path, request(m))
                    .await
                    .unwrap()
                    .into_inner();
                for _ in 0..3 {
                    let got = resp.message().await.unwrap().unwrap();
                    check(&got, blob.as_bytes());
                }
                let got = resp.message().await.unwrap().unwrap();
                assert!(resp.message().await.unwrap().is_none());
                got
            }
            _ => panic!("unknown operation"),
        };
        check(&echo, blob.as_bytes());
        if i >= 8 {
            samples.push(t.elapsed().as_nanos());
        }
    }
    let total = window.elapsed().as_nanos();
    let cpu = cpu_ns() - cpu;
    samples.sort_unstable();
    println!(
        "{} {} {} {} {}",
        n,
        samples[(n - 1) / 2],
        samples[(99 * n).div_ceil(100) - 1],
        total,
        cpu
    );
}
fn main() {
    let args: Vec<_> = env::args().collect();
    let cap = match args[1].as_str() {
        "serve" => args.get(3),
        "client" => args.get(6),
        _ => None,
    };
    TIMEOUT_US.store(cap.map_or(0, |n| n.parse().unwrap()), Ordering::Relaxed);
    match args[1].as_str() {
        "live-client" => live_client(&args),
        "serve" => std::thread::Builder::new()
            .stack_size(args[2].parse().unwrap())
            .spawn(serve)
            .unwrap()
            .join()
            .unwrap(),
        "client" => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(client(
                args[2].parse().unwrap(),
                &args[3],
                args[4].parse().unwrap(),
                args[5].parse().unwrap(),
            )),
        _ => panic!("unknown mode"),
    }
}
