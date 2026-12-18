use super::*;
use std::future::Future;
use tokio::io::DuplexStream;
use tokio::task::JoinHandle;

pub(super) fn client_mtls() -> ClientTls {
    ClientTls::ca_mtls("localhost", CA, client_identity()).expect("mtls client")
}

pub(super) fn client_ca() -> ClientTls {
    ClientTls::ca("localhost", CA).expect("client tls")
}

pub(super) fn tls_identity() -> ServerTls {
    ServerTls::new(server_identity()).expect("server tls")
}

pub(super) fn mtls_identity() -> ServerTls {
    ServerTls::mtls(server_identity(), CA).expect("mtls server")
}

/// Keep constructing the service inside the task. Several fixtures wait for
/// the caller to connect before the server can make progress.
fn spawn<F>(serve: impl FnOnce() -> F + Send + 'static) -> JoinHandle<()>
where
    F: Future<Output = Result<(), Status>> + Send,
{
    tokio::spawn(async move {
        let _ = serve().await;
    })
}

pub(super) async fn start_tcp<F>(
    serve: impl FnOnce(TcpListener) -> F + Send + 'static,
) -> (SocketAddr, JoinHandle<()>)
where
    F: Future<Output = Result<(), Status>> + Send,
{
    let (addr, listener) = bind().await;
    (addr, spawn(move || serve(listener)))
}

pub(super) fn start_duplex<F>(
    serve: impl FnOnce(DuplexStream) -> F + Send + 'static,
) -> (DuplexStream, JoinHandle<()>)
where
    F: Future<Output = Result<(), Status>> + Send,
{
    let (client, server) = duplex_pair();
    (client, spawn(move || serve(server)))
}

#[cfg(unix)]
pub(super) fn start_unix<F>(
    serve: impl FnOnce(std::path::PathBuf) -> F + Send + 'static,
) -> (std::path::PathBuf, UnixSockGuard, JoinHandle<()>)
where
    F: Future<Output = Result<(), Status>> + Send,
{
    let (path, guard) = unix_test_path();
    let address = path.clone();
    (path, guard, spawn(move || serve(address)))
}
