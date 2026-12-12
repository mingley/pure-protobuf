//! Integration tests for low-cardinality lifecycle telemetry hooks.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use common::{Echo, name_of, reply, req};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::telemetry::{
    AttemptLabels, BoundedMetricObserver, CallLabels, CallRole, CancellationEvent,
    CancellationReason, DiagnosticConfig, LifecycleObserver, MAX_METRIC_RPCS, MAX_METRIC_TARGETS,
    MetadataMap, MetricAttemptClass, MetricEvent, MetricLabelPolicy, MetricSink,
    OTHER_METRIC_LABEL, ReconnectEvent, RejectionEvent, RejectionReason, TelemetryContext,
};
use pbrs_grpc::{Channel, Code, Metadata, Request, Response, Router, Server, Status};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;

/// Concrete recording event for asserting exact event counts and ordering.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RecordedEvent {
    CallStart {
        service: String,
        method: String,
        role: CallRole,
    },
    CallEnd {
        service: String,
        method: String,
        code: Code,
        role: CallRole,
    },
    AttemptStart {
        attempt: u32,
    },
    AttemptEnd {
        attempt: u32,
        code: Code,
    },
    ServerCallStart {
        service: String,
        method: String,
    },
    ServerCallEnd {
        service: String,
        method: String,
        code: Code,
    },
    QueueWait {
        role: CallRole,
    },
    BytesSent {
        role: CallRole,
        bytes: usize,
    },
    BytesReceived {
        role: CallRole,
        bytes: usize,
    },
    Reconnect {
        target: String,
        attempt: u32,
        status: Option<Code>,
    },
    Rejection {
        reason: RejectionReason,
        code: Code,
    },
    Cancellation {
        reason: CancellationReason,
    },
}

#[derive(Default, Clone)]
struct RecordingObserver {
    events: Arc<Mutex<Vec<RecordedEvent>>>,
}

#[derive(Default, Clone)]
struct RecordingMetricSink {
    events: Arc<Mutex<Vec<MetricEvent>>>,
}

impl RecordingMetricSink {
    fn events(&self) -> Vec<MetricEvent> {
        self.events.lock().expect("metric sink lock").clone()
    }
}

impl MetricSink for RecordingMetricSink {
    fn record(&self, event: MetricEvent) {
        self.events.lock().expect("metric sink lock").push(event);
    }
}

impl RecordingObserver {
    fn new() -> Self {
        Self::default()
    }

    fn events(&self) -> Vec<RecordedEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl LifecycleObserver for RecordingObserver {
    fn on_call_start(&self, call: &CallLabels<'_>) {
        self.events.lock().unwrap().push(RecordedEvent::CallStart {
            service: call.service().to_string(),
            method: call.method().to_string(),
            role: call.role(),
        });
    }

    fn on_call_end(&self, call: &CallLabels<'_>, status: &Status, _latency: Duration) {
        self.events.lock().unwrap().push(RecordedEvent::CallEnd {
            service: call.service().to_string(),
            method: call.method().to_string(),
            code: status.code(),
            role: call.role(),
        });
    }

    fn on_attempt_start(&self, attempt: &AttemptLabels<'_>) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::AttemptStart {
                attempt: attempt.attempt(),
            });
    }

    fn on_attempt_end(&self, attempt: &AttemptLabels<'_>, status: &Status, _latency: Duration) {
        self.events.lock().unwrap().push(RecordedEvent::AttemptEnd {
            attempt: attempt.attempt(),
            code: status.code(),
        });
    }

    fn on_server_call_start(&self, call: &CallLabels<'_>) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::ServerCallStart {
                service: call.service().to_string(),
                method: call.method().to_string(),
            });
    }

    fn on_server_call_end(&self, call: &CallLabels<'_>, status: &Status, _latency: Duration) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::ServerCallEnd {
                service: call.service().to_string(),
                method: call.method().to_string(),
                code: status.code(),
            });
    }

    fn on_queue_wait(&self, call: &CallLabels<'_>, _wait: Duration) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::QueueWait { role: call.role() });
    }

    fn on_server_queue_wait(&self, call: &CallLabels<'_>, _wait: Duration) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::QueueWait { role: call.role() });
    }

    fn on_bytes_sent(&self, call: &CallLabels<'_>, bytes: usize) {
        self.events.lock().unwrap().push(RecordedEvent::BytesSent {
            role: call.role(),
            bytes,
        });
    }

    fn on_bytes_received(&self, call: &CallLabels<'_>, bytes: usize) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::BytesReceived {
                role: call.role(),
                bytes,
            });
    }

    fn on_reconnect(&self, event: &ReconnectEvent<'_>) {
        self.events.lock().unwrap().push(RecordedEvent::Reconnect {
            target: event.target.to_string(),
            attempt: event.attempt,
            status: event.status,
        });
    }

    fn on_rejection(&self, event: &RejectionEvent<'_>) {
        self.events.lock().unwrap().push(RecordedEvent::Rejection {
            reason: event.reason,
            code: event.code,
        });
    }

    fn on_cancellation(&self, event: &CancellationEvent<'_>) {
        self.events
            .lock()
            .unwrap()
            .push(RecordedEvent::Cancellation {
                reason: event.reason,
            });
    }
}

struct EchoService;

impl Greeter for EchoService {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name().to_string();
        Ok(Response::new(reply(&name)))
    }
}

#[tokio::test]
async fn test_unary_success_exact_events_and_counts() {
    let client_observer = RecordingObserver::new();
    let server_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let srv_obs = server_observer.clone();
    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(EchoService))
            .observer(srv_obs)
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone());
    let client = GreeterClient::new(channel);

    let reply = client
        .say_hello(Request::new(req("telemetry")))
        .await
        .expect("say_hello");
    assert_eq!(name_of(reply.get_ref()), "telemetry");

    let client_events = client_observer.events();
    let server_events = server_observer.events();

    // Verify exact client event counts
    let call_starts = client_events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallStart { .. }))
        .count();
    let call_ends = client_events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallEnd { .. }))
        .count();
    let attempt_starts = client_events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptStart { .. }))
        .count();
    let attempt_ends = client_events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptEnd { .. }))
        .count();

    assert_eq!(call_starts, 1, "Expected exactly 1 call_start on client");
    assert_eq!(call_ends, 1, "Expected exactly 1 call_end on client");
    assert_eq!(
        attempt_starts, 1,
        "Expected exactly 1 attempt_start on client"
    );
    assert_eq!(attempt_ends, 1, "Expected exactly 1 attempt_end on client");

    // Verify client event order
    assert_eq!(
        client_events[0],
        RecordedEvent::CallStart {
            service: "helloworld.Greeter".to_string(),
            method: "SayHello".to_string(),
            role: CallRole::Client,
        }
    );
    assert_eq!(client_events[1], RecordedEvent::AttemptStart { attempt: 1 });
    assert!(matches!(
        client_events[2],
        RecordedEvent::QueueWait {
            role: CallRole::Client
        }
    ));
    assert!(
        matches!(client_events[3], RecordedEvent::BytesSent { role: CallRole::Client, bytes } if bytes > 0)
    );
    assert_eq!(
        client_events[client_events.len() - 2],
        RecordedEvent::AttemptEnd {
            attempt: 1,
            code: Code::Ok
        }
    );
    assert_eq!(
        client_events[client_events.len() - 1],
        RecordedEvent::CallEnd {
            service: "helloworld.Greeter".to_string(),
            method: "SayHello".to_string(),
            code: Code::Ok,
            role: CallRole::Client,
        }
    );

    // Verify server events
    let srv_starts = server_events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::ServerCallStart { .. }))
        .count();
    let srv_ends = server_events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::ServerCallEnd { .. }))
        .count();
    let server_waits = server_events
        .iter()
        .filter(|e| {
            matches!(
                e,
                RecordedEvent::QueueWait {
                    role: CallRole::Server
                }
            )
        })
        .count();
    assert_eq!(srv_starts, 1, "Expected exactly 1 server_call_start");
    assert_eq!(srv_ends, 1, "Expected exactly 1 server_call_end");
    assert_eq!(server_waits, 1, "Expected exactly 1 server queue wait");

    assert_eq!(
        server_events[0],
        RecordedEvent::QueueWait {
            role: CallRole::Server
        }
    );
    assert_eq!(
        server_events[1],
        RecordedEvent::ServerCallStart {
            service: "helloworld.Greeter".to_string(),
            method: "SayHello".to_string(),
        }
    );
    assert_eq!(
        server_events[server_events.len() - 1],
        RecordedEvent::ServerCallEnd {
            service: "helloworld.Greeter".to_string(),
            method: "SayHello".to_string(),
            code: Code::Ok,
        }
    );

    server_handle.abort();
}

