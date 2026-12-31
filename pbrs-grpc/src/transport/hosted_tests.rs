//! A lone ping-pong runs on the two connection tasks. Others move away.
#![allow(clippy::expect_used, reason = "the tests fail closed")]

use super::*;
use crate::local_budget::LOCAL_BUDGET;
use crate::{
    Channel, HelloReply, HelloRequest, Request, Response, Rpc, Server, Service, Status, Streaming,
};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::Id;

const BOUND: Duration = Duration::from_secs(10);

fn work(heavy: bool) {
    let begun = Instant::now();
    while heavy && begun.elapsed() < 2 * LOCAL_BUDGET {
        std::hint::spin_loop();
    }
}

/// Forward each item and report the task that polled for it.
fn traced<T: Send + 'static, U: Send + 'static>(
    input: Streaming<T>,
    ran_on: mpsc::UnboundedSender<Id>,
    heavy: bool,
    map: fn(T) -> U,
) -> impl Stream<Item = Result<U, Status>> + Send + 'static {
    futures_util::stream::unfold((input, ran_on), move |(mut input, ran_on)| async move {
        let item = input.message().await.transpose()?;
        work(heavy);
        ran_on.send(tokio::task::id()).ok();
        Some((item.map(map), (input, ran_on)))
    })
}

struct Echo(mpsc::UnboundedSender<Id>);

impl Service for Echo {
    const NAME: &'static str = "echo.Echo";

    async fn call(&self, rpc: Rpc) {
        self.0.send(tokio::task::id()).ok();
        let heavy = rpc.method() == "Heavy";
        rpc.bidi_streaming(|req: Request<Streaming<HelloRequest>>| async move {
            let replies = traced(req.into_inner(), self.0.clone(), heavy, |_| {
                HelloReply::new()
            });
            Ok::<_, Status>(Response::new(Streaming::from_stream(replies)))
        })
        .await;
    }
}

struct Peer {
    channel: Channel,
    server: tokio::task::JoinHandle<()>,
    ran_on: mpsc::UnboundedReceiver<Id>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.server.abort();
    }
}

struct Call {
    input: Option<crate::StreamSender<HelloRequest>>,
    uploads: mpsc::UnboundedReceiver<Id>,
    replies: Streaming<HelloReply>,
}

impl Peer {
    async fn new() -> Self {
        let (sent, ran_on) = mpsc::unbounded_channel();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            Server::new(Echo(sent))
                .serve_with_shutdown(listener, std::future::pending())
                .await
                .ok();
        });
        let channel = Channel::connect(addr).await.expect("connect");
        Self {
            channel,
            server,
            ran_on,
        }
    }

    /// Open a call and return it with the server's connection task.
    async fn open(&mut self, path: &'static str) -> (Call, Id) {
        let (input, requests) = Streaming::channel(1);
        let (sent, uploads) = mpsc::unbounded_channel();
        let requests = traced(requests, sent, path.ends_with("Heavy"), |item| item);
        let replies = self
            .channel
            .bidi_from_stream(path, Request::new(requests))
            .await
            .expect("headers")
            .into_inner();
        let connection = self.ran_on.recv().await.expect("connection");
        let input = Some(input);
        (
            Call {
                input,
                uploads,
                replies,
            },
            connection,
        )
    }

    /// One round trip, as the tasks that ran the upload and the handler.
    async fn turn(&mut self, call: &mut Call) -> (Id, Id) {
        let input = call.input.as_ref().expect("open input");
        input.send(HelloRequest::new()).await.expect("send");
        assert!(call.replies.message().await.expect("reply").is_some());
        (
            call.uploads.recv().await.expect("upload"),
            self.ran_on.recv().await.expect("handler"),
        )
    }
}

