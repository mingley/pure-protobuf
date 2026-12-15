use super::*;
use driver::peer::{
    Small,
    bench_server::{Bench, BenchServer},
};
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use tokio::{
    net::TcpListener,
    sync::{Barrier, Mutex, Semaphore, mpsc},
    time::timeout,
};
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::{Request, Response, Status, Streaming};

#[derive(Clone, Copy)]
enum Behavior {
    Echo,
    Wrong,
    Extra,
    Aborted,
    Silent,
}

struct Server {
    behavior: Behavior,
    opens: Arc<Mutex<HashMap<SocketAddr, usize>>>,
    first_wave: Barrier,
    cancelled: Arc<Semaphore>,
}

impl Server {
    async fn open(&self, addr: Option<SocketAddr>) -> bool {
        let mut by_peer = self.opens.lock().await;
        let count = by_peer.entry(addr.unwrap()).or_default();
        *count += 1;
        *count <= 3
    }
}

type Reply<T> = std::result::Result<T, Status>;

#[tonic::async_trait]
impl Bench for Server {
    async fn unary(&self, req: Request<Small>) -> Reply<Response<Small>> {
        // Hold the first three requests on each socket until all six arrive.
        if self.open(req.remote_addr()).await {
            self.first_wave.wait().await;
        }
        let mut value = req.into_inner();
        if matches!(self.behavior, Behavior::Wrong) {
            value.code += 1;
        }
        Ok(Response::new(value))
    }

    type StreamStream = ReceiverStream<Reply<Small>>;

    async fn stream(&self, req: Request<Streaming<Small>>) -> Reply<Response<Self::StreamStream>> {
        self.open(req.remote_addr()).await;
        let mut rx = req.into_inner();
        let (tx, responses) = mpsc::channel(1);
        let behavior = self.behavior;
        let cancelled = Arc::clone(&self.cancelled);
        tokio::spawn(async move {
            while let Ok(Some(mut value)) = rx.message().await {
                match behavior {
                    Behavior::Silent => {
                        tx.closed().await;
                        cancelled.add_permits(1);
                        return;
                    }
                    Behavior::Wrong => value.code += 1,
                    _ => {}
                }
                if tx.send(Ok(value)).await.is_err() {
                    return;
                }
            }
            // Inject failures only after the client has finished measuring.
            let last = match behavior {
                Behavior::Extra => Ok(Small::default()),
                Behavior::Aborted => Err(Status::aborted("failed on close")),
                _ => return,
            };
            let _ = tx.send(last).await;
        });
        Ok(Response::new(ReceiverStream::new(responses)))
    }
}

async fn exercise(driver: &str, kind: Kind, behavior: Behavior) -> Result<serde_json::Value> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let opens = Arc::new(Mutex::new(HashMap::new()));
    let cancelled = Arc::new(Semaphore::new(0));
    let service = BenchServer::new(Server {
        cancelled: Arc::clone(&cancelled),
        behavior,
        opens: Arc::clone(&opens),
        first_wave: Barrier::new(6),
    });
    let server = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(service)
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    let cfg = Config {
        driver: driver.into(),
        kind,
        addr,
        ca: None,
        message: Rc::new(vec![8, 1]),
        conns: 2,
        depth: 3,
        // Keep the per-slot reply requirement under host scheduling jitter.
        warmup: Duration::from_millis(600),
        seconds: Duration::from_millis(500),
        pid: None,
        server_alloc: None,
        client_alloc: None,
        tags: Default::default(),
    };
    let result = LocalSet::new()
        .run_until(timeout(Duration::from_secs(5), run(&cfg)))
        .await
        .expect("hung client");
    if matches!(behavior, Behavior::Silent) {
        // The failed run must cancel all six streams before the server stops.
        timeout(Duration::from_secs(2), cancelled.acquire_many(6))
            .await
            .expect("leaked streams")
            .unwrap()
            .forget();
    }
    server.abort();
    if matches!(behavior, Behavior::Echo) {
        let counts = opens.lock().await;
        assert_eq!(counts.len(), 2);
        for count in counts.values() {
            if kind == Kind::Stream {
                assert_eq!(*count, 3);
            } else {
                assert!(*count > 3);
            }
        }
    }
    result
}

#[tokio::test]
async fn both_clients_preserve_connection_and_slot_geometry() {
    for driver in ["pbrs", "tonic"] {
        for kind in [Kind::Stream, Kind::Unary] {
            let row = exercise(driver, kind, Behavior::Echo).await.unwrap();
            assert_eq!(row["in_flight"], 6);
            assert!(row["calls"].as_u64().unwrap() > 6);
            assert_eq!(row["errors"], 0);
            #[cfg(feature = "scheduler-stats")]
            {
                let thread = &row["client_thread"];
                assert!(thread["runtime_ns"].as_u64().unwrap() > 0);
                assert!(thread["wait_ns"].is_u64());
                assert!(thread["voluntary"].is_u64());
                assert!(thread["involuntary"].is_u64());
            }
            #[cfg(not(feature = "scheduler-stats"))]
            assert!(row.get("client_thread").is_none());
        }
    }
}

#[tokio::test]
async fn both_clients_reject_bad_exchanges_and_late_stream_failures() {
    for driver in ["pbrs", "tonic"] {
        for (kind, behavior, needle) in [
            (Kind::Unary, Behavior::Wrong, "differs"),
            (Kind::Stream, Behavior::Wrong, "differs"),
            (Kind::Stream, Behavior::Extra, "extra response"),
            (Kind::Stream, Behavior::Aborted, "failed on close"),
            (Kind::Stream, Behavior::Silent, "warmup ended"),
        ] {
            let err = exercise(driver, kind, behavior).await.unwrap_err();
            assert!(err.to_string().contains(needle), "{driver}: {err}");
        }
    }
}
