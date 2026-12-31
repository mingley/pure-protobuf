//! OpenTelemetry tracing tests (GF-02, A72): W3C propagation
//! inject/extract against spec vectors, end-to-end parent/child spans,
//! all four call shapes, error-path span completion, and the
//! safe-by-default attribute policy (no metadata or payloads).
//!
//! The in-memory tracer implements the API-crate traits directly, so
//! these tests need no SDK trace dependency.

#![cfg(feature = "otel")]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::too_many_lines,
    unreachable_pub,
    reason = "integration tests"
)]

mod common;

use common::{ServerGuard, name_of, req};
use opentelemetry::propagation::TextMapPropagator;
use opentelemetry::trace::{
    Span, SpanContext, SpanId, SpanKind, Status as SpanStatus, TraceContextExt, TraceFlags,
    TraceId, TraceState, Tracer, TracerProvider,
};
use opentelemetry::{Context, InstrumentationScope, KeyValue, Value};
use pbrs_grpc::hello::{Greeter, GreeterClient, GreeterServer, HelloReply, HelloRequest};
use pbrs_grpc::otel::trace::{ClientSpans, ClientTracing, ServerTracing, W3CPropagator, attr};
use pbrs_grpc::{Metadata, Request, Response, Router, Status, Streaming};
use std::borrow::Cow;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;
use tokio::net::TcpListener;

// ---------------------------------------------------------------------------
// In-memory tracer (API traits only).
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct FinishedSpan {
    name: String,
    kind: SpanKind,
    context: SpanContext,
    parent: SpanContext,
    attributes: Vec<KeyValue>,
    status: SpanStatus,
}

#[derive(Debug, Default)]
struct MemState {
    spans: Mutex<Vec<FinishedSpan>>,
    next_id: AtomicU64,
}

#[derive(Clone, Debug, Default)]
struct MemProvider {
    state: Arc<MemState>,
}

#[derive(Clone, Debug)]
struct MemTracer {
    state: Arc<MemState>,
}

#[derive(Debug)]
struct MemSpan {
    state: Arc<MemState>,
    name: String,
    kind: SpanKind,
    context: SpanContext,
    parent: SpanContext,
    attributes: Vec<KeyValue>,
    status: SpanStatus,
    recording: bool,
}

impl MemProvider {
    fn finished(&self) -> Vec<FinishedSpan> {
        self.state.spans.lock().expect("spans").clone()
    }
}

impl TracerProvider for MemProvider {
    type Tracer = MemTracer;

    fn tracer_with_scope(&self, _scope: InstrumentationScope) -> Self::Tracer {
        MemTracer {
            state: self.state.clone(),
        }
    }
}

impl Tracer for MemTracer {
    type Span = MemSpan;

    fn build_with_context(
        &self,
        builder: opentelemetry::trace::SpanBuilder,
        parent: &Context,
    ) -> Self::Span {
        let parent_cx = parent.span().span_context().clone();
        // Deterministic ids: tests assert exact parenting, not randomness.
        let trace_id = if parent_cx.is_valid() {
            parent_cx.trace_id()
        } else {
            TraceId::from(u128::from(
                self.state.next_id.fetch_add(1, Ordering::SeqCst) + 1,
            ))
        };
        let span_id = SpanId::from(self.state.next_id.fetch_add(1, Ordering::SeqCst) + 1);
        MemSpan {
            state: self.state.clone(),
            name: builder.name.into_owned(),
            kind: builder.span_kind.unwrap_or(SpanKind::Internal),
            context: SpanContext::new(
                trace_id,
                span_id,
                TraceFlags::SAMPLED,
                false,
                TraceState::NONE,
            ),
            parent: parent_cx,
            attributes: builder.attributes.unwrap_or_default(),
            status: SpanStatus::Unset,
            recording: true,
        }
    }
}

impl Span for MemSpan {
    fn span_context(&self) -> &SpanContext {
        &self.context
    }

    fn is_recording(&self) -> bool {
        self.recording
    }

    fn set_attribute(&mut self, attribute: KeyValue) {
        self.attributes.push(attribute);
    }

    fn set_status(&mut self, status: SpanStatus) {
        self.status = status;
    }

    fn update_name<T>(&mut self, new_name: T)
    where
        T: Into<Cow<'static, str>>,
    {
        self.name = new_name.into().into_owned();
    }

    fn add_event_with_timestamp<T>(
        &mut self,
        _name: T,
        _timestamp: SystemTime,
        _attributes: Vec<KeyValue>,
    ) where
        T: Into<Cow<'static, str>>,
    {
    }

    fn add_link(&mut self, _span_context: SpanContext, _attributes: Vec<KeyValue>) {}

