use pbrs_grpc::{
    Channel, HelloRequest, Request, Response, Router, Rpc, Service, Status, Streaming,
};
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
struct Echo;
type Data = HelloRequest;
impl Service for Echo {
    const NAME: &'static str = "test.Echo";
    fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
        self.call_boxed(rpc)
    }
    fn call_boxed(&self, rpc: Rpc) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let fut: Pin<Box<dyn Future<Output = ()> + Send + '_>> = match rpc.method() {
            "Upload" => Box::pin(
                rpc.client_streaming(|r: Request<Streaming<Data>>| async move {
                    let mut stream = r.into_inner();
                    let first = stream.message().await?.unwrap();
                    assert!(stream.message().await?.is_none());
                    Ok::<_, Status>(Response::new(first))
                }),
            ),
            "Bidi" => Box::pin(
                rpc.bidi_streaming(|r: Request<Streaming<Data>>| async move {
                    Ok::<_, Status>(Response::new(r.into_inner()))
                }),
            ),
            "Unary" => Box::pin(rpc.unary(|r: Request<Data>| async move {
                Ok::<_, Status>(Response::new(r.into_inner()))
            })),
            "Download" => Box::pin(rpc.server_streaming(|r: Request<Data>| async move {
                let (tx, stream) = Streaming::channel(1);
                tx.send(r.into_inner()).await.unwrap();
                Ok::<_, Status>(Response::new(stream))
            })),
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
        let router = Router::new().add_service(Echo);
        println!("{}", listener.local_addr().unwrap());
        count::start();
        let cpu = cpu_ns();
        router
            .serve_with_shutdown(listener, async {
                let _ = ended.await;
            })
            .await
            .unwrap();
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
        let mut m = Data::new();
        m.set_name(blob.as_str());
        let t = Instant::now();
        let echo = match op {
            "bidi" => {
                let (tx, c) = ch.bidi::<Data, Data>("/test.Echo/Bidi", Request::new(()));
                tx.send(m).await.unwrap();
                drop(tx);
                let mut resp = c.await.unwrap().into_inner();
                let got = resp.message().await.unwrap().unwrap();
                assert!(resp.message().await.unwrap().is_none());
                got
            }
            "upload" => {
                let (tx, c) =
                    ch.client_streaming::<Data, Data>("/test.Echo/Upload", Request::new(()));
                tx.send(m).await.unwrap();
                drop(tx);
                c.await.unwrap().into_inner()
            }
            "unary" => ch
                .unary::<Data, Data>("/test.Echo/Unary", Request::new(m))
                .await
                .unwrap()
                .into_inner(),
            "download" => {
                let mut resp = ch
                    .server_streaming::<Data, Data>("/test.Echo/Download", Request::new(m))
                    .await
                    .unwrap()
                    .into_inner();
                let got = resp.message().await.unwrap().unwrap();
                assert!(resp.message().await.unwrap().is_none());
                got
            }
            _ => panic!("unknown operation"),
        };
        assert_eq!(echo.name().as_bytes(), blob.as_bytes());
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
    match args[1].as_str() {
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