#[tokio::test]
async fn test_failed_setup_client_interceptor_exact_events() {
    let client_observer = RecordingObserver::new();
    let metric_sink = RecordingMetricSink::default();
    let metric_policy = MetricLabelPolicy::new(&["/helloworld.Greeter/SayHello"], &[])
        .expect("reviewed metric label policy");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(EchoService))
            .serve_listener(listener)
            .await
            .ok();
    });

    fn reject_token(_call: &mut pbrs_grpc::Outgoing<'_>) -> Result<(), Status> {
        Err(Status::unauthenticated("missing token"))
    }

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone())
        .observer(BoundedMetricObserver::new(
            metric_policy,
            metric_sink.clone(),
        ))
        .intercept(reject_token);
    let client = GreeterClient::new(channel);

    let err = client
        .say_hello(Request::new(req("test")))
        .await
        .unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated);

    let events = client_observer.events();

    // Verify exact event counts on failed setup
    let call_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallStart { .. }))
        .count();
    let rejections = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::Rejection { .. }))
        .count();
    let call_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallEnd { .. }))
        .count();
    let attempt_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptStart { .. }))
        .count();
    let attempt_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptEnd { .. }))
        .count();

    assert_eq!(call_starts, 1);
    assert_eq!(rejections, 1);
    assert_eq!(call_ends, 1);
    assert_eq!(attempt_starts, 0, "No attempt should start on failed setup");
    assert_eq!(attempt_ends, 0, "No attempt should end on failed setup");

    assert_eq!(
        events[0],
        RecordedEvent::CallStart {
            service: "helloworld.Greeter".to_string(),
            method: "SayHello".to_string(),
            role: CallRole::Client,
        }
    );
    assert_eq!(
        events[1],
        RecordedEvent::Rejection {
            reason: RejectionReason::ClientInterceptor,
            code: Code::Unauthenticated,
        }
    );
    assert_eq!(
        events[2],
        RecordedEvent::CallEnd {
            service: "helloworld.Greeter".to_string(),
            method: "SayHello".to_string(),
            code: Code::Unauthenticated,
            role: CallRole::Client,
        }
    );
    let metric_events = metric_sink.events();
    assert_eq!(
        metric_events.len(),
        3,
        "failed setup must not emit an attempt"
    );
    assert!(matches!(
        metric_events.first(),
        Some(MetricEvent::CallStart { .. })
    ));
    assert!(matches!(
        metric_events.get(1),
        Some(MetricEvent::Rejection {
            reason: RejectionReason::ClientInterceptor,
            code: Code::Unauthenticated,
            ..
        })
    ));
    assert!(matches!(
        metric_events.last(),
        Some(MetricEvent::CallEnd {
            code: Code::Unauthenticated,
            ..
        })
    ));

    server_handle.abort();
}

#[tokio::test]
async fn test_transparent_retry_exact_event_counts_and_order() {
    let client_observer = RecordingObserver::new();
    let metric_sink = RecordingMetricSink::default();
    let metric_policy = MetricLabelPolicy::new(&["/helloworld.Greeter/SayHello"], &[])
        .expect("reviewed metric label policy");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let executions = Arc::new(AtomicUsize::new(0));
    let executions_clone = Arc::clone(&executions);

    struct CountingService(Arc<AtomicUsize>);
    impl Greeter for CountingService {
        async fn say_hello(
            &self,
            req: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            self.0.fetch_add(1, Ordering::SeqCst);
            let name = req.get_ref().name().to_string();
            Ok(Response::new(reply(&name)))
        }
    }

    let server_task = tokio::spawn(async move {
        // Connection 1: Sends REFUSED_STREAM before processing
        let (socket, _) = listener.accept().await.expect("accept conn 1");
        let mut conn = h2::server::handshake(socket).await.expect("handshake 1");
        if let Some(Ok((_req, respond))) = conn.accept().await {
            let mut send = respond;
            send.send_reset(h2::Reason::REFUSED_STREAM);
        }
        drop(tokio::spawn(async move {
            while let Some(Ok(_)) = conn.accept().await {}
        }));

        // Connection 2: Regular Greeter server answering OK
        let (socket2, _) = listener.accept().await.expect("accept conn 2");
        Server::new(GreeterServer::new(CountingService(executions_clone)))
            .serve_connection(socket2)
            .await
            .expect("serve conn 2");
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone())
        .observer(BoundedMetricObserver::new(
            metric_policy,
            metric_sink.clone(),
        ));
    let client = GreeterClient::new(channel);

    let reply = client
        .say_hello(Request::new(req("retry_test")))
        .await
        .expect("say_hello");
    assert_eq!(name_of(reply.get_ref()), "retry_test");
    assert_eq!(executions.load(Ordering::SeqCst), 1);

    drop(client);
    server_task.await.expect("server task");

    let events = client_observer.events();

    // Verify exact event counts during transparent retry:
    // Exactly 1 call start, exactly 2 attempt starts, exactly 2 attempt ends, exactly 1 call end!
    let call_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallStart { .. }))
        .count();
    let call_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallEnd { .. }))
        .count();
    let attempt_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptStart { .. }))
        .count();
    let attempt_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptEnd { .. }))
        .count();
    let reconnects = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::Reconnect { .. }))
        .count();

    assert_eq!(call_starts, 1, "Must not double count call_start on retry");
    assert_eq!(call_ends, 1, "Must not double count call_end on retry");
    assert_eq!(attempt_starts, 2, "Expected exactly 2 attempts");
    assert_eq!(attempt_ends, 2, "Expected exactly 2 attempt completions");
    assert!(reconnects >= 1, "Expected reconnect event for retry redial");

    // Verify ordering of attempts
    let attempt_1_start_idx = events
        .iter()
        .position(|e| *e == RecordedEvent::AttemptStart { attempt: 1 })
        .expect("attempt 1 start");
    let attempt_1_end_idx = events
        .iter()
        .position(|e| {
            *e == RecordedEvent::AttemptEnd {
                attempt: 1,
                code: Code::Unavailable,
            }
        })
        .expect("attempt 1 end");
    let attempt_2_start_idx = events
        .iter()
        .position(|e| *e == RecordedEvent::AttemptStart { attempt: 2 })
        .expect("attempt 2 start");
    let attempt_2_end_idx = events
        .iter()
        .position(|e| {
            *e == RecordedEvent::AttemptEnd {
                attempt: 2,
                code: Code::Ok,
            }
        })
        .expect("attempt 2 end");

    assert!(attempt_1_start_idx < attempt_1_end_idx);
    assert!(attempt_1_end_idx < attempt_2_start_idx);
    assert!(attempt_2_start_idx < attempt_2_end_idx);

    let metric_events = metric_sink.events();
    assert_eq!(
        metric_events
            .iter()
            .filter(|event| matches!(event, MetricEvent::CallStart { .. }))
            .count(),
        1
    );
    assert_eq!(
        metric_events
            .iter()
            .filter(|event| matches!(event, MetricEvent::CallEnd { code: Code::Ok, .. }))
            .count(),
        1
    );
    let position = |predicate: fn(&MetricEvent) -> bool| {
        metric_events
            .iter()
            .position(predicate)
            .expect("expected bounded metric event")
    };
    let first_start = position(|event| {
        matches!(
            event,
            MetricEvent::AttemptStart {
                class: MetricAttemptClass::Initial,
                ..
            }
        )
    });
    let first_end = position(|event| {
        matches!(
            event,
            MetricEvent::AttemptEnd {
                class: MetricAttemptClass::Initial,
                code: Code::Unavailable,
                ..
            }
        )
    });
    let retry_start = position(|event| {
        matches!(
            event,
            MetricEvent::AttemptStart {
                class: MetricAttemptClass::Retry,
                ..
            }
        )
    });
    let retry_end = position(|event| {
        matches!(
            event,
            MetricEvent::AttemptEnd {
                class: MetricAttemptClass::Retry,
                code: Code::Ok,
                ..
            }
        )
    });
    assert!(first_start < first_end && first_end < retry_start && retry_start < retry_end);
    assert!(metric_events.iter().any(|event| {
        matches!(
            event,
            MetricEvent::Reconnect {
                target: OTHER_METRIC_LABEL,
                ..
            }
        )
    }));
}

#[tokio::test]
async fn test_server_rejection_concurrency_limit() {
    let server_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());

    struct BlockingService {
        started: Arc<Notify>,
        release: Arc<Notify>,
    }

    impl Greeter for BlockingService {
        async fn say_hello(
            &self,
            _req: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            self.started.notify_one();
            self.release.notified().await;
            Ok(Response::new(reply("done")))
        }
    }

    let svc = BlockingService {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
    };

    let srv_obs = server_observer.clone();
    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(svc))
            .max_concurrent_rpcs(1)
            .observer(srv_obs)
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr).await.expect("connect");
    let client1 = GreeterClient::new(channel.clone());
    let client2 = GreeterClient::new(channel);

    let t1 = tokio::spawn(async move { client1.say_hello(Request::new(req("first"))).await });

    started.notified().await;

    // Second RPC arrives while first holds the only slot:
    let err2 = client2
        .say_hello(Request::new(req("second")))
        .await
        .unwrap_err();
    assert_eq!(err2.code(), Code::ResourceExhausted);

    release.notify_one();
    let res1 = t1.await.expect("t1").expect("say_hello 1");
    assert_eq!(name_of(res1.get_ref()), "done");

    let events = server_observer.events();
    let rejections: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            RecordedEvent::Rejection { reason, code } => Some((*reason, *code)),
            _ => None,
        })
        .collect();

    assert!(
        rejections.contains(&(RejectionReason::ConcurrencyLimit, Code::ResourceExhausted)),
        "Server observer must record ConcurrencyLimit rejection"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event,
                RecordedEvent::QueueWait {
                    role: CallRole::Server
                }
            ))
            .count(),
        1,
        "only the admitted RPC should emit a server queue-wait event"
    );

    server_handle.abort();
}

