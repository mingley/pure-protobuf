use opentelemetry::{
    Context,
    propagation::{Injector, TextMapPropagator},
    trace::{SpanContext, TraceContextExt, TraceFlags, TraceState},
};
use pbrs_grpc::otel::trace::W3CPropagator;
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

struct Meter;
static CALLS: AtomicU64 = AtomicU64::new(0);
static BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(size as u64, Relaxed);
        unsafe { System.realloc(p, layout, size) }
    }
}

#[global_allocator]
static ALLOC: Meter = Meter;

#[derive(Default)]
struct Output {
    parent: Option<String>,
    state: Option<String>,
}
impl Injector for Output {
    fn set(&mut self, key: &str, value: String) {
        match key {
            "traceparent" => self.parent = Some(value),
            "tracestate" => self.state = Some(value),
            _ => panic!("unexpected key"),
        }
    }
}
fn inject(prop: &W3CPropagator, cx: &Context) -> Output {
    let mut out = Output::default();
    prop.inject_context(cx, &mut out);
    out
}
fn sample(prop: &W3CPropagator, cx: &Context, n: usize) -> (u64, u64) {
    let a = (CALLS.load(Relaxed), BYTES.load(Relaxed));
    for _ in 0..n {
        drop(black_box(inject(black_box(prop), black_box(cx))));
    }
    (CALLS.load(Relaxed) - a.0, BYTES.load(Relaxed) - a.1)
}
fn main() {
    let prop = W3CPropagator::new();
    for n in [0, 1, 3, 16, 32] {
        let pairs: Vec<_> = (0..n).map(|i| (format!("v{i}"), format!("x{i}"))).collect();
        let expected = pairs
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        let sc = SpanContext::new(
            1u128.into(),
            2u64.into(),
            TraceFlags::SAMPLED,
            true,
            TraceState::from_key_value(pairs).unwrap(),
        );
        let cx = Context::new().with_remote_span_context(sc);
        let verified = inject(&prop, &cx);
        assert_eq!(
            verified.parent.as_deref(),
            Some("00-00000000000000000000000000000001-0000000000000002-01")
        );
        assert_eq!(
            verified.state.as_deref(),
            (!expected.is_empty()).then_some(expected.as_str())
        );
        sample(&prop, &cx, 64);
        let (calls, bytes) = sample(&prop, &cx, 256);
        assert_eq!(sample(&prop, &cx, 512), (calls * 2, bytes * 2));
        println!("{n}\t256\t{calls}\t{bytes}");
    }
}
