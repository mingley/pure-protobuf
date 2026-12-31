//! Light uploads run where their DATA is decoded. Heavy ones move away.
#![allow(clippy::expect_used, reason = "the tests fail closed")]

use crate::{
    Channel, HelloReply, HelloRequest, Request, Response, Rpc, Server, Service, Status, Streaming,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};
use tokio::task::Id;

const BOUND: Duration = Duration::from_secs(5);

struct Dropped(Arc<Notify>);
impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

struct Uploads {
    /// The tasks that polled each upload first and last. The connection
    /// always polls first.
    ran_on: mpsc::UnboundedSender<[Id; 2]>,
    waiting: Arc<Notify>,
    dropped: Arc<Notify>,
}

impl Service for Uploads {
    const NAME: &'static str = "up.Up";

    async fn call(&self, rpc: Rpc) {
        let connection = tokio::task::id();
        let heavy = rpc.method() == "Heavy";
        rpc.client_streaming(|req: Request<Streaming<HelloRequest>>| async move {
            let _dropped = Dropped(Arc::clone(&self.dropped));
            let mut input = req.into_inner();
            while input.message().await?.is_some() {
                if heavy {
                    let begun = Instant::now();
                    while begun.elapsed() < 2 * crate::local_budget::LOCAL_BUDGET {
                        std::hint::spin_loop();
                    }
                }
                self.waiting.notify_one();
                // Suspend even when the next message is already here.
                tokio::task::yield_now().await;
            }
            self.ran_on.send([connection, tokio::task::id()]).ok();
            Ok::<_, Status>(Response::new(HelloReply::new()))
        })
        .await;
    }
}

struct Peer {
    channel: Channel,
    server: tokio::task::JoinHandle<()>,
    ran_on: mpsc::UnboundedReceiver<[Id; 2]>,
    waiting: Arc<Notify>,
    dropped: Arc<Notify>,
}

async fn peer() -> Peer {
    let (sent, ran_on) = mpsc::unbounded_channel();
    let waiting = Arc::new(Notify::new());
    let dropped = Arc::new(Notify::new());
    let service = Uploads {
        ran_on: sent,
        waiting: Arc::clone(&waiting),
        dropped: Arc::clone(&dropped),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("address");
    let server = tokio::spawn(async move {
        Server::new(service)
            .serve_with_shutdown(listener, std::future::pending())
            .await
            .ok();
    });
    let channel = Channel::connect(addr).await.expect("connect");
    Peer {
        channel,
        server,
        ran_on,
        waiting,
        dropped,
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Peer {
    /// Upload a few messages and tell whether the call stayed put.
    async fn upload(&mut self, path: &'static str) -> bool {
        let (tx, call) = self
            .channel
            .client_streaming::<HelloRequest, HelloReply>(path, Request::new(()));
        let call = tokio::spawn(call);
        for _ in 0..4 {
            tx.send(HelloRequest::new()).await.expect("send");
            self.waiting.notified().await;
        }
        drop(tx);
        call.await.expect("call task").expect("reply");
        let [first, last] = self.ran_on.recv().await.expect("placement");
        first == last
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn light_uploads_finish_on_the_connection_task() {
    tokio::time::timeout(BOUND, async {
        let mut peer = peer().await;
        // The budget is wall time, so a preempted upload may move away.
        let mut stayed = false;
        for _ in 0..200 {
            stayed = peer.upload("/up.Up/Light").await;
            if stayed {
                break;
            }
        }
        assert!(stayed, "every light upload left the connection task");
    })
    .await
    .expect("uploads stalled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn heavy_uploads_move_to_their_own_task() {
    tokio::time::timeout(BOUND, async {
        let mut peer = peer().await;
        for _ in 0..20 {
            assert!(!peer.upload("/up.Up/Heavy").await);
        }
    })
    .await
    .expect("uploads stalled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_upload_lets_others_finish_and_drops_when_cancelled() {
    tokio::time::timeout(BOUND, async {
        let mut peer = peer().await;
        for path in ["/up.Up/Light", "/up.Up/Heavy"] {
            let (tx, call) = peer
                .channel
                .client_streaming::<HelloRequest, HelloReply>(path, Request::new(()));
            let call = tokio::spawn(call);
            tx.send(HelloRequest::new()).await.expect("send");
            peer.waiting.notified().await;
            peer.upload("/up.Up/Light").await;
            peer.dropped.notified().await;
            // Cancelling the parked call releases its handler.
            call.abort();
            drop(tx);
            peer.dropped.notified().await;
        }
    })
    .await
    .expect("an upload stalled or outlived its call");
}
