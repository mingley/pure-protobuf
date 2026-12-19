use super::{Framed, Streaming};
use crate::hello::HelloReply;
use crate::status::{Code, Status};
use futures_core::stream::FusedStream;

#[tokio::test]
async fn channel_batch_reservation_uses_capacity_even_when_full() {
    for (capacity, expected) in [(1, 1), (8, 8), (64, 64), (128, 64)] {
        let (tx, stream) = Streaming::channel(capacity);
        for _ in 0..capacity {
            tx.send(reply("queued")).await.expect("room in channel");
        }
        assert_eq!(stream.initial_batch_capacity(64), expected);
    }
}

async fn exhaust_task_budget() {
    for _ in 0..256 {
        if !tokio::task::coop::has_budget_remaining() {
            break;
        }
        tokio::task::coop::consume_budget().await;
    }
    assert!(!tokio::task::coop::has_budget_remaining());
}

#[tokio::test]
async fn closed_drain_reserves_queued_items_after_the_last_permit() {
    for queued in [0, 1, 5, 33] {
        let (tx, mut stream) = Streaming::channel(64);
        for i in 0..queued {
            tx.send(reply(&i.to_string())).await.expect("queued");
        }
        let permit = tx.tx.clone().reserve_owned().await.expect("spare slot");
        tx.close();
        assert!(stream.drain_closed_channel().is_none());
        assert!(!stream.channel_drained());
        drop(permit);
        assert_eq!(stream.channel_drained(), queued == 0);
        if queued == 5 {
            exhaust_task_budget().await;
        }
        let items = stream.drain_closed_channel().expect("closed channel");
        assert_eq!(items.len(), queued);
        assert_eq!(items.capacity(), queued);
        assert!(stream.channel_drained());
        for (i, item) in items.into_iter().enumerate() {
            assert_eq!(text(&item.expect("message").message), i.to_string());
        }
    }
}

#[tokio::test]
async fn cancelling_a_batch_wait_preserves_the_next_message() {
    let (tx, mut stream) = Streaming::channel(2);
    let mut batch = Vec::new();
    {
        let mut receive = std::pin::pin!(stream.recv_many(&mut batch, 2));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(std::future::Future::poll(receive.as_mut(), &mut cx).is_pending());
    }
    tx.send(reply("retained")).await.expect("send");
    tx.close();
    assert_eq!(stream.recv_many(&mut batch, 0).await, 0);
    assert!(batch.is_empty());
    assert_eq!(stream.recv_many(&mut batch, 2).await, 1);
    assert_eq!(stream.recv_many(&mut batch, 2).await, 0);
    assert_eq!(
        text(&batch.pop().expect("one item").expect("message").message),
        "retained"
    );
}

#[tokio::test]
async fn fallback_only_grows_short_scratch_after_a_refill() {
    let burst = crate::wire::OutBatch::BURST;
    for queued in [0, 3, 4, burst] {
        let (tx, mut stream) = Streaming::channel(burst);
        for _ in 0..queued {
            tx.send(reply("queued")).await.expect("room in channel");
        }
        // Model a three-slot buffer with a fourth message already available.
        let mut batch = Vec::with_capacity(3);
        // Force try_recv_many through its per-item fallback.
        exhaust_task_budget().await;
        assert_eq!(stream.try_recv_many(&mut batch, burst), queued);
        assert_eq!(batch.capacity(), if queued > 3 { burst } else { 3 });
    }
}

#[tokio::test]
async fn external_input_accepts_send_without_sync_and_preserves_stream_auto_traits() {
    struct SendInput(std::cell::Cell<bool>, std::marker::PhantomPinned);

    impl futures_core::Stream for SendInput {
        type Item = Result<HelloReply, Status>;

        fn poll_next(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready((!self.0.replace(true)).then(|| Ok(reply("send"))))
        }
    }

    fn assert_auto_traits<T: Send + Sync + Unpin>() {}
    assert_auto_traits::<Streaming<HelloReply>>();
    let mut stream = Streaming::from_stream(SendInput(
        std::cell::Cell::new(false),
        std::marker::PhantomPinned,
    ));
    assert_eq!(
        text(&stream.message().await.expect("item").expect("message")),
        "send"
    );
    assert!(stream.message().await.expect("end").is_none());
}

#[tokio::test]
async fn external_input_bursts_respect_the_configured_message_bound() {
    for bound in [1, 2, 16] {
        let input =
            futures_util::stream::iter((0..128).map(|_| Ok::<_, crate::Status>(reply("ready"))));
        let mut stream =
            Streaming::from_input(input, crate::MessageLimits::unlimited(), false, bound);
        assert_eq!(stream.initial_batch_capacity(64), bound);
        let mut batch = Vec::new();
        assert_eq!(stream.recv_many(&mut batch, 64).await, bound);
        assert_eq!(batch.len(), bound);
        assert!(
            batch
                .into_iter()
                .all(|item| !item.expect("valid message").compressed)
        );
    }
}

