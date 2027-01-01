//! Hostile input: time, memory, depth and stack.
use super::*;
use crate::kernel::block::{Header, Hints};
use crate::kernel::encode::{append, encoded_len, forget_input, to_segments};
use crate::kernel::node::{self, Slot};
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use std::time::{Duration, Instant};

const TEXT: u8 = 0x0a;
const CHILD: u8 = 0x12;
const KID: u8 = 0x1a;
const NUMS: u8 = 0x22;
const NAME: u8 = 0x2a;
const GROUP: u8 = 0x33;
const MAP: u8 = 0x3a;
const UNKNOWN: u8 = 0x7a;

fn tables() -> TableSet {
    let f = FieldSpec::new;
    let fields = vec![
        f(1, Type::Bytes, Label::Optional),
        f(2, Type::Message(0), Label::Optional),
        f(3, Type::Message(0), Label::Repeated),
        f(4, Type::Uint64, Label::Packed),
        f(5, Type::String, Label::Repeated),
        f(6, Type::Group(0), Label::Optional),
        f(7, Type::Message(1), Label::Map),
    ];
    let entry = vec![
        f(1, Type::Uint32, Label::Optional),
        f(2, Type::Message(0), Label::Optional),
    ];
    TableSet::new(&[fields, entry].map(|fields| MessageSpec { fields })).unwrap()
}
fn field(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let mut n = body.len();
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
    out.extend(body);
    out
}
/// `body` inside `depth` messages.
fn nested(depth: usize, body: Vec<u8>) -> Vec<u8> {
    (0..depth).fold(body, |body, _| field(CHILD, &body))
}
/// Maps in maps, and each entry has an unknown field.
fn deep_entries(depth: usize, n: usize) -> Vec<u8> {
    let entry = |body: &[u8]| field(MAP, &[field(CHILD, body), vec![0x18, 1]].concat());
    (0..depth).fold(field(TEXT, b"abc").repeat(n / 5), |body, _| entry(&body))
}
/// Inputs of about `n` bytes that a parser might handle badly.
fn shapes(n: usize) -> Vec<(&'static str, Vec<u8>)> {
    let mut group = vec![0x7b];
    group.extend(field(TEXT, b"abc").repeat(n / 5));
    group.push(0x7c);
    let map = |n: usize, body: &dyn Fn(u32) -> Vec<u8>| -> Vec<u8> {
        (0..n as u32).flat_map(|i| field(MAP, &body(i))).collect()
    };
    let key = |i: u32| vec![8, i as u8 | 128, (i >> 7) as u8 | 128, (i >> 14) as u8];
    let odd = |i: u32| [&key(i)[..], &[0x18, 1]].concat();
    vec![
        ("one string", field(TEXT, &vec![b'x'; n])),
        ("one name", field(NAME, &vec![b'x'; n])),
        ("many names", field(NAME, b"abcdefgh").repeat(n / 10)),
        ("empty children", [KID, 0].repeat(n / 2)),
        ("the same child", field(CHILD, &[TEXT, 1, 65]).repeat(n / 5)),
        ("one list", field(NUMS, &[0x81, 1].repeat(n / 2))),
        ("many lists", [NUMS, 1, 5].repeat(n / 3)),
        ("unknown fields", field(UNKNOWN, b"abc").repeat(n / 5)),
        ("far apart", [UNKNOWN, 0, TEXT, 0].repeat(n / 4)),
        ("unknown group", group),
        ("map", map(n / 6, &key)),
        ("map with one key", map(n / 6, &|_| key(1))),
        ("unknown entries", map(n / 8, &odd)),
        ("deep unknown entries", deep_entries(20, n)),
        ("deep string", nested(99, field(TEXT, &vec![b'x'; n]))),
        ("deep names", nested(99, field(NAME, b"abc").repeat(n / 5))),
    ]
}

/// The message without help from its input, whose form may differ: a part may
/// end in it, and a list or a child may come in pieces.
fn rewritten(message: &Message) -> Vec<u8> {
    let mut message = message.clone();
    let t = message.table();
    let (_, m) = message.edit();
    // SAFETY: the message is unique.
    unsafe { forget_input(m, t) };
    message.encode().unwrap()
}
/// The shortest of a few runs: other programs only add time.
fn fastest(mut work: impl FnMut()) -> Duration {
    let one = |_| {
        let start = Instant::now();
        work();
        start.elapsed()
    };
    (0..5).map(one).min().unwrap()
}