    fn end_with_timestamp(&mut self, _timestamp: SystemTime) {
        if !self.recording {
            return;
        }
        self.recording = false;
        self.state.spans.lock().expect("spans").push(FinishedSpan {
            name: self.name.clone(),
            kind: self.kind.clone(),
            context: self.context.clone(),
            parent: self.parent.clone(),
            attributes: self.attributes.clone(),
            status: self.status.clone(),
        });
    }
}

// ---------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------

/// Echo service where unary `boom` fails (error-path spans).
struct TraceEcho;

fn reply(text: &str) -> HelloReply {
    let mut r = HelloReply::new();
    r.set_message(text);
    r
}

impl Greeter for TraceEcho {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        let name = request.get_ref().name().to_str().unwrap_or("").to_owned();
        if name == "boom" {
            return Err(Status::invalid_argument("boom"));
        }
        Ok(Response::new(reply(&name)))
    }

    async fn client_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<HelloReply>, Status> {
        let mut inbound = request.into_inner();
        let mut names = Vec::new();
        while let Some(msg) = inbound.message().await? {
            names.push(msg.name().to_str().unwrap_or("").to_owned());
        }
        Ok(Response::new(reply(&names.join(","))))
    }

    async fn server_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let name = request.get_ref().name().to_str().unwrap_or("").to_owned();
        let (tx, stream) = Streaming::channel(8);
        drop(tokio::spawn(async move {
            for part in name.split(',') {
                if tx.send(reply(part)).await.is_err() {
                    break;
                }
            }
        }));
        Ok(Response::new(stream))
    }

    async fn stream_hello(
        &self,
        request: Request<Streaming<HelloRequest>>,
    ) -> Result<Response<Streaming<HelloReply>>, Status> {
        let mut inbound = request.into_inner();
        let (tx, stream) = Streaming::channel(8);
        drop(tokio::spawn(async move {
            while let Ok(Some(msg)) = inbound.message().await {
                let name = msg.name().to_str().unwrap_or("").to_owned();
                if tx.send(reply(&name)).await.is_err() {
                    break;
                }
            }
        }));
        Ok(Response::new(stream))
    }
}

async fn serve(provider: &MemProvider) -> (SocketAddr, ServerGuard) {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let tracing = ServerTracing::new(provider.tracer("test-server"));
    let handle = tokio::spawn(async move {
        Router::new()
            .add_service(GreeterServer::new(TraceEcho))
            .intercept(tracing)
            .serve_listener(listener)
            .await
            .ok();
    });
    (addr, ServerGuard(handle))
}

