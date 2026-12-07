use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, VecSink};
use pbrs_grpc::hello::{HelloReply, HelloRequest};
use pbrs_grpc::{Channel, Metadata, Request, Response, Router, Rpc, Service, Status};
use std::{fmt::Write as _, io::Write as _, sync::Arc};

fn fields(m: &mut Metadata) -> Result<(), Status> {
    m.insert("a", "1")?;
    m.insert("b-long", "12345")?;
    m.insert("c", "3")?;
    m.insert_bin("d-bin", [0, 255, 128])?;
    Ok(())
}

struct Echo;
impl Service for Echo {
    const NAME: &'static str = "trace.Peer";
    async fn call(&self, rpc: Rpc) {
        rpc.unary(|request: Request<HelloRequest>| async move {
            assert_eq!(request.get_ref().name().as_bytes(), b"a");
            assert_eq!(request.metadata().get_bin("d-bin").unwrap(), [0, 255, 128]);
            assert!(request.metadata().get_bin("grpc-trace-bin").is_none());
            let mut reply = HelloReply::new();
            reply.set_message("ok");
            let mut reply = Response::new(reply);
            fields(reply.metadata_mut())?;
            fields(reply.trailers_mut())?;
            Ok::<_, Status>(reply)
        })
        .await;
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let (mode, cap) = (args[1].as_str(), args[2].as_str());
    let filter = if cap == "full" {
        "*".to_string()
    } else {
        format!("*{{h:{cap}}}")
    };
    let sink = Arc::new(VecSink::new());
    let log = BinaryLogger::new(BinaryLogFilter::parse(&filter).unwrap(), sink.clone());
    // These ordinary fixtures carry artificial binary bytes also sent by the
    // Java peer. Other modes exercise the shipping redaction default.
    let log = if matches!(mode, "client" | "server") {
        log.allow_sensitive_values()
    } else {
        log
    };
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
        let channel = Channel::connect(args[3].parse::<std::net::SocketAddr>().unwrap())
            .await
            .unwrap()
            .binary_logger(log);
        let mut msg = HelloRequest::new();
        msg.set_name("a");
        let mut req = Request::new(msg);
        match mode {
            "client" | "maskedbinary" => fields(req.metadata_mut()).unwrap(),
            "mask" => {
                req.metadata_mut()
                    .insert("authorization", "fixture")
                    .unwrap();
                req.metadata_mut().insert("x-mask", "u").unwrap();
                req.metadata_mut().mark_sensitive("x-mask");
                req.metadata_mut().insert("z", "1").unwrap();
            }
            "auth" => {
                req.metadata_mut()
                    .insert("authorization", "fixture")
                    .unwrap();
            }
            _ => panic!("unknown role"),
        }
        assert!(
            req.metadata_mut()
                .insert_bin("grpc-trace-bin", [0, 1])
                .is_err()
        );
        let response = channel
            .unary::<_, HelloReply>("/trace.Peer/Echo", req)
            .await
            .unwrap();
        assert_eq!(response.get_ref().message().as_bytes(), b"ok");
        assert_eq!(response.metadata().get_bin("d-bin").unwrap(), [0, 255, 128]);
        assert_eq!(response.trailers().get_bin("d-bin").unwrap(), [0, 255, 128]);
    }
    for record in sink.records() {
        if matches!(
            record.entry.event,
            EventType::ClientHeader | EventType::ServerHeader | EventType::ServerTrailer
        ) {
            let mut hex = String::new();
            for byte in &record.bytes {
                write!(hex, "{byte:02x}").unwrap();
            }
            println!("{hex}");
        }
    }
}
