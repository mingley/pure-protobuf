use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, VecSink};
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Request, Response, Router, Rpc, Service, Status};
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Arc;
use std::time::Duration;

struct Echo;
impl Service for Echo {
    const NAME: &'static str = "trace.Peer";
    async fn call(&self, rpc: Rpc) {
        assert_eq!(rpc.method(), "Echo");
        rpc.unary(|request: Request<HelloRequest>| async move {
            // Reserved inbound metadata is available to the logger alone.
            assert!(request.metadata().get_bin("grpc-trace-bin").is_none());
            let control = request.get_ref().name().as_bytes() == b"control";
            if control {
                assert_eq!(
                    request.metadata().get_bin("x-request-bin").unwrap(),
                    [1, 255]
                );
            }
            let mut reply = HelloReply::new();
            reply.set_message("ok");
            let mut reply = Response::new(reply);
            assert!(
                reply
                    .metadata_mut()
                    .insert_bin("grpc-trace-bin", [99])
                    .is_err()
            );
            assert!(
                reply
                    .trailers_mut()
                    .insert_bin("grpc-trace-bin", [99])
                    .is_err()
            );
            if control {
                reply.metadata_mut().insert_bin("x-header-bin", [2, 255])?;
                reply.trailers_mut().insert_bin("x-trailer-bin", [3, 255])?;
            }
            Ok::<_, Status>(reply)
        })
        .await;
    }
}

fn emit(sink: &VecSink) {
    for record in sink.records() {
        if matches!(
            record.entry.event,
            EventType::ClientHeader | EventType::ServerHeader | EventType::ServerTrailer
        ) {
            let mut hex = String::new();
            for b in &record.bytes {
                write!(hex, "{b:02x}").unwrap();
            }
            println!("{hex}");
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let (mode, cap) = (&args[0], &args[1]);
    let sink = Arc::new(VecSink::new());
    let filter = match cap.as_str() {
        "full" => "*",
        "zero" => "*{h:0}",
        _ => panic!(),
    };
    let log = BinaryLogger::new(BinaryLogFilter::parse(filter).unwrap(), sink.clone());
    if mode == "server" {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        println!("{}", listener.local_addr().unwrap());
        std::io::stdout().flush().unwrap();
        let (stop, wait) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            let _ = stop.send(());
        });
        Router::new()
            .add_service(Echo)
            .binary_logger(log)
            .serve_with_shutdown(listener, async {
                let _ = wait.await;
            })
            .await
            .unwrap();
    } else {
        assert_eq!(mode, "client");
        let ch = Channel::connect(args[2].parse::<std::net::SocketAddr>().unwrap())
            .await
            .unwrap()
            .binary_logger(log);
        for name in ["trace", "control"] {
            let mut msg = HelloRequest::new();
            msg.set_name(name);
            let mut request = Request::new(msg);
            request.set_timeout(Duration::from_secs(5));
            assert!(
                request
                    .metadata_mut()
                    .insert_bin("grpc-trace-bin", [99])
                    .is_err()
            );
            if name == "control" {
                request
                    .metadata_mut()
                    .insert_bin("x-request-bin", [1, 255])
                    .unwrap();
            }
            let r = ch
                .unary::<HelloRequest, HelloReply>("/trace.Peer/Echo", request)
                .await
                .unwrap();
            assert_eq!(r.get_ref().message().as_bytes(), b"ok");
            assert!(r.metadata().get_bin("grpc-trace-bin").is_none());
            assert!(r.trailers().get_bin("grpc-trace-bin").is_none());
            if name == "control" {
                assert_eq!(r.metadata().get_bin("x-header-bin").unwrap(), [2, 255]);
                assert_eq!(r.trailers().get_bin("x-trailer-bin").unwrap(), [3, 255]);
            }
        }
    }
    emit(&sink);
}
