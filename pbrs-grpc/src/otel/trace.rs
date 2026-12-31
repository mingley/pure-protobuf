//! Optional OpenTelemetry tracing (GF-02, A72): W3C TraceContext
//! propagation plus server spans with a safe-by-default attribute policy.
//!
//! Install [`ClientTracing`](crate::otel::trace::ClientTracing) on a channel to inject `traceparent` /
//! `tracestate` from the ambient [`opentelemetry::Context`], and
//! [`ServerTracing`](crate::otel::trace::ServerTracing) on a
//! server or router to extract the remote parent and record one server
//! span per RPC. Span names follow the RPC semantic conventions
//! (`{service}/{method}`); attributes are exactly `rpc.system`,
//! `rpc.service`, `rpc.method`, and `rpc.grpc.status_code`. Metadata, payloads, and peer identity never
//! become span attributes.
//!
//! Propagation is plain W3C Trace Context, the same bytes the Go and
//! Java OTel SDKs emit, implemented against the API crate only so this
//! module needs no SDK dependency.
//!
//! [`ClientSpans`](crate::otel::trace::ClientSpans) records one client span
//! per call instead, and sends that span as the parent. Client and server
//! spans end with the call, including any response stream, and carry its
//! final status. Status messages stay out of spans because they can hold
//! application data.
//!
//! Each attempt of the call has a child span, named
//! `Attempt.{service}.{method}` as in A72, and the server's span is a child
//! of that. A stream that is opened again, or a hedged attempt that is sent
//! again, because the server never processed it stays in one attempt span.
//! There are no message events, and `grpc-trace-bin` is not propagated.

use crate::{ClientInterceptor, Interceptor, Metadata, Outgoing, Rpc, Status};
use opentelemetry::propagation::text_map_propagator::FieldIter;
use opentelemetry::propagation::{Extractor, Injector, TextMapPropagator};
use opentelemetry::trace::{
    Span, SpanBuilder, SpanId, SpanKind, TraceContextExt, TraceFlags, TraceId, TraceState, Tracer,
};
use opentelemetry::{Context, KeyValue};
use std::fmt::Write;
use std::sync::Arc;

/// W3C Trace Context header names.
pub mod header {
    /// `traceparent` carrying version, trace id, parent span id, flags.
    pub const TRACEPARENT: &str = "traceparent";
    /// `tracestate` carrying the vendor list.
    pub const TRACESTATE: &str = "tracestate";
}

/// Span attribute keys (RPC semantic conventions).
pub mod attr {
    /// Always `grpc`.
    pub const RPC_SYSTEM: &str = "rpc.system";
    /// Service half of the path (e.g. `helloworld.Greeter`).
    pub const RPC_SERVICE: &str = "rpc.service";
    /// Method half of the path (e.g. `SayHello`).
    pub const RPC_METHOD: &str = "rpc.method";
    /// Numeric gRPC status code.
    pub const RPC_GRPC_STATUS_CODE: &str = "rpc.grpc.status_code";
    /// Attempts before this one, on attempt spans. Transparent retries do
    /// not count (A72).
    pub const PREVIOUS_RPC_ATTEMPTS: &str = "previous-rpc-attempts";
    /// Whether an attempt resends a request that the server never processed,
    /// on attempt spans (A72).
    pub const TRANSPARENT_RETRY: &str = "transparent-retry";
}

/// `rpc.system` value recorded on every span.
const RPC_SYSTEM_GRPC: &str = "grpc";

/// Maximum `tracestate` members kept on extract (W3C cap is 32).
const MAX_TRACESTATE_MEMBERS: usize = 32;

/// W3C Trace Context propagator over [`TextMapPropagator`].
///
/// Extract is lenient the way interop requires: a missing or malformed
/// `traceparent` yields the input context unchanged (the RPC keeps a
/// root span), and invalid `tracestate` members are skipped. Duplicate
/// vendor keys discard the retained state while preserving the parent.
/// Inject writes nothing when the context holds no valid span.
#[derive(Clone, Debug)]
pub struct W3CPropagator {
    fields: [String; 2],
}

impl Default for W3CPropagator {
    fn default() -> Self {
        Self::new()
    }
}

