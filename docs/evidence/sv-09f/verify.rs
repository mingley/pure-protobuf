use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, VecSink};
use pbrs_grpc::{
    Channel, Code, HelloRequest, Metadata, Request, Response, Router, Rpc, Server, Service, Status,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
struct Expect {
    peer: Option<Duration>,
    cap: Duration,
}

const SERVER_CAP: Duration = Duration::from_secs(8);
struct Echo(Arc<AtomicUsize>);

impl Service for Echo {
    const NAME: &'static str = "probe.Echo";

    async fn call(&self, rpc: Rpc) {
        self.0.fetch_add(1, Ordering::SeqCst);
        rpc.unary(|r: Request<HelloRequest>| async move {
            let check = r
                .extensions()
                .get::<Expect>()
                .expect("missing interceptor extension");
            assert_eq!(r.metadata().get("x-new"), Some("ok"));
            assert_eq!(r.peer_timeout(), check.peer);
            assert_eq!(r.timeout(), Some(check.cap));
            assert_eq!(r.rpc_timeout(), Some(SERVER_CAP));
            assert!(r.deadline().is_some());
            Ok::<_, Status>(Response::new(r.into_inner()))
        })
        .await;
    }
}

async fn verify(router: bool) {
    let server_calls = Arc::new(AtomicUsize::new(0));
    let echo = Echo(server_calls.clone());
    let saved = Mutex::new(None::<(Metadata, Duration)>);
    let edit = move |rpc: &mut Rpc| -> Result<(), Status> {
        let peer = rpc.peer_timeout();
        let mut cap = SERVER_CAP.min(peer.unwrap_or(SERVER_CAP));
        match rpc.method() {
            "Save" => *saved.lock().unwrap() = Some((rpc.metadata().clone(), peer.unwrap())),
            "ReplaceShorter" => {
                let (md, timeout) = saved.lock().unwrap().clone().unwrap();
                assert!(timeout < cap);
                *rpc.metadata_mut() = md;
                cap = timeout;
            }
            "Clear" => *rpc.metadata_mut() = Metadata::new(),
            "Tighten" => {
                cap = Duration::from_secs(1);
                rpc.set_timeout(cap);
                rpc.set_timeout(Duration::from_secs(6));
            }
            "Expire" => {
                rpc.set_timeout(Duration::from_millis(1));
                std::thread::sleep(Duration::from_millis(5));
            }
            "NoPeer" => assert!(peer.is_none()),
            "LongPeer" => assert!(peer.unwrap() > SERVER_CAP),
            _ => panic!("unexpected RPC"),
        }
        rpc.metadata_mut().insert("x-new", "ok")?;
        rpc.extensions_mut().insert(Expect { peer, cap });
        Ok(())
    };
    let sink = Arc::new(VecSink::new());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        if router {
            Router::new()
                .add_service(echo)
                .timeout(SERVER_CAP)
                .binary_logger(logger)
                .intercept(edit)
                .serve_listener(listener)
                .await
                .unwrap();
        } else {
            Server::new(echo)
                .timeout(SERVER_CAP)
                .binary_logger(logger)
                .intercept(edit)
                .serve_listener(listener)
                .await
                .unwrap();
        }
    });
    let channel = Channel::connect(addr).await.unwrap();
    for (path, seconds) in [
        ("/probe.Echo/Save", 3),
        ("/probe.Echo/ReplaceShorter", 12),
        ("/probe.Echo/Clear", 4),
        ("/probe.Echo/Tighten", 5),
        ("/probe.Echo/NoPeer", 0),
        ("/probe.Echo/LongPeer", 20),
        ("/probe.Echo/Expire", 5),
        ("/probe.Echo/NoPeer", 0),
    ] {
        let mut request = HelloRequest::new();
        request.set_name("echo");
        let mut r = Request::new(request);
        if seconds != 0 {
            r.set_timeout(Duration::from_secs(seconds));
        }
        let got = channel.unary::<HelloRequest, HelloRequest>(path, r).await;
        if path.ends_with("/Expire") {
            assert_eq!(got.unwrap_err().code(), Code::DeadlineExceeded);
        } else {
            assert_eq!(got.unwrap().into_inner().name().as_bytes(), b"echo");
        }
    }
    assert_eq!(server_calls.load(Ordering::SeqCst), 7);
    assert!(!sink.records().is_empty());
    task.abort();
    println!(
        "router={router} accepted=7 deadline_rejections=1 recovery=true binlog_entries={}",
        sink.len()
    );
}

fn main() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            verify(false).await;
            verify(true).await;
            log_overrun(false).await;
            log_overrun(true).await;
        });
}

// Diagnostic callback consumes the server budget before either dispatch path.
// No peer timeout and no interceptor are present in this control.
#[derive(Debug, Default)]
struct BlockFirstHeader(AtomicUsize);
impl pbrs_grpc::binlog::Sink for BlockFirstHeader {
    fn emit(&self, record: &pbrs_grpc::binlog::LogRecord) {
        if record.entry.event == pbrs_grpc::binlog::EventType::ClientHeader
            && self.0.fetch_add(1, Ordering::SeqCst) == 0
        {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
struct ConstructorCount(Arc<AtomicUsize>);
impl Service for ConstructorCount {
    const NAME: &'static str = "probe.Plain";
    fn call(&self, rpc: Rpc) -> impl std::future::Future<Output = ()> + Send {
        self.0.fetch_add(1, Ordering::SeqCst);
        rpc.unary(|r: Request<HelloRequest>| async move {
            assert_eq!(r.peer_timeout(), None);
            assert_eq!(r.timeout(), Some(Duration::from_millis(20)));
            Ok::<_, Status>(Response::new(r.into_inner()))
        })
    }
}
async fn log_overrun(router: bool) {
    let constructors = Arc::new(AtomicUsize::new(0));
    let service = ConstructorCount(constructors.clone());
    let sink = Arc::new(BlockFirstHeader::default());
    let logger = BinaryLogger::new(BinaryLogFilter::parse("*").unwrap(), sink.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let cap = Duration::from_millis(20);
    let task = tokio::spawn(async move {
        if router {
            Router::new()
                .add_service(service)
                .timeout(cap)
                .binary_logger(logger)
                .serve_listener(listener)
                .await
                .unwrap();
        } else {
            Server::new(service)
                .timeout(cap)
                .binary_logger(logger)
                .serve_listener(listener)
                .await
                .unwrap();
        }
    });
    let channel = Channel::connect(addr).await.unwrap();
    for late in [true, false] {
        let got = channel
            .unary::<HelloRequest, HelloRequest>(
                "/probe.Plain/Check",
                Request::new(HelloRequest::new()),
            )
            .await;
        if late {
            assert_eq!(got.unwrap_err().code(), Code::DeadlineExceeded);
            assert_eq!(constructors.load(Ordering::SeqCst), 0);
        } else {
            got.unwrap();
            assert_eq!(constructors.load(Ordering::SeqCst), 1);
        }
    }
    assert_eq!(sink.0.load(Ordering::SeqCst), 2);
    task.abort();
    println!("router={router} log_overrun=deadline_exceeded late_constructors=0 recovery=true");
}
