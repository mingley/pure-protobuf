use opentelemetry::propagation::{Extractor, TextMapPropagator};
use opentelemetry::trace::TraceContextExt;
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
const PARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

struct Carrier(Vec<String>);
impl Extractor for Carrier {
    fn get(&self, key: &str) -> Option<&str> {
        match key {
            "traceparent" => Some(PARENT),
            "tracestate" => self.0.first().map(String::as_str),
            _ => None,
        }
    }
    fn keys(&self) -> Vec<&str> {
        if self.0.is_empty() {
            vec!["traceparent"]
        } else {
            vec!["traceparent", "tracestate"]
        }
    }
    fn get_all(&self, key: &str) -> Option<Vec<&str>> {
        match key {
            "tracestate" if !self.0.is_empty() => Some(self.0.iter().map(String::as_str).collect()),
            _ => self.get(key).map(|v| vec![v]),
        }
    }
}

fn sample(propagator: &W3CPropagator, carrier: &Carrier, count: usize) -> (u64, u64) {
    let before = (CALLS.load(Relaxed), BYTES.load(Relaxed));
    for _ in 0..count {
        drop(black_box(propagator.extract(black_box(carrier))));
    }
    (
        CALLS.load(Relaxed) - before.0,
        BYTES.load(Relaxed) - before.1,
    )
}

fn main() {
    let candidate = std::env::args().nth(1).unwrap() == "after";
    let propagator = W3CPropagator::new();
    for (case, n) in [
        ("absent", 0),
        ("one", 1),
        ("three", 3),
        ("sixteen", 16),
        ("thirty_two", 32),
        ("split_three", 3),
    ] {
        let pairs: Vec<_> = (0..n).map(|i| format!("v{i}=x{i}")).collect();
        let combined = pairs.join(",");
        let fields = if pairs.is_empty() {
            Vec::new()
        } else if case == "split_three" {
            pairs
        } else {
            vec![combined.clone()]
        };
        let carrier = Carrier(fields);
        let context = propagator.extract(&carrier);
        let span = context.span();
        let info = span.span_context();
        assert!(info.is_valid() && info.is_remote());
        assert_eq!(
            info.trace_id().to_string(),
            "4bf92f3577b34da6a3ce929d0e0e4736"
        );
        assert_eq!(info.span_id().to_string(), "00f067aa0ba902b7");
        assert!(info.is_sampled());
        let expected = if case == "split_three" && !candidate {
            "v0=x0"
        } else {
            &combined
        };
        assert_eq!(info.trace_state().header(), expected);
        sample(&propagator, &carrier, 64);
        let (calls, bytes) = sample(&propagator, &carrier, 256);
        assert_eq!(sample(&propagator, &carrier, 512), (calls * 2, bytes * 2));
        println!("{case}\t256\t{calls}\t{bytes}\t{expected}");
    }
}