#[tokio::test]
async fn test_server_rejection_unimplemented() {
    let server_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let srv_obs = server_observer.clone();
    let server_handle = tokio::spawn(async move {
        Router::new()
            .add_service(GreeterServer::new(EchoService))
            .observer(srv_obs)
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr).await.expect("connect");
    // Call an unmounted service path
    let call = channel.unary::<HelloRequest, HelloReply>(
        "/unknown.Service/Method",
        Request::new(HelloRequest::new()),
    );
    let err = call.await.unwrap_err();
    assert_eq!(err.code(), Code::Unimplemented);

    let events = server_observer.events();
    let has_unimplemented_rejection = events.iter().any(|e| {
        matches!(
            e,
            RecordedEvent::Rejection {
                reason: RejectionReason::Unimplemented,
                code: Code::Unimplemented
            }
        )
    });
    assert!(
        has_unimplemented_rejection,
        "Must record Unimplemented rejection on router"
    );

    server_handle.abort();
}

#[tokio::test]
async fn test_caller_cancellation_lifecycle() {
    let client_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    struct SlowService;
    impl Greeter for SlowService {
        async fn say_hello(
            &self,
            _req: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(Response::new(reply("ok")))
        }
    }

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(SlowService))
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone());

    let call = channel.unary::<HelloRequest, HelloReply>(
        "/helloworld.Greeter/SayHello",
        Request::new(HelloRequest::new()),
    );
    let handle = call.handle();
    let call_task = tokio::spawn(call);

    tokio::time::sleep(Duration::from_millis(20)).await;
    handle.cancel();

    let err = call_task.await.expect("task").unwrap_err();
    assert_eq!(err.code(), Code::Cancelled);

    let events = client_observer.events();
    let has_cancellation = events.iter().any(|e| {
        matches!(
            e,
            RecordedEvent::Cancellation {
                reason: CancellationReason::CallerCancelled
            }
        )
    });
    assert!(has_cancellation, "Must record CallerCancelled");

    let call_ends: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            RecordedEvent::CallEnd { code, .. } => Some(*code),
            _ => None,
        })
        .collect();
    assert_eq!(call_ends, vec![Code::Cancelled]);

    server_handle.abort();
}

#[tokio::test]
async fn test_deadline_exceeded_lifecycle() {
    let client_observer = RecordingObserver::new();
    let server_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    struct SlowService;
    impl Greeter for SlowService {
        async fn say_hello(
            &self,
            _req: Request<HelloRequest>,
        ) -> Result<Response<HelloReply>, Status> {
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(Response::new(reply("ok")))
        }
    }

    let srv_obs = server_observer.clone();
    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(SlowService))
            .observer(srv_obs)
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone());
    let client = GreeterClient::new(channel);

    let mut req_msg = Request::new(req("timeout_test"));
    req_msg.set_timeout(Duration::from_millis(20));

    let err = client.say_hello(req_msg).await.unwrap_err();
    assert_eq!(err.code(), Code::DeadlineExceeded);

    tokio::time::sleep(Duration::from_millis(50)).await;

    let client_events = client_observer.events();
    let has_client_deadline = client_events.iter().any(|e| {
        matches!(
            e,
            RecordedEvent::Cancellation {
                reason: CancellationReason::DeadlineExceeded
            }
        )
    });
    assert!(
        has_client_deadline,
        "Client must record DeadlineExceeded cancellation"
    );

    let client_ends: Vec<_> = client_events
        .iter()
        .filter_map(|e| match e {
            RecordedEvent::CallEnd { code, .. } => Some(*code),
            _ => None,
        })
        .collect();
    assert_eq!(client_ends, vec![Code::DeadlineExceeded]);

    server_handle.abort();
}

#[tokio::test]
async fn test_observer_chaining() {
    let obs1 = RecordingObserver::new();
    let obs2 = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(EchoService))
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(obs1.clone())
        .observer(obs2.clone());
    let client = GreeterClient::new(channel);

    let reply = client
        .say_hello(Request::new(req("chaining")))
        .await
        .expect("say_hello");
    assert_eq!(name_of(reply.get_ref()), "chaining");

    let events1 = obs1.events();
    let events2 = obs2.events();

    assert!(!events1.is_empty(), "Observer 1 must receive events");
    assert!(!events2.is_empty(), "Observer 2 must receive events");
    assert_eq!(
        events1, events2,
        "Both chained observers must receive identical events"
    );

    server_handle.abort();
}

#[tokio::test]
async fn test_server_streaming_telemetry() {
    let client_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone());
    let client = GreeterClient::new(channel);

    let resp = client
        .server_hello(Request::new(req("alpha,beta,gamma")))
        .await
        .expect("server-stream");
    let mut inbound = resp.into_inner();
    let mut parts = Vec::new();
    while let Some(msg) = inbound.message().await.expect("msg") {
        parts.push(name_of(&msg));
    }
    assert_eq!(parts, ["alpha", "beta", "gamma"]);

    let events = client_observer.events();
    let call_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallStart { .. }))
        .count();
    let call_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallEnd { .. }))
        .count();
    let attempt_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptStart { .. }))
        .count();
    let attempt_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptEnd { .. }))
        .count();

    assert_eq!(call_starts, 1);
    assert_eq!(call_ends, 1);
    assert_eq!(attempt_starts, 1);
    assert_eq!(attempt_ends, 1);

    server_handle.abort();
}

