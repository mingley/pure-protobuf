use bytes::Bytes;
use pbrs::{Parse, Serialize};
use prost::Message;
use std::{hint::black_box, time::Instant};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!("codec_cases.rs");
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/cases.rs"));
}
include!("common.rs");

fn node(depth: i32) -> peer::Node {
    peer::Node { n: depth, child: (depth > 1).then(|| Box::new(node(depth - 1))) }
}
fn native_node(message: &native::Node) -> u64 {
    let mut current = message;
    let mut total = current.n() as u64;
    while current.has_child() {
        current = current.child();
        total += current.n() as u64;
    }
    total
}
fn peer_node(message: &peer::Node) -> u64 {
    let mut current = message;
    let mut total = current.n as u64;
    while let Some(child) = current.child.as_deref() {
        current = child;
        total += current.n as u64;
    }
    total
}
fn native_envelope(message: &native::Envelope) -> u64 {
    let meta = message.meta();
    meta.id() as u64 + meta.ts() as u64 + sum(meta.trace().as_bytes()) + sum(message.body().as_bytes())
}
fn peer_envelope(message: &peer::Envelope) -> u64 {
    let meta = message.meta.as_ref().unwrap();
    meta.id as u64 + meta.ts as u64 + sum(meta.trace.as_bytes()) + sum(message.body.as_bytes())
}
fn validate() {
    // Both parsers must fail on malformed descendants at parse time.
    for wire in [vec![0x12, 1, 0x80], vec![0x12, 3, 0x12, 1, 0x80]] {
        assert!(native::Node::parse(&wire).is_err());
        assert!(native::Node::parse_bytes(Bytes::copy_from_slice(&wire)).is_err());
        assert!(peer::Node::decode(wire.as_slice()).is_err());
    }
    let utf8 = [0x0a, 3, 0x1a, 1, 0xff];
    assert!(native::Envelope::parse(&utf8).is_err());
    assert!(native::Envelope::parse_bytes(Bytes::copy_from_slice(&utf8)).is_err());
    assert!(peer::Envelope::decode(utf8.as_slice()).is_err());
    // Duplicate child messages merge; both orders retain disjoint fields.
    for wire in [vec![8, 1, 18, 2, 8, 4, 18, 4, 18, 2, 8, 6],
                 vec![8, 1, 18, 4, 18, 2, 8, 6, 18, 2, 8, 4]] {
        let expected = peer::Node::decode(wire.as_slice()).unwrap();
        for mut decoded in [native::Node::parse(&wire).unwrap(),
                            native::Node::parse_bytes(Bytes::copy_from_slice(&wire)).unwrap()] {
            assert_eq!((decoded.n(), decoded.child().n(), decoded.child().child().n()), (1, 4, 6));
            assert_eq!(peer::Node::decode(decoded.serialize().unwrap().as_slice()).unwrap(), expected);
            decoded.child_mut().set_n(9);
            let changed = peer::Node::decode(decoded.serialize().unwrap().as_slice()).unwrap();
            let changed_child = changed.child.unwrap();
            assert_eq!(changed_child.n, 9);
            assert_eq!(changed_child.child.unwrap().n, 6);
        }
    }
    // Equal scalar tags within duplicate children choose the last scalar.
    let repeated = [18, 2, 8, 4, 18, 2, 8, 3];
    assert_eq!(native::Node::parse(&repeated).unwrap().child().n(), 3);
    assert_eq!(peer::Node::decode(repeated.as_slice()).unwrap().child.unwrap().n, 3);
    // An untouched unknown child value survives a known-field mutation.
    let unknown = [18, 4, 8, 2, 24, 7];
    for mut decoded in [native::Node::parse(&unknown).unwrap(),
                        native::Node::parse_bytes(Bytes::copy_from_slice(&unknown)).unwrap()] {
        assert_eq!(decoded.child().n(), 2);
        assert_eq!(decoded.serialize().unwrap(), unknown);
        decoded.child_mut().set_n(5);
        assert_eq!(decoded.serialize().unwrap(), [18, 4, 8, 5, 24, 7]);
    }
    for message in [native::Node::parse(&[18, 0]).unwrap(),
                    native::Node::parse_bytes(Bytes::from_static(&[18, 0])).unwrap()] {
        assert!(message.has_child());
        assert_eq!(message.child().n(), 0);
        assert_eq!(message.serialize().unwrap(), [18, 0]);
    }
}
#[derive(Clone, Copy)]
struct Sample<'a> {
    label: &'a str,
    wire: &'a [u8],
    iterations: usize,
    checksum: u64,
}
fn timed<T>(sample: Sample<'_>, mut operation: impl FnMut(usize) -> T) {
    #[cfg(feature = "allocations")]
    count::start();
    let cpu_start = cpu_ns();
    let wall_start = Instant::now();
    for index in 0..sample.iterations {
        black_box(operation(black_box(index)));
    }
    let wall = wall_start.elapsed().as_nanos();
    let cpu = cpu_ns() - cpu_start;
    #[cfg(feature = "allocations")]
    let (calls, bytes) = count::stop();
    #[cfg(not(feature = "allocations"))]
    let (calls, bytes) = (0, 0);
    println!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", sample.label, sample.wire.len(),
        hash(sample.wire), sample.checksum, sample.iterations, cpu, wall, calls, bytes,
        cfg!(feature="allocations"));
}
fn parse_stage<P>(
    sample: Sample<'_>,
    mode: &str,
    parse: impl Fn() -> P,
    read: impl Fn(&P) -> u64,
    encode: impl Fn(&P) -> Vec<u8>,
) {
    match mode {
        "parse" => {
            for _ in 0..(sample.iterations / 10).max(1) { black_box(parse()); }
            timed(sample, |_| parse());
        }
        "read" => {
            let operation = || {
                let message = parse();
                black_box(read(&message));
                black_box(message);
            };
            for _ in 0..(sample.iterations / 10).max(1) { operation(); }
            timed(sample, |_| operation());
        }
        "encode" => {
            for _ in 0..(sample.iterations / 10).max(1) { black_box(encode(&parse())); }
            let fresh = (0..sample.iterations).map(|_| parse()).collect::<Vec<_>>();
            timed(sample, |index| encode(black_box(&fresh[index])));
        }
        _ => unreachable!(),
    }
}
#[allow(clippy::too_many_arguments)]
fn case<P, R>(
    name: &str, backend: &str, mode: &str, shared: bool, iters: usize, wire: &[u8],
    native_read: impl Fn(&P) -> u64, peer_read: impl Fn(&R) -> u64,
) where P: Parse + Serialize, R: Message + Default + PartialEq + std::fmt::Debug {
    let backing = Bytes::copy_from_slice(wire);
    let expected = R::decode(wire).unwrap();
    let checksum = peer_read(&expected);
    for parsed in [P::parse(wire).unwrap(), P::parse_bytes(backing.clone()).unwrap()] {
        assert_eq!(native_read(&parsed), checksum);
        assert_eq!(R::decode(parsed.serialize().unwrap().as_slice()).unwrap(), expected);
    }
    let sample = Sample { label: name, wire, iterations: iters, checksum };
    if backend == "pbrs" {
        let encode = |message: &P| message.serialize().unwrap();
        if shared {
            parse_stage(sample, mode, || P::parse_bytes(black_box(backing.clone())).unwrap(), native_read, encode);
        } else {
            parse_stage(sample, mode, || P::parse(black_box(wire)).unwrap(), native_read, encode);
        }
    } else {
        if shared {
            parse_stage(sample, mode, || R::decode(black_box(backing.clone())).unwrap(), peer_read, R::encode_to_vec);
        } else {
            parse_stage(sample, mode, || R::decode(black_box(wire)).unwrap(), peer_read, R::encode_to_vec);
        }
    }
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    validate();
    if args.len() == 1 {
        println!("child parser wire and mutation controls passed");
        return;
    }
    assert!(matches!(args[1].as_str(), "prost" | "pbrs"));
    let backend = &args[1];
    let count: usize = args[2].parse().unwrap();
    assert!(count > 0);
    let env = peer::Envelope {
        meta: Some(peer::Meta { id: 7, ts: 1_700_000_000, trace: "abc123".into() }),
        body: "hello body".into(),
    }.encode_to_vec();
    let d4 = node(4).encode_to_vec();
    let d8 = node(8).encode_to_vec();
    let scalar = node(1).encode_to_vec();
    let one_child = node(2).encode_to_vec();
    let inputs = [
        ("envelope", env.as_slice()), ("node4", d4.as_slice()), ("node8", d8.as_slice()),
        ("node2", one_child.as_slice()), ("flat", scalar.as_slice()), ("empty_child", &[18, 0][..]),
        ("duplicate_child", &[8, 1, 18, 2, 8, 4, 18, 2, 8, 3][..]),
    ];
    for (name, wire) in inputs {
        let shared_modes: &[bool] = if matches!(name, "envelope" | "node4" | "flat") { &[false, true] } else { &[false] };
        for &shared in shared_modes {
            let operations: &[&str] = if matches!(name, "envelope" | "flat") && !shared {
                &["parse", "read", "encode"]
            } else { &["parse", "read"] };
            for mode in operations {
                let label = format!("{name}-{}-{mode}", if shared { "shared" } else { "slice" });
                let iterations = if *mode == "encode" { (count / 4).max(1) } else { count };
                if name == "envelope" {
                    case(&label, backend, mode, shared, iterations, wire, native_envelope, peer_envelope);
                } else {
                    case(&label, backend, mode, shared, iterations, wire, native_node, peer_node);
                }
            }
        }
    }
}
