//! RX-10b. Wake requests at the generated service and client future boundaries.
//! Run in isolation: the noise corpus and library counters are process-wide.

use super::{Interop, VerifyLoadCompression, native_prost_gen, payload, prost_gen};
use pbrs_grpc::{Rpc, Service};
use serde_json::{Value, json};
use std::future::poll_fn;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};
use std::task::{Context, Wake, Waker};
use std::time::Duration;

const WARMUP: usize = 8;
const CALLS: usize = 16;
const BYTES: usize = 1024;
const REPLIES: usize = 4;
const SEED: u64 = 7;

/// Forward both wake forms. Multiple callbacks may schedule just one poll.
struct Relay {
    parent: Waker,
    callbacks: Arc<AtomicUsize>,
}

impl Wake for Relay {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.callbacks.fetch_add(1, Relaxed);
        self.parent.wake_by_ref();
    }
}

#[derive(Default)]
struct Site {
    completed: AtomicUsize,
    pending: AtomicUsize,
    callbacks: AtomicUsize,
    relay: bool,
}

impl Site {
    // Each site has one future per call. Calls are strictly sequential.
    async fn watch<F: Future>(&self, future: F) -> F::Output {
        if self.completed.load(Relaxed) < WARMUP {
            let value = future.await;
            self.completed.fetch_add(1, Relaxed);
            return value;
        }
        let mut future = std::pin::pin!(future);
        // Only charge callbacks up to readiness. A retained waker must still
        // forward later callbacks without charging the next RPC or phase.
        let callbacks = self.relay.then(|| Arc::new(AtomicUsize::new(0)));
        let mut saved: Option<(Waker, Waker)> = None;
        poll_fn(|cx| {
            let poll = if let Some(counter) = &callbacks {
                // Preserve will_wake across polls until the parent changes.
                if saved
                    .as_ref()
                    .is_none_or(|(parent, _)| !parent.will_wake(cx.waker()))
                {
                    let parent = cx.waker().clone();
                    let relay = Waker::from(Arc::new(Relay {
                        parent: parent.clone(),
                        callbacks: counter.clone(),
                    }));
                    saved = Some((parent, relay));
                }
                let (_, waker) = saved.as_ref().unwrap();
                future.as_mut().poll(&mut Context::from_waker(waker))
            } else {
                future.as_mut().poll(cx)
            };
            if poll.is_pending() {
                self.pending.fetch_add(1, Relaxed);
            } else {
                if let Some(counter) = &callbacks {
                    self.callbacks.fetch_add(counter.load(Relaxed), Relaxed);
                }
                self.completed.fetch_add(1, Relaxed);
            }
            poll
        })
        .await
    }

    fn report(&self, paced: bool) -> Value {
        assert_eq!(self.completed.load(Relaxed), WARMUP + CALLS);
        let callbacks = self.relay.then(|| self.callbacks.load(Relaxed));
        let pending = self.pending.load(Relaxed);
        if paced {
            assert!(pending > 0, "paced control never waited");
            assert_ne!(callbacks, Some(0), "paced control missed wake callbacks");
        }
        json!({"pending": pending, "callbacks": callbacks})
    }
}

struct WatchedServer {
    service: native_prost_gen::TestServiceServer<Interop>,
    site: Arc<Site>,
}

impl Service for WatchedServer {
    const NAME: &'static str = native_prost_gen::TestServiceServer::<Interop>::NAME;
    const ALIASES: &'static [&'static str] =
        native_prost_gen::TestServiceServer::<Interop>::ALIASES;

    fn call(&self, rpc: Rpc) -> impl Future<Output = ()> + Send {
        self.site.watch(self.service.call_boxed(rpc))
    }
}

async fn drive(
    native: bool,
    gap_ms: u64,
    depth: usize,
    service: Arc<Site>,
    headers: Arc<Site>,
    body: Arc<Site>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (io, _) = listener.accept().await.unwrap();
        io.set_nodelay(true).unwrap();
        let inner = Interop {
            reply_gap: Duration::from_millis(gap_ms),
            response_channel_depth: Some(depth),
        };
        pbrs_grpc::Server::new(WatchedServer {
            service: native_prost_gen::TestServiceServer::new(inner),
            site: service,
        })
        .into_router()
        .config(crate::native_server_config(
            crate::NativeWindowMode::Default,
            crate::DEFAULT_SMALL_WINDOW_SIZE,
            false,
            None,
        ))
        .serve_connection(io)
        .await
        .unwrap();
    });

    let mut template = crate::stream_prost_req(REPLIES as i32, BYTES as i32);
    template.payload = Some(prost_gen::Payload {
        body: payload::request_body(BYTES),
        ..Default::default()
    });
    // Keep the same checks for both generated stream types. The body scope
    // includes the read to EOF, where the final gRPC status is checked.
    macro_rules! check {
        ($call:expr) => {{
            let mut inbound = headers
                .watch($call)
                .await
                .unwrap()
                .verify_load_compression(false)
                .unwrap()
                .into_inner();
            body.watch(async {
                for _ in 0..REPLIES {
                    let msg = inbound.message().await.unwrap().expect("missing reply");
                    assert_eq!(crate::prost_payload_len(&msg.payload), BYTES);
                    crate::validate_prost_response(&msg.payload).unwrap();
                }
                assert!(inbound.message().await.unwrap().is_none());
            })
            .await;
        }};
    }

    if native {
        let channel = crate::load_native_channel(
            addr,
            crate::NativeChannelOptions {
                tls_ca: None,
                tls_server_name: None,
                max_message_size: None,
                connections: 1,
                window_mode: crate::NativeWindowMode::Default,
                small_window_size: crate::DEFAULT_SMALL_WINDOW_SIZE,
                small_window_override: false,
            },
        )
        .await
        .unwrap();
        let client = native_prost_gen::TestServiceClient::new(channel);
        for _ in 0..WARMUP + CALLS {
            check!(
                client
                    .clone()
                    .streaming_output_call(pbrs_grpc::Request::new(template.clone()))
            );
        }
    } else {
        let channel = crate::load_tonic_channel(addr, 1, None, None)
            .await
            .unwrap();
        let client = crate::prost_load_client(channel, None);
        for _ in 0..WARMUP + CALLS {
            check!(
                client
                    .clone()
                    .streaming_output_call(tonic::Request::new(template.clone()))
            );
        }
    }
    server.await.unwrap();
}