fn assert_deadline_lifecycle(events: &[RecordedEvent], code: Code, local_timeout: bool) {
    let mut ends = Vec::new();
    let mut cancellations = Vec::new();
    for event in events {
        match event {
            RecordedEvent::AttemptEnd { code, .. } => ends.push(("attempt", *code)),
            RecordedEvent::CallEnd { code, .. } => ends.push(("call", *code)),
            RecordedEvent::Cancellation { reason } => cancellations.push(*reason),
            _ => {}
        }
    }
    assert_eq!(ends, [("attempt", code), ("call", code)]);
    // Both the attempt and the call guard report a locally fired deadline.
    let expected = if local_timeout { 2 } else { 0 };
    assert_eq!(
        cancellations,
        vec![CancellationReason::DeadlineExceeded; expected],
        "events={events:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn logging_a_peer_trailer_across_expiry_preserves_the_result() {
    use pbrs_grpc::binlog::{
        BinaryLogFilter, BinaryLogger, EventType, LogRecord, Payload, Sink, VecSink,
    };

    #[derive(Debug, Clone, Copy)]
    enum Rpc {
        Unary,
        ServerStream,
        ClientStream,
        Bidi,
    }

    #[derive(Debug, Clone, Copy)]
    enum Reply {
        Grpc(Code),
        Http503,
        Silent,
    }

    #[derive(Debug)]
    struct TrailerSink {
        captured: VecSink,
        delayed: bool,
    }

    impl Sink for TrailerSink {
        fn emit(&self, record: &LogRecord) {
            self.captured.emit(record);
            if self.delayed && record.entry.event == EventType::ServerTrailer {
                // The synchronous callback runs after the client has the peer status.
                // Advance the paused clock before returning, without a wall-clock race.
                let mut advance = std::pin::pin!(tokio::time::advance(Duration::from_secs(6)));
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                let _advanced = advance.as_mut().poll(&mut cx);
            }
        }
    }

    async fn check(rpc: Rpc, reply: Reply, delayed: bool) {
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move {
            let mut conn = h2::server::handshake(server_io).await.unwrap();
            let (_request, mut respond) = conn.accept().await.unwrap().unwrap();
            let head = http::Response::builder()
                .header("content-type", "application/grpc")
                .header("x-terminal", "peer");
            let response = match reply {
                Reply::Grpc(code) => Some(
                    head.header("grpc-status", code as u32)
                        .header("grpc-message", "peer"),
                ),
                Reply::Http503 => Some(head.status(503)),
                Reply::Silent => None,
            };
            if let Some(head) = response {
                respond.send_response(head.body(()).unwrap(), true).unwrap();
            }
            while conn.accept().await.is_some() {}
        });

        let observer = RecordingObserver::new();
        let sink = Arc::new(TrailerSink {
            captured: VecSink::new(),
            delayed,
        });
        let channel = Channel::from_io(client_io, "localhost")
            .await
            .unwrap()
            .observer(observer.clone())
            .binary_logger(BinaryLogger::new(
                BinaryLogFilter::parse("*").unwrap(),
                sink.clone(),
            ));
        let client = GreeterClient::new(channel);
        let timeout = Duration::from_secs(5);
        let mut single = Request::new(req("hello"));
        single.set_timeout(timeout);
        let mut upload = Request::new(());
        upload.set_timeout(timeout);
        let start = tokio::time::Instant::now();
        let status = match rpc {
            Rpc::Unary => client.say_hello(single).await.unwrap_err(),
            Rpc::ServerStream => client.server_hello(single).await.unwrap_err(),
            Rpc::ClientStream => {
                let (tx, call) = client.client_hello(upload);
                tx.send(req("hello")).await.unwrap();
                tx.close();
                call.await.unwrap_err()
            }
            Rpc::Bidi => {
                let (tx, call) = client.stream_hello(upload);
                tx.send(req("hello")).await.unwrap();
                tx.close();
                call.await.unwrap_err()
            }
        };
        server.abort();
        let (code, message) = match reply {
            Reply::Grpc(code) => (code, "peer"),
            Reply::Http503 => (Code::Unavailable, "http 503 Service Unavailable"),
            Reply::Silent => (Code::DeadlineExceeded, "deadline exceeded"),
        };
        let timer = matches!(reply, Reply::Silent);
        assert_eq!(start.elapsed() >= timeout, timer || delayed);
        assert_eq!(status.code(), code, "{rpc:?} {reply:?} delayed={delayed}");
        assert_eq!(status.message(), message);
        assert_eq!(
            status.metadata().get("x-terminal"),
            (!timer).then_some("peer")
        );

        assert_deadline_lifecycle(&observer.events(), code, timer);
        let records = sink.captured.records();
        let trailers: Vec<_> = records
            .iter()
            .filter_map(|r| match &r.entry.payload {
                Some(Payload::Trailer(t)) => Some(t.status_code),
                _ => None,
            })
            .collect();
        if timer {
            assert!(trailers.is_empty());
        } else {
            assert_eq!(trailers, [code as u32]);
            assert!(!records.iter().any(|r| r.entry.event == EventType::Cancel));
        }
    }

    for rpc in [Rpc::Unary, Rpc::ServerStream, Rpc::ClientStream, Rpc::Bidi] {
        for reply in [
            Reply::Grpc(Code::Cancelled),
            Reply::Grpc(Code::Unavailable),
            Reply::Grpc(Code::PermissionDenied),
            Reply::Grpc(Code::DeadlineExceeded),
            Reply::Http503,
        ] {
            check(rpc, reply, false).await;
            check(rpc, reply, true).await;
        }
        check(rpc, Reply::Silent, false).await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UploadDeadline {
    Peer,
    AfterHeaders,
    Sender,
    Timer,
}

async fn check_upload_deadline(bidi: bool, source: UploadDeadline) {
    use pbrs_grpc::binlog::{BinaryLogFilter, BinaryLogger, EventType, Payload, VecSink};

    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let server = tokio::spawn(async move {
        let mut conn = h2::server::handshake(server_io).await.unwrap();
        if let Some(Ok((_request, mut respond))) = conn.accept().await {
            // Keep the stream open for the sender and timer controls. Only
            // the peer case supplies an actual grpc-status on the wire.
            let head = http::Response::builder().header("content-type", "application/grpc");
            if source == UploadDeadline::Peer {
                let trailers = head
                    .header("grpc-status", "4")
                    .header("grpc-message", "deadline exceeded")
                    .body(())
                    .unwrap();
                respond.send_response(trailers, true).unwrap();
            } else if source == UploadDeadline::AfterHeaders {
                let mut stream = respond
                    .send_response(head.body(()).unwrap(), false)
                    .unwrap();
                let mut trailers = http::HeaderMap::new();
                trailers.insert("grpc-status", "4".parse().unwrap());
                trailers.insert("grpc-message", "deadline exceeded".parse().unwrap());
                stream.send_trailers(trailers).unwrap();
            }
            while conn.accept().await.is_some() {}
        }
    });

    let observer = RecordingObserver::new();
    let sink = Arc::new(VecSink::new());
    let channel = Channel::from_io(client_io, "localhost")
        .await
        .unwrap()
        .observer(observer.clone())
        .binary_logger(BinaryLogger::new(
            BinaryLogFilter::parse("*").unwrap(),
            sink.clone(),
        ));
    let client = GreeterClient::new(channel);
    let mut request = Request::new(());
    if source != UploadDeadline::Peer {
        request.set_timeout(Duration::from_secs(5));
    }
    let send = |tx: pbrs_grpc::StreamSender<HelloRequest>| async move {
        tx.send(req("hello")).await.unwrap();
        if source == UploadDeadline::Sender {
            tx.fail(Status::deadline_exceeded()).await;
        } else {
            tx.close();
        }
    };
    let committed_stream = bidi && source == UploadDeadline::AfterHeaders;
    let result = async {
        if bidi {
            let (tx, call) = client.stream_hello(request);
            send(tx).await;
            if committed_stream {
                call.await
                    .unwrap()
                    .into_inner()
                    .message()
                    .await
                    .unwrap_err()
            } else {
                call.await.unwrap_err()
            }
        } else {
            let (tx, call) = client.client_hello(request);
            send(tx).await;
            call.await.unwrap_err()
        }
    };
    let status = tokio::time::timeout(Duration::from_secs(10), result)
        .await
        .unwrap();
    server.abort();
    assert_eq!(status.code(), Code::DeadlineExceeded);
    assert_eq!(status.message(), "deadline exceeded");
    // Once bidi headers arrive, the call returns a stream. Its reader
    // surfaces the terminal error after the call and attempt have ended.
    let code = if committed_stream {
        Code::Ok
    } else {
        Code::DeadlineExceeded
    };
    assert_deadline_lifecycle(&observer.events(), code, source == UploadDeadline::Timer);
    if matches!(source, UploadDeadline::Peer | UploadDeadline::AfterHeaders) {
        let records = sink.records();
        assert!(!records.iter().any(|r| r.entry.event == EventType::Cancel));
        let trailers: Vec<_> = records
            .iter()
            .filter_map(|r| match &r.entry.payload {
                Some(Payload::Trailer(t)) => Some(t.status_code),
                _ => None,
            })
            .collect();
        assert_eq!(trailers, [4]);
    }
}

#[tokio::test(start_paused = true)]
async fn upload_deadline_from_peer_trailers() {
    for bidi in [false, true] {
        check_upload_deadline(bidi, UploadDeadline::Peer).await;
    }
}

#[tokio::test(start_paused = true)]
async fn upload_deadline_after_peer_headers() {
    for bidi in [false, true] {
        check_upload_deadline(bidi, UploadDeadline::AfterHeaders).await;
    }
}

#[tokio::test(start_paused = true)]
async fn upload_deadline_from_sender() {
    for bidi in [false, true] {
        check_upload_deadline(bidi, UploadDeadline::Sender).await;
    }
}

#[tokio::test(start_paused = true)]
async fn upload_deadline_from_timer() {
    for bidi in [false, true] {
        check_upload_deadline(bidi, UploadDeadline::Timer).await;
    }
}

#[tokio::test]
async fn test_client_streaming_telemetry() {
    let client_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone());
    let client = GreeterClient::new(channel);

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("hello")).await.expect("send 1");
    tx.send(req("world")).await.expect("send 2");
    tx.close();
    let resp = call.await.expect("client-stream");
    assert_eq!(name_of(&resp.into_inner()), "hello,world");

    let events = client_observer.events();
    let call_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallStart { .. }))
        .count();
    let call_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallEnd { .. }))
        .count();
    let attempt_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptStart { .. }))
        .count();
    let attempt_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::AttemptEnd { .. }))
        .count();

    assert_eq!(call_starts, 1);
    assert_eq!(call_ends, 1);
    assert_eq!(attempt_starts, 1);
    assert_eq!(attempt_ends, 1);

    server_handle.abort();
}

#[tokio::test]
async fn test_bidi_streaming_telemetry() {
    let client_observer = RecordingObserver::new();

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(listener)
            .await
            .ok();
    });

    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(client_observer.clone());
    let client = GreeterClient::new(channel);

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ping")).await.expect("send");
    tx.close();
    let resp = call.await.expect("bidi");
    let mut inbound = resp.into_inner();
    let first = inbound
        .message()
        .await
        .expect("msg")
        .expect("at least one bidi reply");
    assert_eq!(name_of(&first), "ping");

    let events = client_observer.events();
    let call_starts = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallStart { .. }))
        .count();
    let call_ends = events
        .iter()
        .filter(|e| matches!(e, RecordedEvent::CallEnd { .. }))
        .count();

    assert_eq!(call_starts, 1);
    assert_eq!(call_ends, 1);

    server_handle.abort();
}

#[tokio::test]
async fn test_disabled_instrumentation_preserves_behavior() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");

    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(Echo))
            .serve_listener(listener)
            .await
            .ok();
    });

    // The default channel has no observer or telemetry label copies.
    let channel = Channel::connect(addr).await.expect("connect");
    let client = GreeterClient::new(channel);

    let reply = client
        .say_hello(Request::new(req("disabled_test")))
        .await
        .expect("say_hello");
    assert_eq!(name_of(reply.get_ref()), "disabled_test");

    server_handle.abort();
}

#[test]
fn test_bounded_labels_safety() {
    // Raw identity remains available to observers; only policy output is safe as metric labels.
    let labels = CallLabels::new(
        "/helloworld.Greeter/SayHello",
        Some("127.0.0.1:50051"),
        CallRole::Client,
    );
    assert_eq!(labels.service(), "helloworld.Greeter");
    assert_eq!(labels.method(), "SayHello");
    assert_eq!(labels.path(), "/helloworld.Greeter/SayHello");
    assert_eq!(labels.authority(), Some("127.0.0.1:50051"));
    assert_eq!(labels.role(), CallRole::Client);

    let owned = labels.to_owned();
    assert_eq!(owned.as_borrowed(), labels);

    let attempt = AttemptLabels::new(labels, 1);
    assert_eq!(attempt.attempt(), 1);
    assert_eq!(attempt.service(), "helloworld.Greeter");
    assert_eq!(attempt.method(), "SayHello");
}

