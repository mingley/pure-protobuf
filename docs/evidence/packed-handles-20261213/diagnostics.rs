// Fresh messages are prepared before the warmup. Each is read exactly once
// and all drop after the measured window. Keep this separate from full reads.
fn first<M>(iters: u64, tails: bool, parse: impl Fn() -> M, sum: impl Fn(&M) -> i64) {
    let messages: Vec<_> = (0..2048 + iters).map(|_| parse()).collect();
    let mut next = messages.iter();
    run(iters, tails, || sum(black_box(next.next().unwrap())));
    assert!(next.next().is_none());
}

fn diagnose(mode: &str, peer: &str, iters: u64, tails: bool, source: &Bytes) {
    let parse = || p::Ids::parse_bytes(black_box(source).clone()).unwrap();
    let decode = || r::Ids::decode(black_box(source).clone()).unwrap();
    match (mode, peer) {
        ("input", _) => run(iters, tails, || {
            drop(black_box(black_box(source).clone()));
            0
        }),
        ("parse", "pbrs") => run(iters, tails, || {
            drop(black_box(parse()));
            0
        }),
        ("parse", "prost") => run(iters, tails, || {
            drop(black_box(decode()));
            0
        }),
        ("first", "pbrs") => first(iters, tails, parse, |msg| {
            msg.ids().iter().fold(0, i64::wrapping_add)
        }),
        ("first", "prost") => first(iters, tails, decode, |msg| {
            msg.ids.iter().copied().fold(0, i64::wrapping_add)
        }),
        _ => panic!("unknown operation"),
    }
}