fn cell(native: bool, gap_ms: u64, depth: usize, relay: bool) -> Value {
    let site = || {
        Arc::new(Site {
            relay,
            ..Default::default()
        })
    };
    let service = site();
    let headers = site();
    let body = site();
    pbrs_grpc::reset_scheduler_counts();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(8),
            tokio::spawn(drive(
                native,
                gap_ms,
                depth,
                service.clone(),
                headers.clone(),
                body.clone(),
            )),
        )
        .await
        .expect("bounded connection, calls and shutdown")
        .unwrap();
    });
    let handle = runtime.handle().clone();
    drop(runtime);
    assert_eq!(handle.metrics().num_alive_tasks(), 0);
    let spawns = pbrs_grpc::scheduler_counts();
    assert_eq!(spawns.client_connection_driver, u64::from(native));
    let paced = gap_ms > 0;
    json!({
        "client": if native { "native" } else { "tonic" },
        "gap_ms": gap_ms, "depth": depth, "relay": relay,
        "server_call": service.report(paced),
        "client_start": headers.report(paced),
        "client_body": body.report(paced)
    })
}

#[test]
fn four_replies() {
    const CHILD: &str = "PBRS_FOUR_REPLIES_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "native_prost::wakes::four_replies",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("FOUR_REPLY_WAKES "),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        print!("{stdout}");
        return;
    }
    payload::configure(payload::Pattern::Noise, SEED, BYTES, BYTES).unwrap();
    let mut rows = Vec::new();
    for (gap_ms, depth) in [(0, 8), (0, 1), (10, 8)] {
        for native in [true, false] {
            for relay in [false, true] {
                rows.push(cell(native, gap_ms, depth, relay));
            }
        }
    }
    println!(
        "FOUR_REPLY_WAKES {}",
        json!({"warmup": WARMUP, "calls": CALLS, "bytes": BYTES, "replies": REPLIES, "seed": SEED, "rows": rows})
    );
}

#[test]
fn forwarding_tracks_the_current_parent_and_stops_counting_at_completion() {
    #[derive(Default)]
    struct Parent(AtomicUsize);
    impl Wake for Parent {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Relaxed);
        }
    }

    let first = Arc::new(Parent::default());
    let second = Arc::new(Parent::default());
    let a = Waker::from(first.clone());
    let b = Waker::from(second.clone());
    let site = Site {
        relay: true,
        ..Default::default()
    };
    site.completed.store(WARMUP, Relaxed);
    let mut phase = 0;
    let mut saved: Option<Waker> = None;
    let observed = poll_fn(|cx| {
        phase += 1;
        match phase {
            1 => {
                saved = Some(cx.waker().clone());
                cx.waker().wake_by_ref();
            }
            2 => {
                let previous = saved.replace(cx.waker().clone()).unwrap();
                assert!(previous.will_wake(cx.waker()));
                previous.wake();
            }
            _ => {
                assert!(!saved.as_ref().unwrap().will_wake(cx.waker()));
                cx.waker().wake_by_ref();
                return std::task::Poll::Ready(cx.waker().clone());
            }
        }
        std::task::Poll::Pending
    });
    let mut future = std::pin::pin!(site.watch(observed));
    for _ in 0..2 {
        assert!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(&a))
                .is_pending()
        );
    }
    let std::task::Poll::Ready(late) = future.as_mut().poll(&mut Context::from_waker(&b)) else {
        panic!("third poll should finish");
    };
    late.wake();
    assert_eq!(first.0.load(Relaxed), 2);
    assert_eq!(second.0.load(Relaxed), 2);
    assert_eq!(site.pending.load(Relaxed), 2);
    assert_eq!(site.callbacks.load(Relaxed), 3);
}