impl W3CPropagator {
    /// Build the propagator.
    #[must_use]
    pub fn new() -> Self {
        Self {
            fields: [
                header::TRACEPARENT.to_owned(),
                header::TRACESTATE.to_owned(),
            ],
        }
    }
}

impl TextMapPropagator for W3CPropagator {
    fn inject_context(&self, cx: &Context, injector: &mut dyn Injector) {
        let span = cx.span();
        let span_cx = span.span_context();
        if !span_cx.is_valid() {
            return;
        }
        // The version-00 parent is always 55 ASCII bytes.
        let mut parent = String::with_capacity(55);
        if write!(
            parent,
            "00-{:032x}-{:016x}-{:02x}",
            span_cx.trace_id(),
            span_cx.span_id(),
            span_cx.trace_flags(),
        )
        .is_err()
        {
            return;
        }
        injector.set(header::TRACEPARENT, parent);
        let state = span_cx.trace_state().header();
        if valid_outgoing_tracestate(&state) {
            injector.set(header::TRACESTATE, state);
        }
    }

    fn extract_with_context(&self, cx: &Context, extractor: &dyn Extractor) -> Context {
        let Some(remote) = extract_remote(extractor) else {
            return cx.clone();
        };
        cx.with_remote_span_context(remote)
    }

    fn fields(&self) -> FieldIter<'_> {
        FieldIter::new(&self.fields)
    }
}

/// Parse `traceparent` (+ optional `tracestate`) into a remote span context.
fn extract_remote(extractor: &dyn Extractor) -> Option<opentelemetry::trace::SpanContext> {
    let header = extractor.get(header::TRACEPARENT)?;
    let mut parts = header.split('-');
    let version = parts.next()?;
    if version.len() != 2 || !is_hex(version) || version.eq_ignore_ascii_case("ff") {
        return None;
    }
    let trace_hex = parts.next()?;
    let span_hex = parts.next()?;
    let flags_hex = parts.next()?;
    if version == "00" && parts.next().is_some() {
        return None;
    }
    if trace_hex.len() != 32 || !is_hex(trace_hex) {
        return None;
    }
    if span_hex.len() != 16 || !is_hex(span_hex) {
        return None;
    }
    let flags_field = if version == "00" {
        if flags_hex.len() != 2 {
            return None;
        }
        flags_hex
    } else {
        flags_hex.get(0..2)?
    };
    if !is_hex(flags_field) {
        return None;
    }
    let trace_id = TraceId::from_hex(trace_hex).ok()?;
    let span_id = SpanId::from_hex(span_hex).ok()?;
    if trace_id == TraceId::INVALID || span_id == SpanId::INVALID {
        return None;
    }
    let flags = u8::from_str_radix(flags_field, 16).ok()?;
    let state = extractor
        .get_all(header::TRACESTATE)
        .map(|fields| parse_tracestate(&fields))
        .unwrap_or_default();
    Some(opentelemetry::trace::SpanContext::new(
        trace_id,
        span_id,
        TraceFlags::new(flags),
        true,
        state,
    ))
}

/// Whether every byte is ASCII hex (either case parses).
fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The W3C ordered list holds at most 32 distinct vendor keys.
#[derive(Default)]
struct TraceStateKeys<'a> {
    keys: [&'a str; MAX_TRACESTATE_MEMBERS],
    len: usize,
}

impl<'a> TraceStateKeys<'a> {
    fn insert(&mut self, key: &'a str) -> bool {
        let (previous, available) = self.keys.split_at_mut(self.len);
        let Some(slot) = available.first_mut() else {
            return false;
        };
        if previous.contains(&key) {
            return false;
        }
        *slot = key;
        self.len += 1;
        true
    }
}

fn valid_outgoing_tracestate(header: &str) -> bool {
    // Application-created SDK states can contain duplicates, too many entries
    // or empty members. A valid Level 2 key can begin with a digit.
    let mut keys = TraceStateKeys::default();
    !header.is_empty()
        && header.split(',').all(|member| {
            member.split_once('=').is_some_and(|(key, value)| {
                !key.is_empty()
                    && is_tracestate_value(value)
                    && !value.ends_with(' ')
                    && keys.insert(key)
            })
        })
}

