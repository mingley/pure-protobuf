use opentelemetry::propagation::{Extractor, TextMapPropagator};
use opentelemetry::trace::{SpanContext, TraceContextExt, TraceState};
use pbrs_grpc::otel::trace::W3CPropagator;
use std::collections::HashMap;
const PARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";

struct Fields(Vec<String>);
impl Extractor for Fields {
    fn get(&self, key: &str) -> Option<&str> {
        match key {
            "traceparent" => Some(PARENT),
            "tracestate" => self.0.first().map(String::as_str),
            _ => None,
        }
    }
    fn keys(&self) -> Vec<&str> {
        vec!["traceparent", "tracestate"]
    }
    fn get_all(&self, key: &str) -> Option<Vec<&str>> {
        if key == "tracestate" {
            Some(self.0.iter().map(String::as_str).collect())
        } else {
            self.get(key).map(|s| vec![s])
        }
    }
}

fn main() {
    let prop = W3CPropagator::new();
    let fields = Fields(std::env::args().skip(1).collect());
    let mut cx = prop.extract(&fields);
    if std::env::var_os("DIRECT").is_some() {
        let app = TraceState::from_key_value(
            fields
                .0
                .iter()
                .flat_map(|s| s.split(','))
                .map(|s| s.split_once('=').unwrap()),
        )
        .unwrap();
        let sc = cx.span().span_context().clone();
        cx = opentelemetry::Context::new().with_remote_span_context(SpanContext::new(
            sc.trace_id(),
            sc.span_id(),
            sc.trace_flags(),
            true,
            app,
        ));
    }
    let mut output = HashMap::new();
    prop.inject_context(&cx, &mut output);
    assert!(cx.span().span_context().is_remote());
    assert_eq!(output["traceparent"], PARENT);
    println!("{}", cx.span().span_context().trace_state().header());
    println!(
        "{}",
        output.get("tracestate").map_or("<absent>", String::as_str)
    );
}
