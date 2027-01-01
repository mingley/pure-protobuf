//! A failed `accept` concerns one connection or a passing shortage. The
//! server must keep its other connections and keep listening.
#![cfg(unix)]
#![allow(
    clippy::disallowed_methods,
    clippy::expect_used,
    clippy::panic,
    reason = "bounded public server regression controls"
)]

mod common;

use pbrs_grpc::{Channel, GreeterClient, GreeterServer, HelloRequest, Request};
use std::fs::File;
use std::process::Command;
use std::time::Duration;

const LIMITED: &str = "PBRS_TEST_FD_LIMITED";

/// Run `test` alone in a process that may hold only 64 descriptors.
/// Returns true inside that process.
fn limited_process(test: &str) -> bool {
    if std::env::var_os(LIMITED).is_some() {
        return true;
    }
    let output = Command::new("sh")
        .args(["-c", "ulimit -n 64 && exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().expect("test binary"))
        .args(["--exact", test, "--nocapture"])
        .env(LIMITED, "1")
        .output()
        .expect("run limited process");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

fn exhaust_descriptors() -> Vec<File> {
    let mut held = Vec::new();
    while let Ok(file) = File::open("/dev/null") {
        held.push(file);
        assert!(held.len() <= 64, "the descriptor limit must apply");
    }
    held
}

async fn hello(client: &GreeterClient) {
    let request = Request::new(HelloRequest::default());
    tokio::time::timeout(Duration::from_secs(5), client.say_hello(request))
        .await
        .expect("the server must answer")
        .expect("reply");
}

async fn unix_client(path: &std::path::Path) -> GreeterClient {
    GreeterClient::new(Channel::connect_unix(path).await.expect("connect"))
}

#[tokio::test]
async fn tcp_server_survives_descriptor_exhaustion() {
    if !limited_process("tcp_server_survives_descriptor_exhaustion") {
        return;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(GreeterServer::new(common::Echo).serve_with_shutdown(
        listener,
        async {
            stopped.await.ok();
        },
    ));
    let before = GreeterClient::connect(addr).await.expect("connect");
    hello(&before).await;

    let mut held = exhaust_descriptors();
    drop(held.pop());
    // This peer takes the last descriptor, so the server cannot accept it.
    let _waiting = std::net::TcpStream::connect(addr).expect("queued connection");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !server.is_finished(),
        "a full table must not stop the server"
    );
    hello(&before).await;

    drop(held);
    let after = GreeterClient::connect(addr).await.expect("reconnect");
    hello(&after).await;

    // A paused accept loop still answers shutdown.
    let mut held = exhaust_descriptors();
    drop(held.pop());
    let _waiting = std::net::TcpStream::connect(addr).expect("queued connection");
    tokio::time::sleep(Duration::from_millis(10)).await;
    drop((before, after));
    stop.send(()).expect("server is running");
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("shutdown must finish")
        .expect("server task")
        .expect("clean shutdown");
}

#[tokio::test]
async fn unix_server_survives_descriptor_exhaustion() {
    if !limited_process("unix_server_survives_descriptor_exhaustion") {
        return;
    }
    let path = std::env::temp_dir().join(format!("pbrs-accept-{}.sock", std::process::id()));
    let listener = tokio::net::UnixListener::bind(&path).expect("bind");
    let server = tokio::spawn(GreeterServer::new(common::Echo).serve_unix_listener(listener));
    let before = unix_client(&path).await;
    hello(&before).await;

    let mut held = exhaust_descriptors();
    drop(held.pop());
    let _waiting = std::os::unix::net::UnixStream::connect(&path).expect("queued connection");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !server.is_finished(),
        "a full table must not stop the server"
    );
    hello(&before).await;

    drop(held);
    let after = unix_client(&path).await;
    hello(&after).await;
    server.abort();
    std::fs::remove_file(&path).ok();
}

#[tokio::test]
async fn a_stream_of_connections_survives_failed_ones() {
    use std::io::{Error, ErrorKind};
    use tokio_stream::StreamExt as _;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    // Peers that reset or fail a TLS handshake, and a full descriptor table.
    let failed = tokio_stream::iter([
        Err(Error::from(ErrorKind::ConnectionAborted)),
        Err(Error::new(ErrorKind::InvalidData, "not a TLS record")),
        Err(Error::from(ErrorKind::UnexpectedEof)),
        Err(Error::from_raw_os_error(24)),
    ]);
    let incoming = failed.chain(tokio_stream::wrappers::TcpListenerStream::new(listener));
    let server = tokio::spawn(GreeterServer::new(common::Echo).serve_with_incoming(incoming));
    let client = GreeterClient::connect(addr).await.expect("connect");
    hello(&client).await;
    assert!(!server.is_finished());
    server.abort();
}