#[tokio::test]
async fn always_ready_external_input_observes_the_cooperative_budget() {
    struct ReadyInput;

    impl futures_core::Stream for ReadyInput {
        type Item = Result<HelloReply, Status>;

        fn poll_next(
            self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready(Some(Ok(HelloReply::new())))
        }
    }

    let mut stream = Streaming::from_input(ReadyInput, crate::MessageLimits::unlimited(), false, 1);
    let mut batch = Vec::new();
    let mut batches = 0;
    std::future::poll_fn(|cx| {
        loop {
            let result = {
                let mut receive = std::pin::pin!(stream.recv_many(&mut batch, 1));
                std::future::Future::poll(receive.as_mut(), cx)
            };
            if result.is_pending() {
                return std::task::Poll::Ready(());
            }
            batches += 1;
            assert!(
                batches <= 256,
                "ready input must yield within a task budget"
            );
            batch.clear();
        }
    })
    .await;
    assert!(batches > 0, "the source made progress before yielding");
}

fn reply(message: &str) -> HelloReply {
    let mut r = HelloReply::new();
    r.set_message(message);
    r
}

fn text(reply: &HelloReply) -> String {
    reply.message().to_str().unwrap_or_default().to_owned()
}

#[tokio::test]
async fn channel_round_trips_messages() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(4);
    let shown_stream = format!("{stream:?}");
    assert!(shown_stream.contains("driver: false"), "{shown_stream}");
    tx.send(reply("one")).await.expect("send");
    tx.send_compressed(reply("two")).await.expect("send");
    assert!(!tx.compress());
    let mut gzip = tx.clone();
    gzip.set_compress(true);
    assert!(gzip.compress());
    assert!(!tx.compress());
    drop(gzip);
    let shown = format!("{tx:?}");
    assert!(shown.contains("compress: false"), "{shown}");
    tx.close();
    let first = stream.message().await.expect("recv").expect("item");
    assert_eq!(text(&first), "one");
    let second = stream.next_framed().await.expect("recv").expect("item");
    assert!(second.compressed);
    assert_eq!(text(&second.message), "two");
    assert!(stream.message().await.expect("end").is_none());
    assert!(stream.is_terminated());
    assert!(stream.message().await.expect("fused").is_none());
}

#[tokio::test]
async fn streaming_is_a_futures_stream() {
    use futures_core::Stream;
    use std::future::poll_fn;
    use std::pin::Pin;

    let (tx, mut stream) = Streaming::<HelloReply>::channel(4);
    tx.send(reply("one")).await.expect("send");
    tx.close();
    let first = poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
        .await
        .expect("item")
        .expect("ok");
    assert_eq!(text(&first), "one");
    assert!(
        poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .is_none()
    );
    assert!(stream.is_terminated());
    assert!(
        poll_fn(|cx| Pin::new(&mut stream).poll_next(cx))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn buffer_is_never_zero() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(0);
    tx.send(reply("nine")).await.expect("send");
    tx.close();
    let got = stream.message().await.expect("recv").expect("item");
    assert_eq!(text(&got), "nine");
}

#[tokio::test]
async fn fail_surfaces_status() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(1);
    tx.fail(Status::not_found("gone")).await;
    let err = stream.message().await.expect_err("status");
    assert_eq!(err.code(), Code::NotFound);
    assert!(stream.is_terminated());
    assert!(stream.message().await.expect("fused after err").is_none());
}

#[tokio::test]
async fn empty_stream_ends_immediately() {
    let mut stream = Streaming::<HelloReply>::empty();
    assert!(!stream.is_terminated());
    assert!(stream.message().await.expect("end").is_none());
    assert!(stream.is_terminated());
    assert!(stream.trailers().await.expect("trailers").is_empty());
    assert!(stream.is_terminated());
}

#[tokio::test]
async fn collect_gathers_all() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(4);
    for name in ["a", "b", "c"] {
        tx.send(reply(name)).await.expect("send");
    }
    tx.close();
    let got: Vec<String> = stream
        .collect()
        .await
        .expect("collect")
        .iter()
        .map(text)
        .collect();
    assert_eq!(got, ["a", "b", "c"]);
}

#[tokio::test]
async fn dropping_the_reader_closes_the_sender() {
    let (tx, stream) = Streaming::<HelloReply>::channel(1);
    assert!(!tx.is_closed());
    drop(stream);
    assert!(tx.is_closed());
    tx.closed().await;
    assert!(tx.send(reply("late")).await.is_err());
    assert!(tx.is_closed());
}