/// Scan the ordered list across field boundaries, keeping up to 32 members.
fn parse_tracestate(fields: &[&str]) -> TraceState {
    let members = fields
        .iter()
        .flat_map(|field| field.split(','))
        .filter_map(|member| {
            let (key, value) = member.trim_matches([' ', '\t']).split_once('=')?;
            (is_tracestate_key(key) && is_tracestate_value(value)).then_some((key, value))
        });
    build_tracestate(members.clone()).unwrap_or_else(|| {
        // OpenTelemetry 0.31 rejects a W3C multi-tenant key with a 14-byte
        // system ID. Keep the surrounding members its public API can carry.
        let supported = members.filter(|pair| TraceState::from_key_value([*pair]).is_ok());
        build_tracestate(supported).unwrap_or_default()
    })
}

fn build_tracestate<'a>(members: impl Iterator<Item = (&'a str, &'a str)>) -> Option<TraceState> {
    let mut keys = TraceStateKeys::default();
    let mut unique = true;
    let members = members.take(MAX_TRACESTATE_MEMBERS).take_while(|(key, _)| {
        unique = keys.insert(key);
        unique
    });
    let state = TraceState::from_key_value(members).ok()?;
    Some(if unique { state } else { TraceState::NONE })
}

/// W3C `tracestate` key shape (single or multi-tenant `tenant@vendor`).
fn is_tracestate_key(key: &str) -> bool {
    if key.len() > 256 {
        return false;
    }
    let valid_part = |part: &str, allow_leading_digit: bool| {
        let mut bytes = part.bytes();
        bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || (allow_leading_digit && b.is_ascii_digit()))
            && bytes.all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'*' | b'/')
            })
    };
    match key.split_once('@') {
        None => valid_part(key, false),
        Some((tenant, system)) => {
            tenant.len() <= 241
                && system.len() <= 14
                && valid_part(tenant, true)
                && valid_part(system, false)
        }
    }
}

/// W3C `tracestate` value shape: printable ASCII except `,` and `=`.
fn is_tracestate_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .bytes()
            .all(|b| (0x20..=0x7e).contains(&b) && b != b',' && b != b'=')
}

/// [`Extractor`] over gRPC metadata.
struct MetadataExtractor<'a>(&'a Metadata);

impl Extractor for MetadataExtractor<'_> {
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

/// [`Injector`] into gRPC metadata. Header values the propagator emits
/// are always valid metadata; a set failure never fails the RPC.
struct MetadataInjector<'a>(&'a mut Metadata);

impl Injector for MetadataInjector<'_> {
    fn set(&mut self, key: &str, value: String) {
        self.0.set(key, value).ok();
    }
}

/// Client-side trace propagation: inject `traceparent` / `tracestate`
/// from the ambient [`Context`] into outbound metadata.
///
/// This records nothing itself. Use [`ClientSpans`] for a span per call.
#[derive(Clone, Debug, Default)]
pub struct ClientTracing {
    propagator: W3CPropagator,
}

impl ClientTracing {
    /// Build the injector.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl ClientInterceptor for ClientTracing {
    fn intercept(&self, call: &mut Outgoing<'_>) -> Result<(), Status> {
        let cx = Context::current();
        self.propagator
            .inject_context(&cx, &mut MetadataInjector(call.metadata_mut()));
        Ok(())
    }
}

/// Client-side tracing: record one client span per call, as a child of the
/// ambient [`Context`], with one internal span per attempt under it. The
/// server receives the attempt's span as its parent.
///
/// Install with [`Channel::intercept`](crate::Channel::intercept) in place of
/// [`ClientTracing`]. The span starts when the call is created, and ends with
/// its final status after all retries and any response stream.
///
/// ```
/// use opentelemetry::{global, trace::TracerProvider as _};
/// use pbrs_grpc::{Channel, otel::trace::ClientSpans};
///
/// # fn demo() -> Result<(), pbrs_grpc::Status> {
/// let tracer = global::tracer_provider().tracer("my-client");
/// let channel = Channel::connect_lazy("http://localhost:50051")?
///     .intercept(ClientSpans::new(tracer));
/// # drop(channel);
/// # Ok(())
/// # }
/// ```
pub struct ClientSpans<T> {
    shared: Arc<(T, W3CPropagator)>,
}

impl<T: Tracer> ClientSpans<T> {
    /// Record spans with `tracer`.
    #[must_use]
    pub fn new(tracer: T) -> Self {
        Self {
            shared: Arc::new((tracer, W3CPropagator::new())),
        }
    }
}