#[test]
fn test_metric_label_policy_bounds_peer_identity_and_reconnect_targets() {
    let policy = MetricLabelPolicy::new(
        &[
            "/helloworld.Greeter/SayHello",
            "/helloworld.Greeter/ServerHello",
        ],
        &["api.internal:443"],
    )
    .expect("static metric label policy");
    let known = CallLabels::new(
        "/helloworld.Greeter/SayHello",
        Some("credential@attacker.example"),
        CallRole::Server,
    );
    assert_eq!(policy.call(&known).rpc(), "/helloworld.Greeter/SayHello");
    assert_eq!(policy.call(&known).role(), CallRole::Server);
    assert!(!format!("{:?}", policy.call(&known)).contains("credential"));

    let mut observed = HashSet::new();
    for index in 0..1024 {
        let path = format!("/peer.Service/Method{index}");
        let authority = format!("secret-{index}@attacker.example");
        let raw = CallLabels::new(&path, Some(&authority), CallRole::Server);
        observed.insert(policy.call(&raw));
        let reconnect = ReconnectEvent {
            target: &authority,
            attempt: index,
            duration: Duration::ZERO,
            status: None,
        };
        assert_eq!(policy.reconnect_target(&reconnect), OTHER_METRIC_LABEL);
    }
    assert_eq!(observed.len(), 1);
    assert_eq!(
        observed.iter().next().expect("fallback").rpc(),
        OTHER_METRIC_LABEL
    );
    let reconnect = ReconnectEvent {
        target: "api.internal:443",
        attempt: 1,
        duration: Duration::ZERO,
        status: None,
    };
    assert_eq!(policy.reconnect_target(&reconnect), "api.internal:443");

    static TOO_MANY_RPCS: [&str; MAX_METRIC_RPCS + 1] =
        ["/helloworld.Greeter/SayHello"; MAX_METRIC_RPCS + 1];
    static TOO_MANY_TARGETS: [&str; MAX_METRIC_TARGETS + 1] =
        ["api.internal:443"; MAX_METRIC_TARGETS + 1];
    let too_many_rpcs =
        MetricLabelPolicy::new(&TOO_MANY_RPCS, &[]).expect_err("too many RPC labels must fail");
    assert_eq!(too_many_rpcs.code(), Code::InvalidArgument);
    assert!(too_many_rpcs.message().contains("RPC paths"));
    let too_many_targets = MetricLabelPolicy::new(&[], &TOO_MANY_TARGETS)
        .expect_err("too many reconnect labels must fail");
    assert_eq!(too_many_targets.code(), Code::InvalidArgument);
    assert!(too_many_targets.message().contains("reconnect targets"));
    for result in [
        MetricLabelPolicy::new(&["/missing-method"], &[]),
        MetricLabelPolicy::new(
            &[
                "/helloworld.Greeter/SayHello",
                "/helloworld.Greeter/SayHello",
            ],
            &[],
        ),
    ] {
        assert_eq!(
            result.expect_err("invalid metric policy must fail").code(),
            Code::InvalidArgument
        );
    }
}

#[test]
fn test_bounded_metric_observer_forwards_only_typed_events() {
    let sink = RecordingMetricSink::default();
    let policy = MetricLabelPolicy::new(&["/helloworld.Greeter/SayHello"], &[])
        .expect("reviewed metric label policy");
    let observer = BoundedMetricObserver::new(policy, sink.clone());
    let raw = CallLabels::new(
        "/peer.Service/credential123",
        Some("Bearer credential123"),
        CallRole::Server,
    );
    let fallback = policy.call(&raw);
    let denied = Status::unauthenticated("Bearer credential123");
    observer.on_server_queue_wait(&raw, Duration::from_millis(1));
    observer.on_server_call_start(&raw);
    observer.on_bytes_received(&raw, 8);
    observer.on_rejection(&RejectionEvent {
        call: raw,
        reason: RejectionReason::ServerInterceptor,
        code: denied.code(),
    });
    observer.on_server_call_end(&raw, &denied, Duration::from_millis(2));
    observer.on_cancellation(&CancellationEvent {
        call: raw,
        reason: CancellationReason::CallerCancelled,
    });

    let client = CallLabels::new(
        "/helloworld.Greeter/SayHello",
        Some("Bearer credential123"),
        CallRole::Client,
    );
    let registered = policy.call(&client);
    observer.on_call_start(&client);
    observer.on_attempt_start(&AttemptLabels::new(client, 1));
    observer.on_queue_wait(&client, Duration::from_millis(3));
    observer.on_bytes_sent(&client, 16);
    observer.on_attempt_end(
        &AttemptLabels::new(client, 42),
        &Status::unavailable("credential123"),
        Duration::from_millis(4),
    );
    observer.on_call_end(&client, &denied, Duration::from_millis(5));
    observer.on_reconnect(&ReconnectEvent {
        target: "Bearer credential123",
        attempt: 0,
        duration: Duration::from_millis(6),
        status: Some(Code::Unavailable),
    });

    let events = sink.events();
    assert_eq!(
        events,
        vec![
            MetricEvent::ServerQueueWait {
                call: fallback,
                wait: Duration::from_millis(1),
            },
            MetricEvent::ServerCallStart { call: fallback },
            MetricEvent::BytesReceived {
                call: fallback,
                bytes: 8,
            },
            MetricEvent::Rejection {
                call: fallback,
                reason: RejectionReason::ServerInterceptor,
                code: Code::Unauthenticated,
            },
            MetricEvent::ServerCallEnd {
                call: fallback,
                code: Code::Unauthenticated,
                latency: Duration::from_millis(2),
            },
            MetricEvent::Cancellation {
                call: fallback,
                reason: CancellationReason::CallerCancelled,
            },
            MetricEvent::CallStart { call: registered },
            MetricEvent::AttemptStart {
                call: registered,
                class: MetricAttemptClass::Initial,
            },
            MetricEvent::ClientQueueWait {
                call: registered,
                wait: Duration::from_millis(3),
            },
            MetricEvent::BytesSent {
                call: registered,
                bytes: 16,
            },
            MetricEvent::AttemptEnd {
                call: registered,
                class: MetricAttemptClass::Retry,
                code: Code::Unavailable,
                latency: Duration::from_millis(4),
            },
            MetricEvent::CallEnd {
                call: registered,
                code: Code::Unauthenticated,
                latency: Duration::from_millis(5),
            },
            MetricEvent::Reconnect {
                target: OTHER_METRIC_LABEL,
                class: MetricAttemptClass::Invalid,
                status: Some(Code::Unavailable),
                duration: Duration::from_millis(6),
            },
        ]
    );
    let rendered = format!("{events:?}");
    assert!(!rendered.contains("credential123"), "{rendered}");
    assert!(!rendered.contains("peer.Service"), "{rendered}");

    let mut metadata = Metadata::new();
    metadata
        .insert("authorization", "Bearer credential123")
        .expect("test credential header");
    observer.on_telemetry_context(&TelemetryContext::new(raw).with_metadata(&metadata));
    assert_eq!(
        sink.events(),
        events,
        "raw diagnostic context reached the metric sink"
    );
}