#[tokio::test]
async fn waiting_writes_observe_reader_close_and_preserve_size_errors() {
    use std::task::{Context, Waker};

    let (tx, stream) = Streaming::<HelloReply>::channel(1);
    tx.send(reply("full")).await.expect("first slot");
    let limited = tx
        .clone()
        .for_upload(crate::MessageLimits::new().with_max_encoding(0), false);
    let mut valid = std::pin::pin!(tx.send(reply("queued")));
    let mut oversized = std::pin::pin!(limited.send(reply("oversized")));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(valid.as_mut().poll(&mut cx).is_pending());
    assert!(oversized.as_mut().poll(&mut cx).is_pending());
    drop(stream);
    assert_eq!(valid.await.expect_err("closed").code(), Code::Cancelled);
    assert_eq!(
        oversized.await.expect_err("size").code(),
        Code::ResourceExhausted
    );
}

#[tokio::test]
async fn a_waiting_size_error_follows_already_queued_messages() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(1);
    tx.send(reply("first")).await.expect("first slot");
    let limited = tx.for_upload(crate::MessageLimits::new().with_max_encoding(0), false);
    let mut send = std::pin::pin!(limited.send_compressed(reply("oversized")));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(send.as_mut().poll(&mut cx).is_pending());
    assert_eq!(
        text(&stream.message().await.expect("receive").expect("message")),
        "first"
    );
    let status = send.await.expect_err("size");
    assert_eq!(status.code(), Code::ResourceExhausted);
    let observed = stream.message().await.expect_err("terminal size error");
    assert_eq!(observed.code(), status.code());
    assert_eq!(observed.message(), status.message());
    assert!(stream.message().await.expect("fused").is_none());
}

#[tokio::test]
async fn dropping_a_waiting_write_releases_its_place_in_the_queue() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(1);
    tx.send(reply("first")).await.expect("first slot");
    {
        let mut cancelled = std::pin::pin!(tx.send_compressed(reply("cancelled")));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(
        text(&stream.message().await.expect("read").expect("first")),
        "first"
    );
    tx.send(reply("last")).await.expect("freed slot");
    let last = stream.next_framed().await.expect("read").expect("last");
    assert_eq!(text(&last.message), "last");
    assert!(!last.compressed);
}

#[tokio::test]
async fn a_clone_keeps_the_stream_open() {
    let (tx, mut stream) = Streaming::<HelloReply>::channel(4);
    let extra = tx.clone();
    tx.close();
    extra
        .send(reply("still"))
        .await
        .expect("clone keeps it open");
    extra.close();
    let got = stream.message().await.expect("recv").expect("item");
    assert_eq!(text(&got), "still");
    assert!(stream.message().await.expect("end").is_none());
}

#[test]
fn framed_constructors_set_the_flag() {
    assert!(!Framed::new(1u32).compressed);
    assert!(Framed::compressed(1u32).compressed);
    assert_eq!(Framed::new(7u32).into_inner(), 7);
}

/// Queue two messages in one DATA frame so the second read cannot yield
/// to the background task that sends RST_STREAM after local cancellation.
async fn buffered_wire_response(
    timeout: Option<std::time::Duration>,
) -> (
    Streaming<HelloReply>,
    crate::CallHandle,
    tokio::task::JoinHandle<()>,
) {
    use crate::transport::{SendResponse, SendStream, ServerConnection};
    let (client_io, server_io) = tokio::io::duplex(4096);
    let server = tokio::spawn(async move {
        let mut connection = crate::transport::h2::ServerBuilder::new()
            .handshake(server_io)
            .await
            .expect("server handshake");
        let (_request, mut response) = connection
            .accept()
            .await
            .expect("request")
            .expect("request headers");
        let mut send = response
            .send_response(
                http::Response::builder()
                    .header("content-type", "application/grpc")
                    .body(())
                    .expect("response headers"),
                false,
            )
            .expect("send headers");
        // Two empty protobuf messages, each with its own gRPC prefix.
        send.send_data(bytes::Bytes::from_static(&[0; 10]), false)
            .expect("send messages");
        let mut trailers = http::HeaderMap::new();
        trailers.insert("grpc-status", http::HeaderValue::from_static("0"));
        trailers.insert("x-finished", http::HeaderValue::from_static("yes"));
        send.send_trailers(trailers).expect("send trailers");
        while connection.accept().await.is_some() {}
    });
    let channel = crate::Channel::from_io(client_io, "localhost")
        .await
        .expect("client handshake");
    let client = crate::hello::GreeterClient::new(channel);
    let mut request = crate::Request::new(crate::hello::HelloRequest::new());
    if let Some(timeout) = timeout {
        request.set_timeout(timeout);
    }
    let call = client.server_hello(request);
    let handle = call.handle();
    let mut stream = call.await.expect("response headers").into_inner();
    assert!(stream.message().await.expect("first message").is_some());
    (stream, handle, server)
}