/// Eight times the input takes about eight times as long. The larger message may
/// also need new memory from the system, which takes up to 250 ns for a byte of
/// input. Anything quadratic takes 64 times as long, which is seconds.
#[test]
#[cfg_attr(miri, ignore = "measures time")]
fn time_is_linear_in_the_input() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    // Every byte in a part of its own, with empty parts between them. Parts
    // near the length where the parser starts to join. And whole input.
    for length in [1, 40, 1100, usize::MAX] {
        let n = if length == 1 { 16 << 10 } else { 128 << 10 };
        for ((name, small), (_, large)) in shapes(n).into_iter().zip(shapes(n * 8)) {
            let time = |wire: &[u8]| {
                let mut parts = Vec::new();
                for part in wire.chunks(length) {
                    parts.push(Bytes::copy_from_slice(part));
                    if length == 1 {
                        parts.push(Bytes::new());
                    }
                }
                let read = || Message::parse_pinned(t, parts.clone(), Options::default()).unwrap();
                let mut message = read();
                let whole = Message::parse(t, wire, Options::default()).unwrap();
                assert!(rewritten(&message) == rewritten(&whole), "{name}");
                let read = fastest(|| drop(read()));
                let (_, m) = message.edit();
                // SAFETY: the message is unique, and lives during the calls.
                let write = unsafe {
                    forget_input(m, t);
                    fastest(|| {
                        for split in [64, usize::MAX] {
                            let segments = to_segments(m, t, split).unwrap();
                            std::hint::black_box(segments.iter().count());
                        }
                        let _ = append(m, t, &mut Vec::new());
                        encoded_len(m, t).unwrap();
                    })
                };
                (read, write)
            };
            let faults = Duration::from_nanos(250 * large.len() as u64);
            let (small, large) = (time(&small), time(&large));
            let slow = |a: Duration, b: Duration| b > a * 32 + faults;
            assert!(
                !slow(small.0, large.0) && !slow(small.1, large.1),
                "{name} in parts of {length}: {small:?} {large:?}"
            );
        }
    }
}

#[test]
fn memory_stays_in_the_budget() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let n = if cfg!(miri) { 60 } else { 60_000 };
    engine_each(|| {
        for (name, wire) in shapes(n) {
            let full = Message::parse(t, &wire, Options::default()).unwrap();
            let (full, encoded) = (full.held(), rewritten(&full));
            let mut failed = 0;
            let mut limit = 0;
            while limit < full * 2 {
                let options = Options {
                    budget: Some(limit),
                    ..Options::default()
                };
                let parts: Vec<Bytes> = wire.chunks(700).map(Bytes::copy_from_slice).collect();
                for result in [
                    Message::parse(t, &wire, options),
                    Message::parse_pinned(t, parts, options),
                ] {
                    match result {
                        Ok(message) => {
                            let held = message.held();
                            assert!(held <= limit + 256, "{name}: {held} of {limit}");
                            assert!(rewritten(&message) == encoded);
                        }
                        Err(failure) => {
                            assert_eq!(failure, Failure::Memory, "{name}");
                            failed += 1;
                        }
                    }
                }
                limit = if cfg!(miri) { limit * 2 } else { limit * 5 / 4 } + 100;
            }
            assert!(failed > 0, "{name}");
        }
    });
}
/// Two bytes make a whole message. That is accepted, as in upb, unless there is
/// a budget.
#[test]
#[cfg_attr(miri, ignore = "needs much memory")]
fn large_types_need_a_budget() {
    let fields = (1..1000).map(|i| FieldSpec::new(i, Type::Double, Label::Optional));
    let mut fields: Vec<_> = fields.collect();
    fields[0] = FieldSpec::new(1, Type::Message(0), Label::Repeated);
    let set = TableSet::new(&[MessageSpec { fields }]).unwrap();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let wire = [0x0a, 0].repeat(20_000);
    let parse = |budget: Option<usize>| {
        let options = Options {
            budget,
            ..Options::default()
        };
        Message::parse(t, &wire, options).map(|message| message.held())
    };
    let held = parse(None).unwrap();
    assert!(held > 20_000 * 8000, "{held}");
    assert!(parse(Some(held)).unwrap() <= held);
    assert_eq!(parse(Some(64 << 20)), Err(Failure::Memory));
}

