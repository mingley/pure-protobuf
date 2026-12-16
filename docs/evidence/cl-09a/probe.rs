//! Probe live client pump capacity through generated RPCs.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    reason = "local integration test"
)]

mod common;
use crate::{Channel, Request, ServerConfig, hello::GreeterClient};

#[tokio::test]
async fn generated_live_calls_with_full_queues() {
    let (addr, _server) = common::spawn_greeter_server(ServerConfig::default()).await;
    let channel = Channel::connect(addr).await.unwrap();
    for depth in [1, 8, 16, 64, 128] {
        let client = GreeterClient::new(channel.clone().stream_buffer(depth));
        for bidi in [false, true] {
            let names: Vec<_> = (0..129).map(|i| i.to_string()).collect();
            eprintln!("CL09 LIVE {depth} {bidi}");
            let (tx, upload, duplex) = if bidi {
                let (tx, call) = client.stream_hello(Request::new(()));
                (tx, None, Some(call))
            } else {
                let (tx, call) = client.client_hello(Request::new(()));
                (tx, Some(call), None)
            };
            let rest = tx.clone();
            for name in names.iter().take(depth) {
                tx.send(common::req(name)).await.unwrap();
            }
            tx.close();
            let write = async {
                for name in names.iter().skip(depth) {
                    rest.send(common::req(name)).await.unwrap();
                }
                rest.close();
            };
            let read = async {
                if let Some(call) = upload {
                    let response = call.await.unwrap().into_inner();
                    assert_eq!(common::name_of(&response), names.join(","));
                }
                if let Some(call) = duplex {
                    let mut replies = call.await.unwrap().into_inner();
                    for name in &names {
                        let response = replies.message().await.unwrap().unwrap();
                        assert_eq!(common::name_of(&response), *name);
                    }
                    assert!(replies.message().await.unwrap().is_none());
                }
            };
            tokio::join!(biased; read, write);
        }
    }
}

// A producer that polls immediately on every permit release. This forces
// one particular valid interleaving, with no sleeps or timing assumptions.
use crate::{Streaming, hello::HelloRequest};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Wake, Waker},
};

struct Refill(Mutex<Pin<Box<dyn Future<Output = ()> + Send>>>);

impl Wake for Refill {
    fn wake(self: Arc<Self>) {
        let waker = Waker::from(self.clone());
        let mut cx = std::task::Context::from_waker(&waker);
        let mut producer = self.0.lock().unwrap();
        let _ = std::pin::pin!(tokio::task::coop::unconstrained(producer.as_mut())).poll(&mut cx);
    }
}

#[tokio::test]
async fn eager_refill() {
    let burst = crate::wire::OutBatch::BURST;
    for fallback in [false, true] {
        for depth in [1, 8, 16, 33, 63, 64, 128] {
            let (tx, mut rx) = Streaming::channel(depth);
            for _ in 0..depth {
                tx.send(HelloRequest::new()).await.unwrap();
            }
            let sender = tx.clone();
            let refill = Arc::new(Refill(Mutex::new(Box::pin(async move {
                for _ in 0..burst {
                    sender.send(HelloRequest::new()).await.unwrap();
                }
            }))));
            refill.clone().wake();
            if fallback {
                for _ in 0..256 {
                    if !tokio::task::coop::has_budget_remaining() {
                        break;
                    }
                    tokio::task::coop::consume_budget().await;
                }
                assert!(!tokio::task::coop::has_budget_remaining());
            } else {
                tokio::task::yield_now().await;
                assert!(tokio::task::coop::has_budget_remaining());
            }
            let mut batch = Vec::with_capacity(rx.initial_batch_capacity(burst));
            eprintln!(
                "CL09 REFILL {depth} {fallback} {:p} {}",
                batch.as_ptr(),
                batch.capacity()
            );
            let count = rx.try_recv_many(&mut batch, burst);
            eprintln!("CL09 END {:p} {} {count}", batch.as_ptr(), batch.capacity());
            assert_eq!(count, if fallback { burst } else { depth.min(burst) });
            assert!(batch.iter().all(Result::is_ok));
            // Release any remaining blocked sends before dropping the receiver.
            let mut received = count;
            while received < depth + burst {
                batch.clear();
                let read = rx.try_recv_many(&mut batch, burst);
                assert!(read > 0);
                received += read;
            }
            assert_eq!(received, depth + burst);
        }
    }
}

#[tokio::test]
async fn unrelated_receive_shapes_do_not_reserve_a_burst() {
    let burst = crate::wire::OutBatch::BURST;
    for (initial, limit, prefixed) in [(3, burst, true), (3, burst * 16, false), (0, burst, false)]
    {
        let (tx, mut rx) = Streaming::channel(4);
        for _ in 0..4 {
            tx.send(HelloRequest::new()).await.unwrap();
        }
        let mut batch = Vec::with_capacity(initial);
        if prefixed {
            batch.push(Ok(crate::stream::Framed::new(HelloRequest::new())));
        }
        for _ in 0..256 {
            if !tokio::task::coop::has_budget_remaining() {
                break;
            }
            tokio::task::coop::consume_budget().await;
        }
        assert!(!tokio::task::coop::has_budget_remaining());
        assert_eq!(rx.try_recv_many(&mut batch, limit), 4);
        assert_eq!(batch.len(), 4 + usize::from(prefixed));
        assert!(batch.capacity() < burst);
    }
}