#[tokio::test]
async fn local_cancel_precedes_a_buffered_response_message() {
    let (mut stream, handle, server) = buffered_wire_response(None).await;
    handle.cancel();
    assert_eq!(
        stream.message().await.expect_err("cancelled read").code(),
        Code::Cancelled
    );
    assert!(stream.is_terminated());
    assert!(stream.message().await.expect("fused read").is_none());
    server.abort();
}

#[tokio::test]
async fn local_cancel_precedes_buffered_ok_trailers() {
    let (mut stream, handle, server) = buffered_wire_response(None).await;
    handle.cancel();
    assert_eq!(
        stream
            .trailers()
            .await
            .expect_err("cancelled trailers")
            .code(),
        Code::Cancelled
    );
    assert!(stream.is_terminated());
    assert!(stream.message().await.expect("fused read").is_none());
    server.abort();
}

#[tokio::test]
async fn local_cancel_does_not_reopen_an_observed_clean_end() {
    let (mut stream, handle, server) = buffered_wire_response(None).await;
    assert!(stream.message().await.expect("second message").is_some());
    assert!(stream.message().await.expect("clean end").is_none());
    handle.cancel();
    assert!(stream.message().await.expect("fused read").is_none());
    let trailers = stream.trailers().await.expect("completed trailers");
    assert_eq!(trailers.get("x-finished"), Some("yes"));
    server.abort();
}

#[tokio::test]
async fn local_cancel_does_not_reopen_successfully_read_trailers() {
    let (mut stream, handle, server) = buffered_wire_response(None).await;
    let trailers = stream.trailers().await.expect("clean trailers");
    assert_eq!(trailers.get("x-finished"), Some("yes"));
    assert!(!handle.is_cancelled());
    handle.cancel();
    assert!(stream.message().await.expect("fused read").is_none());
    let trailers = stream.trailers().await.expect("completed trailers");
    assert_eq!(trailers.get("x-finished"), Some("yes"));
    server.abort();
}

#[tokio::test(start_paused = true)]
async fn local_cancel_preserves_an_expired_response_deadline() {
    let timeout = std::time::Duration::from_secs(1);
    let (mut stream, handle, server) = buffered_wire_response(Some(timeout)).await;
    tokio::time::advance(timeout).await;
    handle.cancel();
    assert_eq!(
        stream.message().await.expect_err("expired read").code(),
        Code::DeadlineExceeded
    );
    assert!(stream.message().await.expect("fused read").is_none());
    server.abort();
}

#[tokio::test]
async fn streaming_is_fused_after_end() {
    use futures_core::Stream;
    use futures_core::stream::FusedStream;
    use std::future::poll_fn;
    use std::pin::Pin;

    let mut empty = Streaming::<HelloReply>::empty();
    assert!(!empty.is_terminated());
    let shown = format!("{empty:?}");
    assert!(shown.contains("terminated: false"), "{shown}");
    assert!(empty.message().await.expect("end").is_none());
    assert!(empty.is_terminated());
    let shown = format!("{empty:?}");
    assert!(shown.contains("terminated: true"), "{shown}");
    assert!(empty.message().await.expect("fused").is_none());
    assert!(
        poll_fn(|cx| Pin::new(&mut empty).poll_next(cx))
            .await
            .is_none()
    );

    let (tx, mut stream) = Streaming::<HelloReply>::channel(1);
    tx.close();
    assert!(!stream.is_terminated());
    assert!(stream.message().await.expect("end").is_none());
    assert!(stream.is_terminated());
    assert!(stream.message().await.expect("fused").is_none());

    let (tx, mut fail) = Streaming::<HelloReply>::channel(1);
    tx.fail(Status::not_found("gone")).await;
    assert!(!fail.is_terminated());
    let err = fail.message().await.expect_err("status");
    assert_eq!(err.code(), Code::NotFound);
    assert!(fail.is_terminated());
    let shown = format!("{fail:?}");
    assert!(shown.contains("terminated: true"), "{shown}");
    assert!(fail.message().await.expect("fused after err").is_none());
    assert!(
        poll_fn(|cx| Pin::new(&mut fail).poll_next(cx))
            .await
            .is_none()
    );

    let (tx, mut via_stream) = Streaming::<HelloReply>::channel(1);
    tx.fail(Status::internal("boom")).await;
    let err = poll_fn(|cx| Pin::new(&mut via_stream).poll_next(cx))
        .await
        .expect("item")
        .expect_err("status");
    assert_eq!(err.code(), Code::Internal);
    assert!(via_stream.is_terminated());
    assert!(
        poll_fn(|cx| Pin::new(&mut via_stream).poll_next(cx))
            .await
            .is_none()
    );
}
