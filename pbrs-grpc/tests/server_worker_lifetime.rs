//! The server owns accepted calls. A manually polled connection owns its own progress.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "intentional panic and fail-closed public lifetime checks"
)]

use pbrs_grpc::{
    Channel, HelloReply, HelloRequest, Request, Response, Rpc, Server, Service, Status,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Notify, oneshot};
use tokio::time::timeout;

const BOUND: Duration = Duration::from_secs(5);
const QUIET: Duration = Duration::from_millis(20);

#[derive(Default)]
struct Signals {
    entered: Notify,
    cancelled: Notify,
    release: Notify,
    dropped: Notify,
}

struct Probe(Arc<Signals>);
struct Held(Arc<Signals>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.dropped.notify_one();
    }
}

impl Service for Probe {
    const NAME: &'static str = "test.Probe";

    async fn call(&self, rpc: Rpc) {
        let state = self.0.clone();
        let manual = rpc.method() == "Manual";
        let deferred = rpc.method() == "Deferred";
        if deferred || rpc.method() == "Immediate" {
            if deferred {
                tokio::task::yield_now().await;
            }
            panic!("intentional sibling failure");
        }
        rpc.unary(move |req: Request<HelloRequest>| async move {
            let _held = Held(state.clone());
            if manual {
                state.entered.notify_one();
                state.release.notified().await;
            } else {
                let cancelled = req.cancelled();
                let signal = state.clone();
                drop(tokio::spawn(async move {
                    cancelled.await;
                    signal.cancelled.notify_one();
                }));
                tokio::task::yield_now().await;
                // Keep this poll live after cancellation, even when aborted.
                tokio::task::block_in_place(|| {
                    state.entered.notify_one();
                    tokio::runtime::Handle::current()
                        .block_on(timeout(BOUND, state.release.notified()))
                        .unwrap();
                });
            }
            Ok::<_, Status>(Response::new(HelloReply::new()))
        })
        .await;
    }
}

async fn check_drain(sibling: Option<&'static str>) {
    let state = Arc::new(Signals::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let server = Server::new(Probe(state.clone())).max_connection_age_grace(QUIET);
    let mut serving = tokio::spawn(server.serve_with_shutdown(listener, async move {
        done.await.unwrap();
    }));
    let channel = Channel::connect(addr).await.unwrap();
    let call = |path| channel.unary::<_, HelloReply>(path, Request::new(HelloRequest::new()));
    let held = tokio::spawn(call("/test.Probe/Hold"));
    state.entered.notified().await;
    if let Some(path) = sibling {
        assert!(call(path).await.is_err());
    }
    stop.send(()).unwrap();
    state.cancelled.notified().await;
    let early = timeout(QUIET, &mut serving).await;
    state.release.notify_one();
    assert!(early.is_err(), "reported drain with a live handler");
    serving.await.unwrap().unwrap();
    state.dropped.notified().await;
    assert!(held.await.unwrap().is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn shutdown_and_panics_wait_for_cancelled_handlers_to_drop() {
    for path in [
        None,
        Some("/test.Probe/Immediate"),
        Some("/test.Probe/Deferred"),
    ] {
        timeout(BOUND, check_drain(path)).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pausing_serve_connection_also_pauses_its_handlers() {
    timeout(BOUND, async {
        let state = Arc::new(Signals::default());
        let (io, peer) = tokio::io::duplex(64 * 1024);
        let mut server = Box::pin(Server::new(Probe(state.clone())).serve_connection(io));
        let request = tokio::spawn(async move {
            let channel = Channel::from_io(peer, "localhost").await.unwrap();
            channel
                .unary::<_, HelloReply>("/test.Probe/Manual", Request::new(HelloRequest::new()))
                .await
                .unwrap();
            channel
        });
        tokio::select! {
            _ = &mut server => panic!("connection closed"),
            _ = state.entered.notified() => {}
        }
        state.release.notify_one();
        assert!(timeout(QUIET, state.dropped.notified()).await.is_err());
        tokio::select! {
            _ = &mut server => panic!("connection closed before client received the response"),
            result = request => drop(result.unwrap()),
        }
        state.dropped.notified().await;
    })
    .await
    .unwrap();
}