fn str_attr(span: &FinishedSpan, key: &str) -> Option<String> {
    span.attributes.iter().find_map(|kv| {
        if kv.key.as_str() == key {
            match &kv.value {
                Value::String(value) => Some(value.to_string()),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn i64_attr(span: &FinishedSpan, key: &str) -> Option<i64> {
    span.attributes.iter().find_map(|kv| {
        if kv.key.as_str() == key {
            match &kv.value {
                Value::I64(value) => Some(*value),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn metadata_with(pairs: &[(&str, &str)]) -> Metadata {
    let mut md = Metadata::new();
    for (key, value) in pairs {
        md.set(key, value).expect("set");
    }
    md
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

/// End to end: ambient client span injects, server span parents under it.
#[tokio::test]
async fn trace_parenting_end_to_end() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;

    let channel = pbrs_grpc::Channel::connect_lazy(addr)
        .expect("lazy")
        .intercept(ClientTracing::new());
    let client = GreeterClient::new(channel);

    let tracer = provider.tracer("test-client");
    let client_span = tracer.start("client-work");
    let client_cx = client_span.span_context().clone();
    assert!(client_cx.is_valid());
    // The attach and the first poll share one thread with no await
    // between them, so injection sees this context.
    let ambient = Context::current_with_span(client_span);
    let _attached = ambient.attach();
    let resp = client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    assert_eq!(name_of(&resp.into_inner()), "ada");

    let spans = finished(&provider, 1).await;
    assert_eq!(spans.len(), 1, "one server span");
    let span = &spans[0];
    assert_eq!(span.name, "helloworld.Greeter/SayHello");
    assert_eq!(span.kind, SpanKind::Server);
    assert_eq!(span.context.trace_id(), client_cx.trace_id());
    assert_eq!(span.parent.span_id(), client_cx.span_id());
    assert!(span.parent.is_remote());
    assert!(span.parent.is_sampled());
    assert_eq!(str_attr(span, attr::RPC_SYSTEM).as_deref(), Some("grpc"));
    assert_eq!(
        str_attr(span, attr::RPC_SERVICE).as_deref(),
        Some("helloworld.Greeter")
    );
    assert_eq!(
        str_attr(span, attr::RPC_METHOD).as_deref(),
        Some("SayHello")
    );
    assert_eq!(i64_attr(span, attr::RPC_GRPC_STATUS_CODE), Some(0));
    assert!(matches!(span.status, SpanStatus::Ok));
}

/// Separate HTTP/2 fields carry one ordered W3C list.
#[tokio::test]
async fn server_combines_tracestate_fields_in_wire_order() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;
    let client = GreeterClient::new(pbrs_grpc::Channel::connect_lazy(addr).expect("channel"));
    let mut request = Request::new(req("split"));
    let metadata = request.metadata_mut();
    metadata
        .insert(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        )
        .expect("parent");
    metadata.insert("tracestate", "first=one").expect("first");
    metadata
        .insert("tracestate", "9a-_*/@sys-name=left~right~,last=~")
        .expect("second");
    client.say_hello(request).await.expect("reply");
    let spans = finished(&provider, 1).await;
    assert_eq!(spans.len(), 1);
    assert!(spans[0].parent.is_remote());
    assert_eq!(
        spans[0].parent.trace_state().header(),
        "first=one,9a-_*/@sys-name=left~right~,last=~"
    );
}

#[test]
fn tracestate_keeps_representable_neighbors_and_enforces_one_list_limit() {
    let propagator = W3CPropagator::new();
    let mut md = metadata_with(&[(
        "traceparent",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
    )]);
    md.insert("tracestate", "first=one,9simple=bad,a@9sys=bad")
        .unwrap();
    md.insert("tracestate", "a@abcdefghijklm=ok,a@abcdefghijklmn=limit")
        .unwrap();
    let tail = (0..32)
        .map(|i| format!("k{i}=v"))
        .collect::<Vec<_>>()
        .join(",");
    md.insert("tracestate", tail).unwrap();

    let cx = propagator.extract(&MetadataExtractor(&md));
    let mut outgoing = Metadata::new();
    propagator.inject_context(&cx, &mut MetadataInjector(&mut outgoing));
    let state = outgoing.get("tracestate").unwrap();
    let members: Vec<_> = state.split(',').collect();
    assert_eq!(members.len(), 32);
    assert_eq!(&members[..2], &["first=one", "a@abcdefghijklm=ok"]);
    // If the SDK gains support for 14-byte system IDs it can carry the
    // boundary member too. All other valid members keep their wire order.
    let supports_boundary = TraceState::from_key_value([("a@abcdefghijklmn", "limit")]).is_ok();
    if supports_boundary {
        assert_eq!(members[2], "a@abcdefghijklmn=limit");
    }
    let offset = 2 + usize::from(supports_boundary);
    for (i, member) in members[offset..].iter().enumerate() {
        assert_eq!(*member, format!("k{i}=v"));
    }
}

#[test]
fn duplicate_tracestate_drops_the_list_and_keeps_the_remote_parent() {
    const PARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let propagator = W3CPropagator::new();
    for fields in [
        vec!["first=a,vendor=one,vendor=two"],
        vec!["vendor=one", "first=a,vendor=one"],
    ] {
        let mut md = metadata_with(&[("traceparent", PARENT)]);
        for field in fields {
            md.insert("tracestate", field).unwrap();
        }
        let cx = propagator.extract(&MetadataExtractor(&md));
        let span = cx.span();
        assert!(span.span_context().is_remote());
        assert_eq!(span.span_context().trace_state().header(), "");
        let mut output = Metadata::new();
        propagator.inject_context(&cx, &mut MetadataInjector(&mut output));
        assert_eq!(output.get("traceparent"), Some(PARENT));
        assert_eq!(output.get("tracestate"), None);
    }
}

#[test]
fn application_tracestate_injection_checks_the_wire_list() {
    let propagator = W3CPropagator::new();
    let keys: Vec<_> = (0..33).map(|i| format!("vendor{i}")).collect();
    for (members, emit) in [
        (vec![("vendor", "x"), ("vendor", "y")], false),
        (vec![("", "x")], false),
        (vec![("vendor", "")], false),
        (vec![("vendor", "x\ty")], false),
        (vec![("7vendor", " leading ~")], true),
        (keys.iter().map(|key| (key.as_str(), "x")).collect(), false),
        (
            keys[..32].iter().map(|key| (key.as_str(), "x")).collect(),
            true,
        ),
    ] {
        let state = TraceState::from_key_value(members).unwrap();
        let expected = state.header();
        let span = SpanContext::new(
            TraceId::from(42),
            SpanId::from(13),
            TraceFlags::SAMPLED,
            false,
            state,
        );
        let cx = Context::new().with_remote_span_context(span);
        let mut out = Metadata::new();
        propagator.inject_context(&cx, &mut MetadataInjector(&mut out));
        assert_eq!(
            out.get("traceparent"),
            Some("00-0000000000000000000000000000002a-000000000000000d-01")
        );
        assert_eq!(out.get("tracestate"), emit.then_some(expected.as_str()));
    }
}

/// W3C Trace Context vectors: the spec examples plus rejects.
#[test]
fn trace_w3c_vectors() {
    let propagator = W3CPropagator::new();

    // Spec example (trace-context §3.2.1): ids, flags, state survive.
    let md = metadata_with(&[
        (
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        ),
        ("tracestate", "rojo=00f067aa0ba902b7,congo=t61rcWkgMzE"),
    ]);
    let cx = propagator.extract(&MetadataExtractor(&md));
    let remote = cx.span().span_context().clone();
    assert!(remote.is_valid());
    assert!(remote.is_remote());
    assert!(remote.is_sampled());
    assert_eq!(
        format!("{:032x}", remote.trace_id()),
        "4bf92f3577b34da6a3ce929d0e0e4736"
    );
    assert_eq!(format!("{:016x}", remote.span_id()), "00f067aa0ba902b7");
    assert_eq!(remote.trace_state().get("rojo"), Some("00f067aa0ba902b7"));
    assert_eq!(remote.trace_state().get("congo"), Some("t61rcWkgMzE"));

    // Unsampled flag parses.
    let md = metadata_with(&[(
        "traceparent",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-00",
    )]);
    let remote = propagator
        .extract(&MetadataExtractor(&md))
        .span()
        .span_context()
        .clone();
    assert!(remote.is_valid());
    assert!(!remote.is_sampled());

    // Future version with extra fields stays forward-compatible.
    let md = metadata_with(&[(
        "traceparent",
        "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-ignored",
    )]);
    let remote = propagator
        .extract(&MetadataExtractor(&md))
        .span()
        .span_context()
        .clone();
    assert!(remote.is_valid());

    // Every malformed header yields no remote context.
    for bad in [
        "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01", // bad version
        "00-00000000000000000000000000000000-00f067aa0ba902b7-01", // zero trace
        "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01", // zero span
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-x", // 00 + extra
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",    // short
        "00-zzf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01", // bad hex
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-0g", // bad flags
        "not-a-header",
        "",
    ] {
        let md = metadata_with(&[("traceparent", bad)]);
        let remote = propagator
            .extract(&MetadataExtractor(&md))
            .span()
            .span_context()
            .clone();
        assert!(!remote.is_valid(), "rejects {bad:?}");
    }

    // Missing headers extract nothing.
    let remote = propagator
        .extract(&MetadataExtractor(&Metadata::new()))
        .span()
        .span_context()
        .clone();
    assert!(!remote.is_valid());

    // Invalid tracestate members drop; valid ones survive.
    let md = metadata_with(&[
        (
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        ),
        ("tracestate", "BAD KEY=value,ok=1,tenant@vendor=v"),
    ]);
    let remote = propagator
        .extract(&MetadataExtractor(&md))
        .span()
        .span_context()
        .clone();
    assert!(remote.is_valid());
    assert_eq!(remote.trace_state().get("ok"), Some("1"));
    assert_eq!(remote.trace_state().get("tenant@vendor"), Some("v"));
    assert_eq!(remote.trace_state().get("BAD KEY"), None);
}

// Reference for the original parser's acceptance and decoded values. This
// keeps the streaming implementation compatible even for malformed inputs.
fn legacy_traceparent(value: &str) -> Option<(TraceId, SpanId, TraceFlags)> {
    let parts: Vec<&str> = value.split('-').collect();
    let version = *parts.first()?;
    let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
    if version.len() != 2 || !hex(version) || version.eq_ignore_ascii_case("ff") {
        return None;
    }
    if version == "00" && parts.len() != 4 {
        return None;
    }
    if parts.len() < 4 {
        return None;
    }
    let trace_hex = parts.get(1)?;
    let span_hex = parts.get(2)?;
    let flags_hex = parts.get(3)?;
    if trace_hex.len() != 32 || !hex(trace_hex) {
        return None;
    }
    if span_hex.len() != 16 || !hex(span_hex) {
        return None;
    }
    let flags_field = if version == "00" {
        if flags_hex.len() != 2 {
            return None;
        }
        *flags_hex
    } else {
        flags_hex.get(0..2)?
    };
    if !hex(flags_field) {
        return None;
    }
    let trace_id = TraceId::from_hex(trace_hex).ok()?;
    let span_id = SpanId::from_hex(span_hex).ok()?;
    if trace_id == TraceId::INVALID || span_id == SpanId::INVALID {
        return None;
    }
    let flags = u8::from_str_radix(flags_field, 16).ok()?;
    Some((trace_id, span_id, TraceFlags::new(flags)))
}

struct RawTraceparent<'a>(&'a str);

impl opentelemetry::propagation::Extractor for RawTraceparent<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        (key == "traceparent").then_some(self.0)
    }

    fn keys(&self) -> Vec<&str> {
        vec!["traceparent"]
    }
}

/// Exercise accepted and rejected fields, delimiters, case, and future versions
/// against the previous public extraction behavior.
#[test]
fn traceparent_extraction_preserves_legacy_input_behavior() {
    let propagator = W3CPropagator::new();
    let versions = ["00", "01", "ff", "FF", "0A", "", "000", "é", "a0"];
    let trace_ids = [
        "4bf92f3577b34da6a3ce929d0e0e4736",
        "00000000000000000000000000000000",
        "4BF92F3577B34DA6A3CE929D0E0E4736",
        "zzf92f3577b34da6a3ce929d0e0e4736",
        "é",
        "",
    ];
    let span_ids = [
        "00f067aa0ba902b7",
        "0000000000000000",
        "00F067AA0BA902B7",
        "x",
        "",
    ];
    let flags = ["00", "01", "ff", "0", "0g", "0100", "é", "-", ""];
    let extras = ["", "-ignored", "-", "--more", "-a-b-c"];
    for version in versions {
        for trace_id in trace_ids {
            for span_id in span_ids {
                for flag in flags {
                    for extra in extras {
                        let header = format!("{version}-{trace_id}-{span_id}-{flag}{extra}");
                        let context = propagator.extract(&RawTraceparent(&header));
                        let actual = context.span().span_context().clone();
                        match legacy_traceparent(&header) {
                            Some((trace, span, flags)) => {
                                assert!(actual.is_valid(), "{header:?}");
                                assert!(actual.is_remote(), "{header:?}");
                                assert_eq!(actual.trace_id(), trace, "{header:?}");
                                assert_eq!(actual.span_id(), span, "{header:?}");
                                assert_eq!(actual.trace_flags(), flags, "{header:?}");
                            }
                            None => assert!(!actual.is_valid(), "{header:?}"),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn traceparent_repeated_metadata_uses_first_value() {
    let mut md = Metadata::new();
    let first = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let second = "00-4bf92f3577b34da6a3ce929d0e0e4736-1111111111111111-01";
    md.insert("traceparent", first).expect("first");
    md.insert("traceparent", second).expect("second");
    let context = W3CPropagator::new().extract(&MetadataExtractor(&md));
    assert_eq!(
        context.span().span_context().span_id(),
        SpanId::from_hex("00f067aa0ba902b7").expect("valid")
    );
}

/// Inject writes exact W3C bytes and round-trips through extract.
#[test]
fn trace_inject_round_trip() {
    let propagator = W3CPropagator::new();
    let provider = MemProvider::default();
    let span = provider.tracer("t").start("work");
    let cx = Context::current_with_span(span);
    let want_trace = format!("{:032x}", cx.span().span_context().trace_id());
    let want_span = format!("{:016x}", cx.span().span_context().span_id());

    let mut md = Metadata::new();
    propagator.inject_context(&cx, &mut MetadataInjector(&mut md));
    assert_eq!(
        md.get("traceparent"),
        Some(format!("00-{want_trace}-{want_span}-01").as_str())
    );

    let back = propagator
        .extract(&MetadataExtractor(&md))
        .span()
        .span_context()
        .clone();
    assert_eq!(back.trace_id(), cx.span().span_context().trace_id());
    assert_eq!(back.span_id(), cx.span().span_context().span_id());
    assert!(back.is_sampled());

    // Empty context injects nothing.
    let mut md = Metadata::new();
    propagator.inject_context(&Context::new(), &mut MetadataInjector(&mut md));
    assert_eq!(md.get("traceparent"), None);
}

/// Handler errors end the span with their code, and no message.
#[tokio::test]
async fn trace_error_span_has_the_status() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;
    let channel = pbrs_grpc::Channel::connect_lazy(addr)
        .expect("lazy")
        .intercept(ClientTracing::new());
    let client = GreeterClient::new(channel);

    let err = client
        .say_hello(Request::new(req("boom")))
        .await
        .expect_err("boom fails");
    assert_eq!(err.code(), pbrs_grpc::Code::InvalidArgument);

    let spans = finished(&provider, 1).await;
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].name, "helloworld.Greeter/SayHello");
    assert_eq!(i64_attr(&spans[0], attr::RPC_GRPC_STATUS_CODE), Some(3));
    assert_eq!(spans[0].status, SpanStatus::error("INVALID_ARGUMENT"));
}

/// Safe by default: only the four RPC attributes exist, and neither
/// metadata values nor payload bytes appear in any of them.
#[tokio::test]
async fn trace_safe_attributes() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;
    let channel = pbrs_grpc::Channel::connect_lazy(addr)
        .expect("lazy")
        .intercept(ClientTracing::new());
    let client = GreeterClient::new(channel);

    let mut request = Request::new(req("secret-payload-ada"));
    request
        .metadata_mut()
        .set("authorization", "Bearer hunter2-topsecret")
        .expect("auth");
    request
        .metadata_mut()
        .set("cookie", "session=abcdef-topsecret")
        .expect("cookie");
    client.say_hello(request).await.expect("unary");

    let spans = finished(&provider, 1).await;
    assert_eq!(spans.len(), 1);
    for kv in &spans[0].attributes {
        assert!(
            [
                attr::RPC_SYSTEM,
                attr::RPC_SERVICE,
                attr::RPC_METHOD,
                attr::RPC_GRPC_STATUS_CODE,
            ]
            .contains(&kv.key.as_str()),
            "unexpected attribute {}",
            kv.key
        );
        let rendered = format!("{:?}", kv.value);
        assert!(
            !rendered.contains("secret") && !rendered.contains("hunter2"),
            "sensitive value leaked into {rendered}"
        );
    }
}

/// Without an ambient span nothing is injected and the server span is
/// a root; the RPC itself is unaffected.
#[tokio::test]
async fn trace_untraced_client_stays_root() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;

    let seen: Arc<Mutex<Vec<Option<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_clone = seen.clone();
    let channel = pbrs_grpc::Channel::connect_lazy(addr)
        .expect("lazy")
        .intercept(ClientTracing::new())
        .intercept(move |call: &mut pbrs_grpc::Outgoing<'_>| {
            seen_clone
                .lock()
                .expect("seen")
                .push(call.metadata().get("traceparent").map(str::to_owned));
            Ok(())
        });
    let client = GreeterClient::new(channel);
    // No ambient span attached: ThreadLocal context is empty here.
    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");

    assert_eq!(*seen.lock().expect("seen"), vec![None]);
    let spans = finished(&provider, 1).await;
    assert_eq!(spans.len(), 1);
    assert!(!spans[0].parent.is_valid(), "server span is a root");
}

/// All four call shapes record server spans.
#[tokio::test]
async fn trace_all_call_shapes() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;
    let channel = pbrs_grpc::Channel::connect_lazy(addr)
        .expect("lazy")
        .intercept(ClientTracing::new());
    let client = GreeterClient::new(channel);

    client
        .say_hello(Request::new(req("ada")))
        .await
        .expect("unary");
    let mut stream = client
        .server_hello(Request::new(req("a,b")))
        .await
        .expect("server stream")
        .into_inner();
    let mut seen = Vec::new();
    while let Some(msg) = stream.message().await.expect("message") {
        seen.push(name_of(&msg));
    }
    assert_eq!(seen, vec!["a".to_owned(), "b".to_owned()]);

    let (tx, call) = client.client_hello(Request::new(()));
    tx.send(req("ada")).await.expect("send");
    tx.send(req("bob")).await.expect("send");
    drop(tx);
    assert_eq!(name_of(&call.await.expect("rpc").into_inner()), "ada,bob");

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("x")).await.expect("send");
    drop(tx);
    let mut stream = call.await.expect("rpc").into_inner();
    let mut seen = Vec::new();
    while let Some(msg) = stream.message().await.expect("message") {
        seen.push(name_of(&msg));
    }
    assert_eq!(seen, vec!["x".to_owned()]);

    let mut names: Vec<String> = provider
        .finished()
        .iter()
        .map(|span| span.name.clone())
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "helloworld.Greeter/ClientHello",
            "helloworld.Greeter/SayHello",
            "helloworld.Greeter/ServerHello",
            "helloworld.Greeter/StreamHello",
        ]
    );
    for span in provider.finished() {
        assert_eq!(span.kind, SpanKind::Server);
        assert_eq!(i64_attr(&span, attr::RPC_GRPC_STATUS_CODE), Some(0));
    }
}

// ---------------------------------------------------------------------------
// Test-local metadata carrier adapters (the lib keeps its own private).
// ---------------------------------------------------------------------------

struct MetadataExtractor<'a>(&'a Metadata);

impl opentelemetry::propagation::Extractor for MetadataExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key)
    }

    fn get_all(&self, key: &str) -> Option<Vec<&str>> {
        let values: Vec<_> = self.0.get_all(key).collect();
        (!values.is_empty()).then_some(values)
    }

    fn keys(&self) -> Vec<&str> {
        self.0.iter().map(|(key, _)| key).collect()
    }
}

