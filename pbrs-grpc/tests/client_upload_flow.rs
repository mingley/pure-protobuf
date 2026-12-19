//! Cooperative scheduling and cancellation while a client upload is continuously ready.

#![allow(
    clippy::expect_used,
    clippy::unreachable,
    reason = "test-only encoder needs no decoder and failures must stop the probe"
)]

use bytes::Bytes;
use pbrs_grpc::hello::HelloReply;
use pbrs_grpc::{CallHandle, Channel, Code, CodecMessage, Request, Status, StreamSender};
use std::future::poll_fn;
use std::pin::pin;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicUsize, Ordering},
};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

const TOTAL: usize = 1024;

#[derive(Clone)]
struct Refill {
    tx: Option<StreamSender<Self>>,
    count: Arc<AtomicUsize>,
    cancel: Arc<OnceLock<CallHandle>>,
    cancel_in_len: bool,
}

impl CodecMessage for Refill {
    fn encoded_len(&self) -> usize {
        if self.cancel_in_len {
            if let Some(handle) = self.cancel.get() {
                handle.cancel();
            }
        }
        0
    }
    fn encode_payload<W: pbrs::WireOut>(&self, _: &mut W) -> Result<(), Status> {
        let done = self.count.fetch_add(1, Ordering::Relaxed) + 1;
        if done == 1 && !self.cancel_in_len {
            if let Some(handle) = self.cancel.get() {
                handle.cancel();
            }
        }
        if let Some(tx) = self.tx.as_ref().filter(|_| done < TOTAL) {
            // Emulate an independent ready producer without relying on thread timing.
            let mut send = pin!(tokio::task::unconstrained(tx.send(self.clone())));
            assert!(matches!(
                send.as_mut().poll(&mut Context::from_waker(Waker::noop())),
                Poll::Ready(Ok(()))
            ));
        }
        Ok(())
    }
    fn decode_payload(_: Bytes) -> Result<Self, Status> {
        unreachable!()
    }
    fn empty() -> Self {
        unreachable!()
    }
}

async fn connect() -> (Channel, tokio::task::JoinHandle<()>) {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let driver = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server).await.expect("handshake");
        let request = conn.accept().await.expect("request").expect("stream");
        let _ = conn.accept().await;
        drop(request);
    });
    let channel = Channel::from_io(client, "localhost")
        .await
        .expect("channel");
    (channel, driver)
}

#[derive(Clone, Copy, Debug)]
enum CancelAt {
    Never,
    Length,
    Payload,
}

async fn probe(direct: bool, trigger: CancelAt) {
    let cancel_on_first = !matches!(trigger, CancelAt::Never);
    let cancel_in_len = matches!(trigger, CancelAt::Length);
    let (channel, driver) = connect().await;
    let count = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(OnceLock::new());
    let mut msg = Refill {
        tx: None,
        count: count.clone(),
        cancel: cancel.clone(),
        cancel_in_len,
    };
    let path = "/helloworld.Greeter/ClientHello";
    let call = if direct {
        let items = tokio_stream::iter(std::iter::repeat_n(msg, TOTAL).map(Ok));
        channel
            .stream_buffer(8)
            .client_streaming_from_stream::<_, HelloReply, _>(path, Request::new(items))
    } else {
        let (tx, call) = channel
            .stream_buffer(1)
            .client_streaming::<Refill, HelloReply>(path, Request::new(()));
        msg.tx = Some(tx.clone());
        tx.send(msg).await.expect("first");
        call
    };
    if cancel_on_first {
        assert!(cancel.set(call.handle()).is_ok());
    }
    let mut call = pin!(call);
    if cancel_on_first {
        let error = call.as_mut().await.expect_err("cancelled");
        assert_eq!(error.code(), Code::Cancelled);
    } else {
        poll_fn(|cx| {
            assert!(call.as_mut().poll(cx).is_pending());
            if count.load(Ordering::Relaxed) > 0 {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
    let seen = count.load(Ordering::Relaxed);
    driver.abort();
    if cancel_on_first {
        assert_eq!(
            seen,
            usize::from(!cancel_in_len),
            "cancelled upload, direct={direct}, trigger={trigger:?}"
        );
    } else {
        assert!(
            (1..=64).contains(&seen),
            "encoded {seen} messages in one poll, direct={direct}"
        );
    }
}

#[tokio::test]
async fn continuously_ready_uploads_yield_after_one_burst() {
    for direct in [true, false] {
        tokio::time::timeout(Duration::from_secs(5), probe(direct, CancelAt::Never))
            .await
            .expect("server should receive the upload");
    }
}

#[tokio::test]
async fn cancellation_stops_encoding_even_with_ready_input() {
    for direct in [true, false] {
        for trigger in [CancelAt::Length, CancelAt::Payload] {
            tokio::time::timeout(Duration::from_secs(5), probe(direct, trigger))
                .await
                .expect("cancelled upload should stop");
        }
    }
}

async fn preclosed_cancel(bidi: bool, retry: bool, cancel_in_len: bool) {
    let (channel, driver) = connect().await;
    let channel = channel.stream_buffer(4).byte_budget(64);
    let channel = if retry {
        channel
            .service_config(
                r#"{"methodConfig":[{
                    "name":[{"service":"helloworld.Greeter"}],
                    "retryPolicy":{"maxAttempts":2,"initialBackoff":"0s","maxBackoff":"0s",
                    "backoffMultiplier":1,"retryableStatusCodes":["UNAVAILABLE"]}}]}"#,
            )
            .expect("upload retry policy")
    } else {
        channel
    };
    let count = Arc::new(AtomicUsize::new(0));
    let cancel = Arc::new(OnceLock::new());
    let msg = Refill {
        tx: None,
        count: count.clone(),
        cancel: cancel.clone(),
        cancel_in_len,
    };
    let close = |tx: StreamSender<Refill>, handle| async move {
        for _ in 0..4 {
            tx.send(msg.clone()).await.expect("queue request");
        }
        tx.close();
        assert!(cancel.set(handle).is_ok());
    };
    let status = if bidi {
        let (tx, call) =
            channel.bidi::<Refill, HelloReply>("/helloworld.Greeter/StreamHello", Request::new(()));
        close(tx, call.handle()).await;
        call.await.expect_err("cancelled bidi upload")
    } else {
        let (tx, call) = channel.client_streaming::<Refill, HelloReply>(
            "/helloworld.Greeter/ClientHello",
            Request::new(()),
        );
        close(tx, call.handle()).await;
        call.await.expect_err("cancelled client upload")
    };
    driver.abort();
    assert_eq!(status.code(), Code::Cancelled);
    assert_eq!(channel.byte_budget_allocated(), 0);
    assert_eq!(
        count.load(Ordering::Relaxed),
        usize::from(!cancel_in_len),
        "bidi={bidi}, retry={retry}, cancel_in_len={cancel_in_len}"
    );
}

#[tokio::test]
async fn preclosed_upload_stops_at_the_cancelling_encoder() {
    for bidi in [false, true] {
        for retry in [false, true] {
            for cancel_in_len in [false, true] {
                tokio::time::timeout(
                    Duration::from_secs(5),
                    preclosed_cancel(bidi, retry, cancel_in_len),
                )
                .await
                .expect("cancelled upload should stop");
            }
        }
    }
}