#[tokio::test]
async fn test_bounded_metric_observer_receives_real_unary_lifecycle() {
    let client_sink = RecordingMetricSink::default();
    let server_sink = RecordingMetricSink::default();
    let policy = MetricLabelPolicy::new(&["/helloworld.Greeter/SayHello"], &[])
        .expect("reviewed metric label policy");

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let sink = server_sink.clone();
    let server_handle = tokio::spawn(async move {
        Server::new(GreeterServer::new(EchoService))
            .observer(BoundedMetricObserver::new(policy, sink))
            .serve_listener(listener)
            .await
            .ok();
    });
    let channel = Channel::connect(addr)
        .await
        .expect("connect")
        .observer(BoundedMetricObserver::new(policy, client_sink.clone()));
    let response = GreeterClient::new(channel)
        .say_hello(Request::new(req("metric")))
        .await
        .expect("bounded metric unary");
    assert_eq!(name_of(response.get_ref()), "metric");

    let client = client_sink.events();
    assert!(
        matches!(client.first(), Some(MetricEvent::CallStart { call })
        if call.rpc() == "/helloworld.Greeter/SayHello" && call.role() == CallRole::Client)
    );
    assert_eq!(
        client
            .iter()
            .filter(|event| matches!(
                event,
                MetricEvent::AttemptStart {
                    class: MetricAttemptClass::Initial,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(matches!(
        client.last(),
        Some(MetricEvent::CallEnd { code: Code::Ok, .. })
    ));

    let server = server_sink.events();
    assert!(
        matches!(server.first(), Some(MetricEvent::ServerQueueWait { call, .. })
        if call.rpc() == "/helloworld.Greeter/SayHello" && call.role() == CallRole::Server)
    );
    assert!(matches!(
        server.get(1),
        Some(MetricEvent::ServerCallStart { .. })
    ));
    assert!(matches!(
        server.last(),
        Some(MetricEvent::ServerCallEnd { code: Code::Ok, .. })
    ));
    assert_eq!(
        server
            .iter()
            .filter(|event| matches!(event, MetricEvent::ServerQueueWait { .. }))
            .count(),
        1
    );
    server_handle.abort();
}

#[test]
fn test_metadata_map_default_debug_redacts_credentials_and_binary() {
    let mut md = MetadataMap::new();

    // Standard credential headers
    md.insert("authorization", "Bearer top-secret-jwt-token-value")
        .expect("insert auth");
    md.insert("cookie", "session_id=super_sensitive_cookie_val")
        .expect("insert cookie");
    md.insert("set-cookie", "refresh_token=sensitive_refresh")
        .expect("insert set-cookie");
    md.insert("proxy-authorization", "Basic dXNlcjpwYXNz")
        .expect("insert proxy-auth");
    md.insert("user-agent", "tenant-private-agent/1.0")
        .expect("insert user-agent");

    // Binary metadata headers
    md.insert_bin("x-trace-bin", [0xde, 0xad, 0xbe, 0xef])
        .expect("insert bin");
    md.insert_bin("credential-bin", [0x01, 0x02, 0x03])
        .expect("insert bin");

    // Custom sensitive headers (substring matches)
    md.insert("x-api-key", "secret-api-key-999")
        .expect("insert api-key");
    md.insert("session-token", "tok-xyz-888")
        .expect("insert token");
    md.insert("my-secret-header", "classified-data")
        .expect("insert secret");
    md.insert("user-password", "p@ssw0rd123")
        .expect("insert password");
    md.insert("custom-auth-hdr", "custom-auth-val")
        .expect("insert auth");

    // Explicitly marked custom sensitive header
    md.insert("x-tenant-private-id", "tenant-private-42")
        .expect("insert tenant");
    md.mark_sensitive("x-tenant-private-id");

    // Peer-supplied values under apparently safe names are untrusted too.
    md.insert("x-request-id", "req-safe-uuid-12345")
        .expect("insert req-id");
    md.insert(
        "traceparent",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
    )
    .expect("insert traceparent");

    let formatted = format!("{md:?}");

    // Credential values must NEVER appear in the formatted output
    assert!(
        !formatted.contains("top-secret-jwt-token-value"),
        "leaked authorization token: {formatted}"
    );
    assert!(
        !formatted.contains("super_sensitive_cookie_val"),
        "leaked cookie: {formatted}"
    );
    assert!(
        !formatted.contains("sensitive_refresh"),
        "leaked set-cookie: {formatted}"
    );
    assert!(
        !formatted.contains("dXNlcjpwYXNz"),
        "leaked proxy-authorization: {formatted}"
    );
    assert!(
        !formatted.contains("tenant-private-agent/1.0"),
        "leaked user-agent: {formatted}"
    );
    assert!(
        !formatted.contains("secret-api-key-999"),
        "leaked api-key: {formatted}"
    );
    assert!(
        !formatted.contains("tok-xyz-888"),
        "leaked session-token: {formatted}"
    );
    assert!(
        !formatted.contains("classified-data"),
        "leaked secret: {formatted}"
    );
    assert!(
        !formatted.contains("p@ssw0rd123"),
        "leaked password: {formatted}"
    );
    assert!(
        !formatted.contains("custom-auth-val"),
        "leaked custom auth: {formatted}"
    );
    assert!(
        !formatted.contains("tenant-private-42"),
        "leaked marked sensitive: {formatted}"
    );

    // Redacted placeholders MUST appear for each sensitive entry
    assert!(
        formatted.contains("\"authorization\": \"[REDACTED]\""),
        "missing authorization redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"cookie\": \"[REDACTED]\""),
        "missing cookie redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"set-cookie\": \"[REDACTED]\""),
        "missing set-cookie redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"proxy-authorization\": \"[REDACTED]\""),
        "missing proxy-authorization redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"user-agent\": \"[REDACTED]\""),
        "missing user-agent redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"x-trace-bin\": \"[REDACTED]\""),
        "missing binary metadata redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"credential-bin\": \"[REDACTED]\""),
        "missing binary metadata redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"x-api-key\": \"[REDACTED]\""),
        "missing api-key redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"session-token\": \"[REDACTED]\""),
        "missing token redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"my-secret-header\": \"[REDACTED]\""),
        "missing secret redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"user-password\": \"[REDACTED]\""),
        "missing password redaction: {formatted}"
    );
    assert!(
        formatted.contains("\"x-tenant-private-id\": \"[REDACTED]\""),
        "missing marked sensitive redaction: {formatted}"
    );

    // Keys stay observable, but a peer can put secrets under any header name.
    assert!(
        formatted.contains("\"x-request-id\": \"[REDACTED]\""),
        "peer request ID must be masked: {formatted}"
    );
    assert!(
        formatted.contains("\"traceparent\": \"[REDACTED]\""),
        "peer trace context must be masked: {formatted}"
    );
    assert!(!formatted.contains("req-safe-uuid-12345"));
    assert!(!formatted.contains("4bf92f3577b34da6a3ce929d0e0e4736"));

    // Underlying values must remain intact for application logic
    assert_eq!(
        md.get("authorization"),
        Some("Bearer top-secret-jwt-token-value")
    );
    assert_eq!(
        md.get("cookie"),
        Some("session_id=super_sensitive_cookie_val")
    );
    assert_eq!(md.get("user-agent"), Some("tenant-private-agent/1.0"));
    assert_eq!(md.get("x-request-id"), Some("req-safe-uuid-12345"));
    assert_eq!(
        md.get_bin("x-trace-bin").as_deref(),
        Some(&[0xde, 0xad, 0xbe, 0xef][..])
    );
}

#[test]
fn unclassified_metadata_values_are_masked_without_explicit_consent() {
    let mut metadata = MetadataMap::new();
    metadata
        .insert(
            "x-correlation-context",
            "private-value-without-sensitive-key",
        )
        .expect("insert opaque peer metadata");
    metadata
        .insert("x-request-id", "untrusted-client-supplied-id")
        .expect("insert peer request id");

    for shown in [
        format!("{metadata:?}"),
        format!("{:?}", metadata.safe_debug(&DiagnosticConfig::new())),
        format!(
            "{:?}",
            metadata.safe_debug(&DiagnosticConfig::new().with_consent(true))
        ),
        format!(
            "{:?}",
            metadata.safe_debug(
                &DiagnosticConfig::new()
                    .with_consent(true)
                    .with_sensitive_headers(true)
            )
        ),
    ] {
        assert!(
            shown.contains("\"x-correlation-context\": \"[REDACTED]\""),
            "opaque metadata leaked: {shown}"
        );
        assert!(
            shown.contains("\"x-request-id\": \"[REDACTED]\""),
            "untrusted request ID leaked: {shown}"
        );
        assert!(!shown.contains("private-value-without-sensitive-key"));
        assert!(!shown.contains("untrusted-client-supplied-id"));
    }
    assert_eq!(
        metadata.get("x-correlation-context"),
        Some("private-value-without-sensitive-key")
    );

    metadata
        .insert("authorization", "auth-secret")
        .expect("insert known sensitive header");
    let opted_in = DiagnosticConfig::new()
        .with_consent(true)
        .with_metadata_values(true)
        .with_max_value_length(8);
    let shown = format!("{:?}", metadata.safe_debug(&opted_in));
    assert!(shown.contains("\"x-correlation-context\": \"private-... [TRUNCATED]\""));
    assert!(shown.contains("\"x-request-id\": \"untruste... [TRUNCATED]\""));
    assert!(shown.contains("\"authorization\": \"[REDACTED]\""));
    assert!(!shown.contains("private-value-without-sensitive-key"));
    assert!(!shown.contains("auth-secret"));
}