struct MetadataInjector<'a>(&'a mut Metadata);

impl opentelemetry::propagation::Injector for MetadataInjector<'_> {
    fn set(&mut self, key: &str, value: String) {
        self.0.set(key, value).ok();
    }
}

async fn finished(provider: &MemProvider, count: usize) -> Vec<FinishedSpan> {
    for _ in 0..400 {
        let spans = provider.finished();
        if spans.len() >= count {
            return spans;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("expected {count} spans, got {:?}", provider.finished());
}

fn by_kind(spans: &[FinishedSpan], kind: &SpanKind) -> FinishedSpan {
    let mut found = spans.iter().filter(|span| span.kind == *kind);
    let span = found.next().expect("span").clone();
    assert!(found.next().is_none(), "one {kind:?} span per call");
    span
}

/// Every call shape records one client span under the ambient span, and the
/// server span is its child. Both end with the call.
#[tokio::test]
async fn client_spans_for_all_call_shapes() {
    for shape in ["unary", "client", "server", "bidi"] {
        let provider = MemProvider::default();
        let (addr, _guard) = serve(&provider).await;
        let channel = pbrs_grpc::Channel::connect_lazy(addr)
            .expect("lazy")
            .intercept(ClientSpans::new(provider.tracer("client")));
        let client = GreeterClient::new(channel);
        let ambient = SpanContext::new(
            TraceId::from(77_u128),
            SpanId::from(78),
            TraceFlags::SAMPLED,
            false,
            TraceState::NONE,
        );
        let guard = Context::new()
            .with_remote_span_context(ambient.clone())
            .attach();
        match shape {
            "unary" => {
                let call = client.say_hello(Request::new(req("ada")));
                drop(guard);
                call.await.unwrap();
            }
            "client" => {
                let (tx, call) = client.client_hello(Request::new(()));
                drop(guard);
                tx.send(req("ada")).await.unwrap();
                tx.close();
                call.await.unwrap();
            }
            "server" => {
                let call = client.server_hello(Request::new(req("a,b")));
                drop(guard);
                let mut stream = call.await.unwrap().into_inner();
                assert!(
                    !provider
                        .finished()
                        .iter()
                        .any(|span| span.kind == SpanKind::Client),
                    "headers do not end the span"
                );
                while stream.message().await.unwrap().is_some() {}
            }
            _ => {
                let (tx, call) = client.stream_hello(Request::new(()));
                drop(guard);
                tx.send(req("ada")).await.unwrap();
                tx.close();
                let mut stream = call.await.unwrap().into_inner();
                while stream.message().await.unwrap().is_some() {}
            }
        }
        let spans = finished(&provider, 3).await;
        let client_span = by_kind(&spans, &SpanKind::Client);
        let attempt = by_kind(&spans, &SpanKind::Internal);
        let server_span = by_kind(&spans, &SpanKind::Server);
        assert_eq!(client_span.parent.span_id(), ambient.span_id(), "{shape}");
        assert_eq!(attempt.parent.span_id(), client_span.context.span_id());
        assert_eq!(server_span.parent.span_id(), attempt.context.span_id());
        assert!(attempt.name.starts_with("Attempt.helloworld.Greeter."));
        assert_eq!(i64_attr(&attempt, attr::PREVIOUS_RPC_ATTEMPTS), Some(0));
        assert_eq!(server_span.context.trace_id(), ambient.trace_id());
        for span in [client_span, attempt, server_span] {
            assert_eq!(span.status, SpanStatus::Ok, "{shape}");
            assert_eq!(i64_attr(&span, attr::RPC_GRPC_STATUS_CODE), Some(0));
            assert_eq!(
                str_attr(&span, attr::RPC_SERVICE).as_deref(),
                Some("helloworld.Greeter")
            );
        }
    }
}

/// Retries share a span that carries the last status. A dropped stream is a
/// cancellation on both sides.
#[tokio::test]
async fn client_spans_report_retries_and_cancellation() {
    let provider = MemProvider::default();
    let (addr, _guard) = serve(&provider).await;
    let channel = pbrs_grpc::Channel::connect_lazy(addr)
        .expect("lazy")
        .service_config(
            r#"{"methodConfig":[{"name":[{}],"retryPolicy":{"maxAttempts":3,
            "initialBackoff":"0.001s","maxBackoff":"0.001s","backoffMultiplier":1,
            "retryableStatusCodes":["INVALID_ARGUMENT"]}}]}"#,
        )
        .expect("config")
        .intercept(ClientSpans::new(provider.tracer("client")));
    let client = GreeterClient::new(channel);
    client
        .say_hello(Request::new(req("boom")))
        .await
        .unwrap_err();
    let spans = finished(&provider, 7).await;
    let client_span = by_kind(&spans, &SpanKind::Client);
    assert_eq!(client_span.status, SpanStatus::error("INVALID_ARGUMENT"));
    assert_eq!(i64_attr(&client_span, attr::RPC_GRPC_STATUS_CODE), Some(3));
    for previous in 0..3 {
        let attempt = spans
            .iter()
            .find(|span| i64_attr(span, attr::PREVIOUS_RPC_ATTEMPTS) == Some(previous))
            .expect("an attempt span");
        assert_eq!(attempt.name, "Attempt.helloworld.Greeter.SayHello");
        assert_eq!(attempt.parent.span_id(), client_span.context.span_id());
        assert_eq!(attempt.status, SpanStatus::error("INVALID_ARGUMENT"));
        let resent = KeyValue::new(attr::TRANSPARENT_RETRY, false);
        assert!(attempt.attributes.contains(&resent));
        let server = spans
            .iter()
            .find(|span| span.parent.span_id() == attempt.context.span_id())
            .expect("the attempt's server span");
        assert_eq!(server.kind, SpanKind::Server);
    }

    let (tx, call) = client.stream_hello(Request::new(()));
    tx.send(req("ada")).await.unwrap();
    let stream = call.await.unwrap();
    drop(stream);
    let spans = finished(&provider, 10).await;
    for kind in [SpanKind::Client, SpanKind::Internal, SpanKind::Server] {
        let span = spans.iter().rev().find(|span| span.kind == kind).unwrap();
        assert_eq!(span.status, SpanStatus::error("CANCELLED"), "{kind:?}");
    }
}