impl<T> Clone for ClientSpans<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> std::fmt::Debug for ClientSpans<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientSpans").finish_non_exhaustive()
    }
}

impl<T> ClientInterceptor for ClientSpans<T>
where
    T: Tracer + Send + Sync + 'static,
    T::Span: Send + Sync + 'static,
{
    fn intercept(&self, call: &mut Outgoing<'_>) -> Result<(), Status> {
        let parent = Context::current();
        let (service, method) = (call.service().to_owned(), call.method().to_owned());
        let builder = span_builder(
            format!("{service}/{method}"),
            SpanKind::Client,
            &service,
            &method,
        );
        let span = self.shared.0.build_with_context(builder, &parent);
        let parent = parent.with_remote_span_context(span.span_context().clone());
        let shared = Arc::clone(&self.shared);
        call.on_attempt(move |attempt, metadata| {
            let (tracer, propagator) = &*shared;
            let mut builder = span_builder(
                format!("Attempt.{service}.{method}"),
                SpanKind::Internal,
                &service,
                &method,
            );
            builder.attributes.get_or_insert_default().extend([
                KeyValue::new(attr::PREVIOUS_RPC_ATTEMPTS, i64::from(attempt.previous)),
                KeyValue::new(attr::TRANSPARENT_RETRY, attempt.transparent),
            ]);
            let span = tracer.build_with_context(builder, &parent);
            let context = parent.with_remote_span_context(span.span_context().clone());
            propagator.inject_context(&context, &mut MetadataInjector(metadata));
            move |status: &Status| end_span(span, status)
        });
        call.on_end(move |status| end_span(span, status));
        Ok(())
    }
}

/// A span with the attributes of the RPC semantic conventions.
fn span_builder(name: String, kind: SpanKind, service: &str, method: &str) -> SpanBuilder {
    SpanBuilder::from_name(name)
        .with_kind(kind)
        .with_attributes([
            KeyValue::new(attr::RPC_SYSTEM, RPC_SYSTEM_GRPC),
            KeyValue::new(attr::RPC_SERVICE, service.to_owned()),
            KeyValue::new(attr::RPC_METHOD, method.to_owned()),
        ])
}

/// End a span with the call's status. Only the code name describes an error.
fn end_span(mut span: impl Span, status: &Status) {
    let code = status.code();
    span.set_attribute(KeyValue::new(attr::RPC_GRPC_STATUS_CODE, code as i64));
    span.set_status(if status.is_ok() {
        opentelemetry::trace::Status::Ok
    } else {
        opentelemetry::trace::Status::error(code.name())
    });
    span.end();
}

/// Server-side tracing: extract the remote parent from inbound metadata
/// and record one server span per RPC.
///
/// Install with `Server::intercept`, `Router::intercept`, or
/// `ServiceExt::intercept`. The span ends with the call and carries its final
/// status, including handler errors and failures during a response stream.
pub struct ServerTracing<T> {
    tracer: T,
    propagator: W3CPropagator,
}

impl<T: Tracer> ServerTracing<T> {
    /// Build server tracing around `tracer`.
    #[must_use]
    pub fn new(tracer: T) -> Self {
        Self {
            tracer,
            propagator: W3CPropagator::new(),
        }
    }
}

impl<T> Clone for ServerTracing<T>
where
    T: Tracer + Clone,
{
    fn clone(&self) -> Self {
        Self {
            tracer: self.tracer.clone(),
            propagator: self.propagator.clone(),
        }
    }
}

impl<T> std::fmt::Debug for ServerTracing<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerTracing").finish_non_exhaustive()
    }
}

impl<T> Interceptor for ServerTracing<T>
where
    T: Tracer + Send + Sync + 'static,
    T::Span: Send + Sync + 'static,
{
    fn intercept(&self, rpc: &mut Rpc) -> Result<(), Status> {
        let parent = self.propagator.extract(&MetadataExtractor(rpc.metadata()));
        let (service, method) = (rpc.service(), rpc.method());
        let name = format!("{service}/{method}");
        let builder = span_builder(name, SpanKind::Server, service, method);
        let span = self.tracer.build_with_context(builder, &parent);
        rpc.on_end(move |status| end_span(span, status));
        Ok(())
    }
}
