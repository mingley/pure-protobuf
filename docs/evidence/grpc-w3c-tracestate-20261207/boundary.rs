use opentelemetry::trace::TraceState;

fn main() {
    for n in [13, 14, 15] {
        let key = format!("{}@{}", "a".repeat(241), "v".repeat(n));
        let pairs = [("first".to_string(), "one"), (key, "~")];
        let accepted = TraceState::from_key_value(pairs).is_ok();
        assert_eq!(accepted, n == 13);
        println!("system-id={n} accepted={accepted}");
    }
}