#[test]
fn test_request_and_response_default_debug_redaction() {
    // Test Request
    let mut req = Request::new("sensitive-request-payload-xyz");
    req.metadata_mut()
        .insert("authorization", "Bearer super-secret-req-token")
        .expect("insert");
    req.metadata_mut()
        .insert("cookie", "session=req-secret")
        .expect("insert");
    req.metadata_mut()
        .insert("x-request-id", "req-123")
        .expect("insert");

    let formatted_req = format!("{req:?}");

    // Payload and credentials must be redacted by default
    assert!(
        !formatted_req.contains("sensitive-request-payload-xyz"),
        "payload leaked in default Request Debug: {formatted_req}"
    );
    assert!(
        !formatted_req.contains("super-secret-req-token"),
        "authorization leaked in Request Debug: {formatted_req}"
    );
    assert!(
        formatted_req.contains("message: \"[REDACTED]\""),
        "expected redacted payload in Request Debug: {formatted_req}"
    );
    assert!(
        formatted_req.contains("\"authorization\": \"[REDACTED]\""),
        "expected redacted authorization in Request Debug: {formatted_req}"
    );
    assert!(
        formatted_req.contains("\"x-request-id\": \"[REDACTED]\""),
        "untrusted request ID leaked in Request Debug: {formatted_req}"
    );

    // Explicit consent/permission unlocks diagnostic payload
    req.allow_diagnostic_payload(true);
    let allowed_req = format!("{req:?}");
    assert!(
        allowed_req.contains("sensitive-request-payload-xyz"),
        "payload should appear with diagnostic consent: {allowed_req}"
    );
    // Even when payload is allowed, sensitive headers remain redacted!
    assert!(
        allowed_req.contains("\"authorization\": \"[REDACTED]\""),
        "authorization must remain redacted: {allowed_req}"
    );
    assert!(allowed_req.contains("\"x-request-id\": \"[REDACTED]\""));
    assert_eq!(req.metadata().get("x-request-id"), Some("req-123"));

    // Test Response
    let mut resp = Response::new("sensitive-response-payload-abc");
    resp.metadata_mut()
        .insert("set-cookie", "token=sensitive-cookie")
        .expect("insert");
    resp.trailers_mut()
        .insert("x-trace-bin", "deadbeef")
        .expect_err("must end in -bin");
    resp.trailers_mut()
        .insert_bin("x-trace-bin", [0xde, 0xad])
        .expect("insert bin");

    let formatted_resp = format!("{resp:?}");
    assert!(
        !formatted_resp.contains("sensitive-response-payload-abc"),
        "payload leaked in default Response Debug: {formatted_resp}"
    );
    assert!(
        !formatted_resp.contains("sensitive-cookie"),
        "set-cookie leaked in Response Debug: {formatted_resp}"
    );
    assert!(
        formatted_resp.contains("message: \"[REDACTED]\""),
        "expected redacted payload in Response Debug: {formatted_resp}"
    );
    assert!(
        formatted_resp.contains("\"set-cookie\": \"[REDACTED]\""),
        "expected redacted set-cookie in Response Debug: {formatted_resp}"
    );
    assert!(
        formatted_resp.contains("\"x-trace-bin\": \"[REDACTED]\""),
        "expected redacted binary trailer in Response Debug: {formatted_resp}"
    );

    resp.allow_diagnostic_payload(true);
    let allowed_resp = format!("{resp:?}");
    assert!(
        allowed_resp.contains("sensitive-response-payload-abc"),
        "response payload should appear with diagnostic consent: {allowed_resp}"
    );
    assert!(
        allowed_resp.contains("\"set-cookie\": \"[REDACTED]\""),
        "set-cookie must remain redacted: {allowed_resp}"
    );
}

#[test]
fn test_diagnostic_config_consent_and_cardinality_limits() {
    // 1. Without consent, options are inactive
    let no_consent_config = DiagnosticConfig::new()
        .with_payload(true)
        .with_metadata_values(true)
        .with_sensitive_headers(true)
        .with_binary_metadata(true)
        .with_raw_identity(true)
        .with_status_message(true);
    assert!(!no_consent_config.has_consent());
    assert!(!no_consent_config.is_payload_allowed());
    assert!(!no_consent_config.are_metadata_values_allowed());
    assert!(!no_consent_config.are_sensitive_headers_allowed());
    assert!(!no_consent_config.is_binary_metadata_allowed());
    assert!(!no_consent_config.is_raw_identity_allowed());
    assert!(!no_consent_config.is_status_message_allowed());

    // 2. With explicit consent, options become active
    let consent_config = DiagnosticConfig::new()
        .with_consent(true)
        .with_payload(true)
        .with_metadata_values(true)
        .with_sensitive_headers(true)
        .with_binary_metadata(true)
        .with_raw_identity(true)
        .with_status_message(true);
    assert!(consent_config.has_consent());
    assert!(consent_config.is_payload_allowed());
    assert!(consent_config.are_metadata_values_allowed());
    assert!(consent_config.are_sensitive_headers_allowed());
    assert!(consent_config.is_binary_metadata_allowed());
    assert!(consent_config.is_raw_identity_allowed());
    assert!(consent_config.is_status_message_allowed());

    // 3. Cardinality limits on metadata entries
    let mut md = Metadata::new();
    for i in 0..20 {
        md.insert(format!("x-header-{i}"), format!("val-{i}"))
            .expect("insert");
    }

    let limited_config = DiagnosticConfig::new().with_max_metadata_entries(5);

    let formatted_limited = format!("{:?}", md.safe_debug(&limited_config));
    assert!(
        formatted_limited.contains("[TRUNCATED: cardinality limit exceeded]"),
        "expected truncation marker: {formatted_limited}"
    );

    // 4. Value length limits
    let mut md_long = Metadata::new();
    let long_val = "A".repeat(500);
    md_long.insert("x-long-header", &long_val).expect("insert");

    let len_limited_config = DiagnosticConfig::new()
        .with_consent(true)
        .with_metadata_values(true)
        .with_max_value_length(20);

    let formatted_len = format!("{:?}", md_long.safe_debug(&len_limited_config));
    assert!(
        formatted_len.contains("[TRUNCATED]"),
        "expected value truncation: {formatted_len}"
    );
    assert!(
        !formatted_len.contains(&long_val),
        "full 500-char value should not appear: {formatted_len}"
    );

    // 5. Custom sensitive header registered in DiagnosticConfig
    let mut md_custom = Metadata::new();
    md_custom
        .insert("x-custom-tenant-uuid", "uuid-secret-999")
        .expect("insert");

    let custom_sensitive_config =
        DiagnosticConfig::new().with_sensitive_header("x-custom-tenant-uuid");

    let formatted_custom = format!("{:?}", md_custom.safe_debug(&custom_sensitive_config));
    assert!(
        !formatted_custom.contains("uuid-secret-999"),
        "custom sensitive header value leaked: {formatted_custom}"
    );
    assert!(
        formatted_custom.contains("\"x-custom-tenant-uuid\": \"[REDACTED]\""),
        "custom sensitive header should be redacted: {formatted_custom}"
    );
    let unclassified_only = format!(
        "{:?}",
        md_custom.safe_debug(
            &custom_sensitive_config
                .clone()
                .with_consent(true)
                .with_metadata_values(true)
        )
    );
    assert!(unclassified_only.contains("\"x-custom-tenant-uuid\": \"[REDACTED]\""));
    assert!(!unclassified_only.contains("uuid-secret-999"));
    md_custom
        .insert("user-agent", "tenant-private-agent/1.0")
        .expect("insert user-agent");
    let no_consent = DiagnosticConfig::new().with_sensitive_headers(true);
    assert!(
        format!("{:?}", md_custom.safe_debug(&no_consent))
            .contains("\"user-agent\": \"[REDACTED]\"")
    );
    let consented = DiagnosticConfig::new()
        .with_consent(true)
        .with_sensitive_headers(true)
        .with_max_value_length(6);
    let shown = format!("{:?}", md_custom.safe_debug(&consented));
    assert!(shown.contains("\"user-agent\": \"tenant... [TRUNCATED]\""));
    assert!(!shown.contains("tenant-private-agent/1.0"));
}

#[test]
fn test_status_error_paths_remain_observable() {
    // Accessors and Display retain the original error detail.
    let status_unauth = Status::unauthenticated("missing token");
    assert_eq!(status_unauth.code(), Code::Unauthenticated);
    assert_eq!(status_unauth.message(), "missing token");
    let display_unauth = format!("{status_unauth}");
    assert!(
        display_unauth.contains("UNAUTHENTICATED"),
        "status code must be observable in Display: {display_unauth}"
    );
    assert!(
        display_unauth.contains("missing token"),
        "status message must be observable in Display: {display_unauth}"
    );

    let status_invalid = Status::invalid_argument("malformed parameter foo");
    let debug_invalid = format!("{status_invalid:?}");
    assert!(
        debug_invalid.contains("InvalidArgument"),
        "error code must be observable in Debug: {debug_invalid}"
    );
    assert!(
        debug_invalid.contains("message: \"[REDACTED]\""),
        "peer message must be redacted in Debug: {debug_invalid}"
    );
    assert!(!debug_invalid.contains("malformed parameter foo"));

    // Attaching metadata with credentials to a Status still redacts the credentials in Debug
    let mut status_with_md = Status::permission_denied("access denied");
    status_with_md
        .metadata_mut()
        .insert("authorization", "Bearer leaking-token-attempt")
        .expect("insert");
    status_with_md
        .metadata_mut()
        .insert("x-request-id", "req-err-456")
        .expect("insert");

    let debug_status_md = format!("{status_with_md:?}");
    assert!(
        debug_status_md.contains("PermissionDenied"),
        "code must be observable: {debug_status_md}"
    );
    assert!(
        debug_status_md.contains("message: \"[REDACTED]\""),
        "message must be redacted: {debug_status_md}"
    );
    assert!(!debug_status_md.contains("access denied"));
    assert!(
        !debug_status_md.contains("leaking-token-attempt"),
        "sensitive header leaked in Status Debug: {debug_status_md}"
    );
    assert!(
        debug_status_md.contains("\"authorization\": \"[REDACTED]\""),
        "expected redacted header in Status Debug: {debug_status_md}"
    );
    assert!(
        debug_status_md.contains("\"x-request-id\": \"[REDACTED]\""),
        "peer request ID must be masked in Status Debug: {debug_status_md}"
    );
    assert_eq!(
        status_with_md.metadata().get("x-request-id"),
        Some("req-err-456")
    );
}

fn status_with_sensitive_diagnostics() -> Status {
    let mut status = Status::with_details(
        Code::PermissionDenied,
        "éééé private peer message",
        b"\xffprivate-detail-marker".to_vec(),
    )
    .with_cause(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "source-private-marker",
    ));
    status
        .metadata_mut()
        .insert("authorization", "Bearer token-private-789")
        .expect("authorization");
    status
        .metadata_mut()
        .insert("cookie", "session-private-456")
        .expect("cookie");
    status
        .metadata_mut()
        .insert_bin("x-proof-bin", b"binary-metadata-private")
        .expect("binary metadata");
    status
        .metadata_mut()
        .insert("x-custom", "custom-private-abc")
        .expect("custom metadata");
    status.metadata_mut().mark_sensitive("x-custom");
    status
        .metadata_mut()
        .insert("x-request-id", "req-safe-456")
        .expect("request id");
    status
}

