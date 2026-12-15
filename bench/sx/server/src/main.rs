//! Generated unary and bidirectional echoes for the SX loopback benchmark.
use pbrs_grpc::{Identity, Request, Response, Router, ServerTls, Status, Streaming};
use proto::{Bench, BenchServer, Small};
use std::{env, error::Error, net::SocketAddr, path::PathBuf};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod proto {
    include!(concat!(env!("OUT_DIR"), "/bench.rs"));
}

struct Echo;

impl Bench for Echo {
    async fn unary(&self, request: Request<Small>) -> Result<Response<Small>, Status> {
        Ok(Response::new(request.into_inner()))
    }

    async fn stream(
        &self,
        request: Request<Streaming<Small>>,
    ) -> Result<Response<Streaming<Small>>, Status> {
        // The inbound stream yields decoded messages. Let the generated
        // response encoder drive it directly, one answer per message.
        Ok(Response::new(request.into_inner()))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let mut addr: SocketAddr = "127.0.0.1:50051".parse()?;
    let (mut cert, mut key) = (None, None);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or("missing option value")?;
        match flag.to_str() {
            Some("--addr") => addr = value.to_str().ok_or("invalid address")?.parse()?,
            Some("--tls-cert") => cert = Some(PathBuf::from(value)),
            Some("--tls-key") => key = Some(PathBuf::from(value)),
            _ => return Err(format!("unknown flag {flag:?}").into()),
        }
    }
    if !addr.ip().is_loopback() {
        return Err("use a loopback address".into());
    }
    let router = Router::new().add_service(BenchServer::new(Echo));
    match (cert, key) {
        (None, None) => router.serve(addr).await?,
        (Some(cert), Some(key)) => {
            let identity =
                Identity::from_pem(tokio::fs::read(cert).await?, tokio::fs::read(key).await?)?;
            router.serve_tls(addr, ServerTls::new(identity)?).await?;
        }
        _ => return Err("supply both --tls-cert and --tls-key".into()),
    }
    Ok(())
}