/// Every other way to send more than one attempt.
#[tokio::test]
async fn attempt_spans_cover_uploads_streams_and_hedges() {
    for (shape, policy) in [
        ("SayHello", "hedging"),
        ("ServerHello", "retry"),
        ("ClientHello", "retry"),
        ("StreamHello", "retry"),
    ] {
        let provider = MemProvider::default();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let tracing = ServerTracing::new(provider.tracer("server"));
        let task = tokio::spawn(async move {
            Router::new()
                .add_service(GreeterServer::new(TraceEcho))
                .intercept(tracing)
                .intercept(|_: &mut pbrs_grpc::Rpc| Err(Status::unavailable("closed")))
                .serve_listener(listener)
                .await
                .ok();
        });
        let policy = if policy == "retry" {
            r#""retryPolicy":{"maxAttempts":2,"initialBackoff":"0.001s",
                "maxBackoff":"0.001s","backoffMultiplier":1,
                "retryableStatusCodes":["UNAVAILABLE"]}"#
        } else {
            r#""hedgingPolicy":{"maxAttempts":2,"hedgingDelay":"5s",
                "nonFatalStatusCodes":["UNAVAILABLE"]}"#
        };
        let config = format!(
            r#"{{"methodConfig":[{{"name":[{{"service":"helloworld.Greeter"}}],{policy}}}]}}"#
        );
        let channel = pbrs_grpc::Channel::connect_lazy(addr)
            .expect("lazy")
            .service_config(&config)
            .expect("config")
            .intercept(ClientSpans::new(provider.tracer("client")));
        let client = GreeterClient::new(channel);
        let status = match shape {
            "SayHello" => client.say_hello(Request::new(req("a"))).await.map(drop),
            "ServerHello" => client.server_hello(Request::new(req("a"))).await.map(drop),
            "ClientHello" => {
                let (tx, call) = client.client_hello(Request::new(()));
                tx.close();
                call.await.map(drop)
            }
            _ => {
                let (tx, call) = client.stream_hello(Request::new(()));
                tx.close();
                call.await.map(drop)
            }
        };
        assert_eq!(
            status.expect_err(shape).code(),
            pbrs_grpc::Code::Unavailable
        );
        let spans = finished(&provider, 5).await;
        let call = by_kind(&spans, &SpanKind::Client);
        let attempts: Vec<_> = spans
            .iter()
            .filter(|span| span.kind == SpanKind::Internal)
            .collect();
        let mut previous: Vec<_> = attempts
            .iter()
            .map(|span| i64_attr(span, attr::PREVIOUS_RPC_ATTEMPTS))
            .collect();
        previous.sort_unstable();
        assert_eq!(previous, [Some(0), Some(1)], "{shape}");
        for attempt in attempts {
            assert_eq!(attempt.name, format!("Attempt.helloworld.Greeter.{shape}"));
            assert_eq!(attempt.parent.span_id(), call.context.span_id());
            assert_eq!(attempt.status, SpanStatus::error("UNAVAILABLE"), "{shape}");
            let children = spans
                .iter()
                .filter(|span| span.parent.span_id() == attempt.context.span_id());
            assert_eq!(children.count(), 1, "{shape}");
        }
        task.abort();
    }
}