#[test]
fn test_status_debug_masks_message_binary_details_and_source() {
    let status = status_with_sensitive_diagnostics();
    assert_eq!(status.code(), Code::PermissionDenied);
    assert_eq!(status.message(), "éééé private peer message");
    assert_eq!(status.details(), b"\xffprivate-detail-marker");
    assert_eq!(
        std::error::Error::source(&status)
            .expect("source")
            .to_string(),
        "source-private-marker"
    );
    assert_eq!(
        status.to_string(),
        "PERMISSION_DENIED: éééé private peer message"
    );
    assert_eq!(status.metadata().get("x-request-id"), Some("req-safe-456"));
    assert!(status.metadata().contains("authorization"));
    assert_eq!(
        status.metadata().get_bin("x-proof-bin"),
        Some(b"binary-metadata-private".to_vec())
    );

    let shown = format!("{status:?}");
    for expected in [
        "code: PermissionDenied",
        "message: \"[REDACTED]\"",
        "source: Some(\"[REDACTED]\")",
        "\"authorization\": \"[REDACTED]\"",
        "\"cookie\": \"[REDACTED]\"",
        "\"x-proof-bin\": \"[REDACTED]\"",
        "\"x-custom\": \"[REDACTED]\"",
        "\"x-request-id\": \"[REDACTED]\"",
    ] {
        assert!(shown.contains(expected), "{shown}");
    }
    assert!(
        shown.contains(&format!("details_len: {}", status.details().len())),
        "{shown}"
    );
    for secret in [
        status.message(),
        "private-detail-marker",
        "source-private-marker",
        "session-private-456",
        "binary-metadata-private",
        "custom-private-abc",
    ] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn test_status_diagnostic_debug_needs_independent_bounded_consent() {
    let status = status_with_sensitive_diagnostics();
    for config in [
        DiagnosticConfig::new().with_status_message(true),
        DiagnosticConfig::new().with_consent(true),
        DiagnosticConfig::new()
            .with_consent(true)
            .with_raw_identity(true)
            .with_payload(true)
            .with_sensitive_headers(true)
            .with_binary_metadata(true),
    ] {
        let shown = format!("{:?}", status.diagnostic_debug(&config));
        assert!(shown.contains("message: \"[REDACTED]\""), "{shown}");
        assert!(!shown.contains(status.message()), "{shown}");
    }

    let config = DiagnosticConfig::new()
        .with_consent(true)
        .with_status_message(true)
        .with_raw_identity(true)
        .with_sensitive_headers(true)
        .with_binary_metadata(true)
        .with_max_value_length(7);
    let shown = format!("{:?}", status.diagnostic_debug(&config));
    assert!(shown.contains("message: \"ééé... [TRUNCATED]\""), "{shown}");
    assert!(shown.contains("code: PermissionDenied"), "{shown}");
    assert!(shown.contains("source: Some(\"[REDACTED]\")"), "{shown}");
    assert!(
        shown.contains("\"authorization\": \"[REDACTED]\""),
        "{shown}"
    );
    assert!(shown.contains("\"x-proof-bin\": \"[REDACTED]\""), "{shown}");
    assert!(
        shown.contains("\"x-request-id\": \"[REDACTED]\""),
        "{shown}"
    );
    for secret in [
        status.message(),
        "private-detail-marker",
        "source-private-marker",
        "binary-metadata-private",
    ] {
        assert!(!shown.contains(secret), "{shown}");
    }

    let one_byte = config.clone().with_max_value_length(1);
    assert!(
        format!("{:?}", status.diagnostic_debug(&one_byte))
            .contains("message: \"... [TRUNCATED]\"")
    );
    let full = config.with_max_value_length(status.message().len());
    assert!(format!("{:?}", status.diagnostic_debug(&full)).contains(status.message()));
    assert!(!format!("{status:?}").contains(status.message()));
}

#[test]
fn test_telemetry_context_safe_debug_and_observability() {
    let mut req = Request::new(req("test-user"));
    req.metadata_mut()
        .insert("authorization", "Bearer obs-secret-token")
        .expect("insert");
    req.metadata_mut()
        .insert("cookie", "sess=obs-cookie")
        .expect("insert");
    req.metadata_mut()
        .insert("x-request-id", "req-obs-789")
        .expect("insert");

    let ctx = req.telemetry_context();
    let status = Status::not_found("user not found");
    let ctx_with_status = ctx.with_status(&status);

    assert_eq!(ctx_with_status.status_code(), Some(Code::NotFound));

    let formatted_ctx = format!("{ctx_with_status:?}");

    // The bounded status code remains observable without exposing untrusted text.
    assert!(
        formatted_ctx.contains("status_code: NotFound"),
        "status code must be observable in TelemetryContext: {formatted_ctx}"
    );
    assert!(
        formatted_ctx.contains("status_message: \"[REDACTED]\""),
        "status message must be redacted without consent: {formatted_ctx}"
    );
    assert!(!formatted_ctx.contains("user not found"));

    // Safety: credentials are redacted
    assert!(
        !formatted_ctx.contains("obs-secret-token"),
        "authorization leaked in TelemetryContext: {formatted_ctx}"
    );
    assert!(
        !formatted_ctx.contains("sess=obs-cookie"),
        "cookie leaked in TelemetryContext: {formatted_ctx}"
    );
    assert!(
        formatted_ctx.contains("\"authorization\": \"[REDACTED]\""),
        "expected redacted authorization in TelemetryContext: {formatted_ctx}"
    );
    assert!(
        formatted_ctx.contains("\"cookie\": \"[REDACTED]\""),
        "expected redacted cookie in TelemetryContext: {formatted_ctx}"
    );
    assert!(
        formatted_ctx.contains("\"x-request-id\": \"[REDACTED]\""),
        "peer request ID should be masked in TelemetryContext: {formatted_ctx}"
    );

    // Direct construction using TelemetryContext::new
    let direct_labels = CallLabels::new(
        "/helloworld.Greeter/SayHello",
        Some("localhost:50051"),
        CallRole::Client,
    );
    let direct_ctx = TelemetryContext::new(direct_labels)
        .with_metadata(req.metadata())
        .with_status(&status);
    let direct_formatted = format!("{direct_ctx:?}");
    assert!(direct_formatted.contains("service: \"[REDACTED]\""));
    assert!(!direct_formatted.contains("helloworld.Greeter"));
    assert!(direct_formatted.contains("status_code: NotFound"));
    assert!(direct_formatted.contains("\"authorization\": \"[REDACTED]\""));
    assert!(!direct_formatted.contains("obs-secret-token"));

    let consented = TelemetryContext::new(direct_labels)
        .with_metadata(req.metadata())
        .with_status(&status)
        .with_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_raw_identity(true)
                .with_status_message(true),
        );
    let consented_debug = format!("{consented:?}");
    assert!(consented_debug.contains("service: \"helloworld.Greeter\""));
    assert!(consented_debug.contains("status_message: \"user not found\""));
    assert!(consented_debug.contains("\"authorization\": \"[REDACTED]\""));
    assert!(consented_debug.contains("\"x-request-id\": \"[REDACTED]\""));

    let consented_values = TelemetryContext::new(direct_labels)
        .with_metadata(req.metadata())
        .with_status(&status)
        .with_config(
            DiagnosticConfig::new()
                .with_consent(true)
                .with_metadata_values(true)
                .with_max_value_length(6),
        );
    let bounded = format!("{consented_values:?}");
    assert!(
        bounded.contains("\"x-request-id\": \"req-ob... [TRUNCATED]\""),
        "{bounded}"
    );
    assert!(
        bounded.contains("\"authorization\": \"[REDACTED]\""),
        "{bounded}"
    );
    assert!(
        bounded.contains("status_message: \"[REDACTED]\""),
        "{bounded}"
    );
}

#[test]
fn test_telemetry_context_masks_peer_identity_and_status_text_by_default() {
    let path = "/tenant-secret.Service/SensitiveMethod";
    let authority = "credential@example.invalid";
    let status = Status::permission_denied("credential leaked by peer");
    let call = CallLabels::new(path, Some(authority), CallRole::Server);
    let debug = format!("{:?}", TelemetryContext::new(call).with_status(&status));
    for secret in [path, authority, status.message()] {
        assert!(
            !debug.contains(secret),
            "untrusted identity leaked: {debug}"
        );
    }
    assert!(debug.contains("status_code: PermissionDenied"));
    assert!(debug.contains("status_message: \"[REDACTED]\""));

    let config = DiagnosticConfig::new()
        .with_consent(true)
        .with_raw_identity(true)
        .with_status_message(true)
        .with_max_value_length(7);
    let consented = format!(
        "{:?}",
        TelemetryContext::new(call)
            .with_status(&Status::permission_denied("éééé credential"))
            .with_config(config)
    );
    assert!(consented.contains("[TRUNCATED]"));
    assert!(!consented.contains(authority));
    assert!(!consented.contains("credential"));
}
