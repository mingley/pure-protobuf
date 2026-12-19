//! Observable cancellation lifetime and drop order of the response writer.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "explicit completion, abandonment, and panic assertions"
)]

use super::{CancelFlag, CancelOnDrop, hold_cancel};
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

#[expect(
    clippy::disallowed_types,
    reason = "synchronous poll/drop event recording; each lock guard ends within its statement before any await"
)]
type Events = Arc<std::sync::Mutex<Vec<(&'static str, bool)>>>;

#[derive(Clone, Copy)]
enum Mode {
    Pending,
    Ready,
    Panic,
}

struct Writer {
    mode: Mode,
    cancelled: Arc<CancelFlag>,
    events: Events,
}

impl Future for Writer {
    type Output = ();

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<()> {
        let name = match self.mode {
            Mode::Pending => "pending",
            Mode::Ready => "ready",
            Mode::Panic => "panic",
        };
        self.events
            .lock()
            .expect("events")
            .push((name, self.cancelled.is_cancelled()));
        match self.mode {
            Mode::Pending => Poll::Pending,
            Mode::Ready => Poll::Ready(()),
            Mode::Panic => panic!("writer poll panic"),
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.events
            .lock()
            .expect("events")
            .push(("drop", self.cancelled.is_cancelled()));
    }
}

fn prepare(mode: Mode) -> (CancelOnDrop, Writer, Arc<CancelFlag>, Events) {
    let cancelled = CancelFlag::new();
    let events = Events::default();
    (
        CancelOnDrop::new(Arc::clone(&cancelled)),
        Writer {
            mode,
            cancelled: Arc::clone(&cancelled),
            events: events.clone(),
        },
        cancelled,
        events,
    )
}

#[test]
fn unpolled_drop_cancels_before_dropping_the_writer() {
    let (cancel, write, cancelled, events) = prepare(Mode::Pending);
    let held = hold_cancel(cancel, write);
    assert!(!cancelled.is_cancelled());
    drop(held);
    assert!(cancelled.is_cancelled());
    assert_eq!(*events.lock().expect("events"), [("drop", true)]);
}

#[tokio::test]
async fn pending_drop_keeps_the_guard_until_abandonment() {
    let (cancel, write, cancelled, events) = prepare(Mode::Pending);
    let mut held = Box::pin(hold_cancel(cancel, write));
    poll_fn(|cx| {
        assert!(held.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert!(!cancelled.is_cancelled());
    drop(held);
    assert!(cancelled.is_cancelled());
    assert_eq!(
        *events.lock().expect("events"),
        [("pending", false), ("drop", true)]
    );
}

#[tokio::test]
async fn ready_await_cancels_before_dropping_the_completed_writer() {
    let (cancel, write, cancelled, events) = prepare(Mode::Ready);
    hold_cancel(cancel, write).await;
    assert!(cancelled.is_cancelled());
    assert_eq!(
        *events.lock().expect("events"),
        [("ready", false), ("drop", true)]
    );
}

#[tokio::test]
async fn panicking_poll_cancels_before_dropping_the_writer() {
    let (cancel, write, cancelled, events) = prepare(Mode::Panic);
    let task = tokio::spawn(async move { hold_cancel(cancel, write).await });
    assert!(task.await.expect_err("writer panicked").is_panic());
    assert!(cancelled.is_cancelled());
    assert_eq!(
        *events.lock().expect("events"),
        [("panic", false), ("drop", true)]
    );
}

#[tokio::test(start_paused = true)]
async fn pending_reply_distinguishes_remote_resets_deadlines_and_producer_status() {
    let formats: &[(&str, &[u8])] = &[
        ("application/grpc", &[0; 5]),
        #[cfg(feature = "grpc-web")]
        ("application/grpc-web", &[0; 5]),
        #[cfg(feature = "grpc-web")]
        ("application/grpc-web-text", b"AAAAAAA="),
    ];
    for &(content_type, request) in formats {
        check_pending_reply(content_type, request).await;
    }
}

async fn check_pending_reply(content_type: &'static str, payload: &'static [u8]) {
    use crate::binlog::{BinaryLogFilter, BinaryLogger, EventType, VecSink};
    use crate::telemetry::{CallLabels, CancellationEvent, CancellationReason, LifecycleObserver};
    use crate::{
        Code, HelloReply, HelloRequest, Request, Response, Rpc, Server, Service, Status,
        StreamSender, Streaming,
    };
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    #[derive(Debug, PartialEq)]
    enum Event {
        Cancel(CancellationReason),
        End(Code),
    }

    struct Observe(UnboundedSender<Event>);
    impl LifecycleObserver for Observe {
        fn on_cancellation(&self, event: &CancellationEvent<'_>) {
            self.0
                .send(Event::Cancel(event.reason))
                .expect("cancel log");
        }

        fn on_server_call_end(&self, _: &CallLabels<'_>, status: &Status, _: Duration) {
            self.0.send(Event::End(status.code())).expect("end log");
        }
    }

    struct Hold(UnboundedSender<StreamSender<HelloReply>>);
    impl Service for Hold {
        const NAME: &'static str = "test.Hold";
        async fn call(&self, rpc: Rpc) {
            if rpc.method() == "Unary" {
                return rpc
                    .unary(|_: Request<HelloRequest>| async {
                        Ok::<_, Status>(Response::new(HelloReply::new()))
                    })
                    .await;
            }
            rpc.server_streaming(|_: Request<HelloRequest>| async {
                let (tx, stream) = Streaming::channel(1);
                tx.send(HelloReply::new()).await?;
                self.0.send(tx).expect("producer handle");
                Ok::<_, Status>(Response::new(stream))
            })
            .await;
        }
    }

    enum Trigger {
        Reset(h2::Reason),
        Expire,
        Fail,
        BlockedUnary,
        NoBuffer,
    }
    use CancellationReason::{DeadlineExceeded, PeerReset};
    use Trigger::{BlockedUnary, Expire, Fail, NoBuffer, Reset};
    for (trigger, expected, code) in [
        (Reset(h2::Reason::CANCEL), Some(PeerReset), Code::Cancelled),
        (
            Reset(h2::Reason::PROTOCOL_ERROR),
            Some(PeerReset),
            Code::Internal,
        ),
        (Expire, Some(DeadlineExceeded), Code::DeadlineExceeded),
        (Fail, None, Code::Cancelled),
        (BlockedUnary, Some(PeerReset), Code::Cancelled),
        (NoBuffer, None, Code::Unavailable),
    ] {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (log, mut events) = unbounded_channel();
            let (tx, mut producers) = unbounded_channel();
            let (peer, io) = tokio::io::duplex(8192);
            let sink = Arc::new(VecSink::new());
            let logger =
                BinaryLogger::new(BinaryLogFilter::parse("*").expect("filter"), sink.clone());
            let mut server = Server::new(Hold(tx))
                .observer(Observe(log))
                .binary_logger(logger);
            let unary = matches!(trigger, BlockedUnary);
            let mut client = h2::client::Builder::new();
            if unary {
                client.initial_window_size(1);
                server = server.config(crate::ServerConfig::new().max_send_buffer_size(1));
            } else if matches!(trigger, NoBuffer) {
                server = server.config(crate::ServerConfig::new().max_send_buffer_size(0));
            }
            let server = tokio::spawn(server.serve_connection(io));
            let (client, connection) = client.handshake(peer).await.expect("handshake");
            let connection = tokio::spawn(connection);
            let mut client = client.ready().await.expect("ready");
            let path = if unary {
                "http://localhost/test.Hold/Unary"
            } else {
                "http://localhost/test.Hold/Read"
            };
            let request = http::Request::post(path)
                .header("content-type", content_type)
                .header("te", "trailers")
                .header("grpc-timeout", "1S")
                .body(())
                .expect("request");
            let (response, mut send) = client.send_request(request, false).expect("open");
            send.send_data(bytes::Bytes::from_static(payload), true)
                .expect("empty request");
            // Keep the response alive through accounting. A local queue
            // rejection can end the call before any DATA reaches the peer.
            let _body = if matches!(trigger, NoBuffer) {
                None
            } else {
                let mut body = response.await.expect("headers").into_body();
                let data = body.data().await.expect("first reply").expect("DATA");
                if unary {
                    assert_eq!(data.len(), 1, "withhold all further credit");
                }
                Some(body)
            };
            let tx = if unary {
                None
            } else {
                Some(producers.recv().await.expect("live producer"))
            };

            match trigger {
                Reset(reason) => send.send_reset(reason),
                Expire => {
                    tokio::time::advance(Duration::from_secs(1)).await;
                    send.send_reset(h2::Reason::CANCEL);
                }
                Fail => {
                    tx.clone()
                        .expect("live producer")
                        .fail(Status::cancelled())
                        .await
                }
                BlockedUnary => send.send_reset(h2::Reason::CANCEL),
                NoBuffer => {}
            }
            if let Some(tx) = tx {
                tx.closed().await;
            }
            if let Some(reason) = expected {
                assert_eq!(events.recv().await, Some(Event::Cancel(reason)));
            }
            assert_eq!(events.recv().await, Some(Event::End(code)));
            assert!(events.try_recv().is_err());
            let terminal: Vec<_> = sink
                .records()
                .into_iter()
                .map(|record| record.entry.event)
                .filter(|event| matches!(event, EventType::Cancel | EventType::ServerTrailer))
                .collect();
            let expected_terminal = match trigger {
                NoBuffer => vec![],
                Reset(_) | BlockedUnary => vec![EventType::Cancel],
                Expire | Fail => vec![EventType::ServerTrailer],
            };
            assert_eq!(terminal, expected_terminal);
            server.abort();
            connection.abort();
        })
        .await
        .expect("stream must terminate");
    }
}