impl Call {
    async fn finish(mut self) {
        self.input = None;
        assert!(self.replies.message().await.expect("status").is_none());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lone_ping_pong_stays_on_the_connection_tasks() {
    tokio::time::timeout(BOUND, async {
        let mut peer = Peer::new().await;
        // The budget is wall time, so a preempted call may move away.
        for _ in 0..200 {
            let mut tasks = Vec::new();
            for _ in 0..2 {
                let (mut call, connection) = peer.open("/echo.Echo/Light").await;
                for _ in 0..4 {
                    let (upload, handler) = peer.turn(&mut call).await;
                    tasks.push((upload, handler == connection));
                }
                call.finish().await;
            }
            // Two calls share a task only if it is the connection driver.
            let (driver, _) = tasks[0];
            if tasks.iter().all(|&task| task == (driver, true)) {
                return;
            }
        }
        panic!("every ping-pong left the connection tasks");
    })
    .await
    .expect("ping-pong stalled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn heavy_ping_pongs_move_to_their_own_tasks() {
    tokio::time::timeout(BOUND, async {
        let mut peer = Peer::new().await;
        let mut uploads = Vec::new();
        for _ in 0..10 {
            let (mut call, connection) = peer.open("/echo.Echo/Heavy").await;
            for _ in 0..4 {
                peer.turn(&mut call).await;
            }
            for _ in 0..3 {
                let (upload, handler) = peer.turn(&mut call).await;
                assert_ne!(handler, connection);
                uploads.push(upload);
            }
            call.finish().await;
        }
        // Each call has an upload task of its own.
        uploads.dedup();
        assert_eq!(uploads.len(), 10);
    })
    .await
    .expect("ping-pong stalled");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_leaves_the_driver_when_another_stream_opens() {
    tokio::time::timeout(BOUND, async {
        let mut peer = Peer::new().await;
        let (mut first, _) = peer.open("/echo.Echo/Light").await;
        let (alone, _) = peer.turn(&mut first).await;
        let (mut second, _) = peer.open("/echo.Echo/Light").await;
        let (other, _) = peer.turn(&mut second).await;
        let (shared, _) = peer.turn(&mut first).await;
        assert_ne!(other, shared);
        assert_ne!(alone, other);
        // Both calls still complete, in either order.
        first.finish().await;
        peer.turn(&mut second).await;
        second.finish().await;
    })
    .await
    .expect("ping-pong stalled");
}

struct Idle(UploadSlot);

impl Future for Idle {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<()> {
        Poll::Pending
    }
}

impl HostConnection for Idle {
    fn upload_slot(&self) -> &UploadSlot {
        &self.0
    }
    fn open_streams(&self) -> usize {
        1
    }
}

#[tokio::test]
async fn a_stopped_driver_hands_its_uploads_to_the_runtime() {
    let mut host = Host::new(Idle(UploadSlot::default()), true);
    let gate = std::sync::Arc::new(tokio::sync::Notify::new());
    let mut ends = Vec::new();
    for polled in [true, false] {
        let gate = std::sync::Arc::clone(&gate);
        let upload = async move { gate.notified().await };
        ends.push(run(upload, Some(host.connection.upload_slot())));
        if polled {
            assert!(futures_util::poll!(&mut host).is_pending());
            assert_eq!(host.uploads.len(), 1);
        }
    }
    drop(host);
    tokio::task::yield_now().await;
    gate.notify_waiters();
    for end in ends {
        assert_eq!(end.await, Ok(()));
    }
}

#[tokio::test]
async fn only_an_open_empty_slot_takes_an_upload() {
    let slot = UploadSlot::default();
    let upload = || -> Upload { Box::pin(async {}) };
    assert!(slot.offer(upload()).is_err());
    slot.open();
    assert!(slot.offer(upload()).is_ok());
    assert!(slot.offer(upload()).is_err());
    assert!(slot.close().is_some());
    assert!(slot.offer(upload()).is_err());
    // A refused upload runs on a task of its own.
    assert_eq!(run(async {}, Some(&slot)).await, Ok(()));
}