/// Nested up to the limit and beyond, on a small stack.
#[test]
fn depth_and_stack_are_bounded() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let work = move || {
        let mut rng = Rng(3);
        for (depth, want) in [
            (99, Ok(())),
            (100, Ok(())),
            (101, Err(Failure::Depth)),
            (if cfg!(miri) { 150 } else { 5000 }, Err(Failure::Depth)),
        ] {
            let groups = |start: u8, end: u8| [vec![start; depth], vec![end; depth]].concat();
            for wire in [
                nested(depth, vec![]),
                groups(GROUP, GROUP + 1),
                groups(0x7b, 0x7c),
            ] {
                let result = parse_all(&mut rng, t, &wire, |mut message| {
                    assert!(message.encode().unwrap() == wire);
                    let (_, m) = message.edit();
                    // SAFETY: the message is unique.
                    unsafe { forget_input(m, t) };
                    assert!(message.encode().unwrap() == wire);
                    assert!(message.deep_clone().encode().unwrap() == wire);
                });
                assert_eq!(result, want, "{depth} {:02x?}", &wire[..4]);
            }
        }
        // A long run of fields must not use stack either: tail calls end
        // somewhere, whatever the compiler makes of them.
        let wire = [TEXT, 0, KID, 0].repeat(if cfg!(miri) { 50 } else { 100_000 });
        parse_all(&mut rng, t, &wire, |_| {}).unwrap();
    };
    // 100 levels of the encoder need most of it. Debug builds use much more.
    let size = if cfg!(debug_assertions) { 1024 } else { 96 };
    let thread = std::thread::Builder::new().stack_size(size << 10);
    thread.spawn(work).unwrap().join().unwrap();
}

/// A program can nest deeper than the wire allows.
#[test]
fn messages_that_are_too_deep_do_not_encode() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let child = Slot::of(t, 1);
    let mut message = Message::new(t);
    let (h, mut m) = message.edit();
    for depth in 1..=if cfg!(miri) { 120 } else { 3000 } {
        // SAFETY: the message is unique.
        unsafe { m = node::child_mut(h, m, child, t) };
        if depth == 100 {
            assert_eq!(message.encode().unwrap(), nested(100, vec![]));
        }
    }
    assert_eq!(message.encode(), Err(Failure::Depth));
    let mut out = vec![1, 2, 3];
    // SAFETY: the message is live.
    unsafe {
        assert_eq!(append(message.root(), t, &mut out), Err(Failure::Depth));
        assert_eq!(encoded_len(message.root(), t), Err(Failure::Depth));
        assert!(to_segments(message.root(), t, 100).is_err());
    }
    assert_eq!(out, [1, 2, 3]);
    drop(message.deep_clone());
}

#[test]
fn first_sizes_are_learned_slowly_and_capped() {
    let hints = Hints::new();
    // SAFETY: the block is fresh, and freed at the end.
    let parsed = |room: usize, used: usize| unsafe {
        let h = Header::block(64, 100, room);
        Header::root(h).cast::<u64>().write(0);
        Header::alloc(h, used);
        hints.learn_parse(h, 64, 100);
        Header::free(h);
        hints.parse_room(100)
    };
    let first = parsed(64, 3000);
    assert!((3000..3300).contains(&first), "{first}");
    assert_eq!(
        parsed(first, 100),
        first,
        "one small message changes nothing"
    );
    let mut room = first;
    for _ in 0..if cfg!(miri) { 200 } else { 1000 } {
        room = parsed(room, 100);
    }
    assert!(room < 600, "{room}");
    assert!(parsed(room, 10 << 20) <= 64 << 10);
    assert!(hints.parse_room(10_000) >= 4096, "other sizes are separate");
}
