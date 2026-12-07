use bytes::{Bytes, BytesMut};
use pbrs::{ClearAndParse, Parse, Serialize, WireOut};
use prost::Message;
use std::{hint::black_box, time::Instant};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod default_generated {
    include!("../../inputs/base/codec_cases.rs");
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod boxed_generated {
    include!("../../inputs/boxed/codec_cases.rs");
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/cases.rs"));
}
include!("../src/common.rs");

trait Node: Sized {
    fn slice(wire: &[u8]) -> Option<Self>;
    fn shared(wire: Bytes) -> Option<Self>;
    fn root(&self) -> i32;
    fn child_ref(&self) -> Option<&Self>;
    fn change_child(&mut self, value: i32);
    fn merge_slice(&mut self, wire: &[u8]) -> bool;
    fn merge_shared(&mut self, wire: Bytes) -> bool;
    fn encoded(&self) -> Vec<u8>;
    fn all(&self) -> i32 {
        let mut total = self.root();
        let mut current = self;
        while let Some(child) = current.child_ref() {
            total += child.root();
            current = child;
        }
        total
    }
}

trait Native: Node {
    fn forward(&self) -> Segments;
    fn reported_shared_bytes(&self) -> usize;
}

macro_rules! native {
    ($ty:ty) => {
        impl Node for $ty {
            fn slice(wire: &[u8]) -> Option<Self> {
                <Self as Parse>::parse(wire).ok()
            }
            fn shared(wire: Bytes) -> Option<Self> {
                <Self as Parse>::parse_bytes(wire).ok()
            }
            fn root(&self) -> i32 {
                self.n()
            }
            fn child_ref(&self) -> Option<&Self> {
                self.has_child().then(|| self.child())
            }
            fn change_child(&mut self, value: i32) {
                self.child_mut().set_n(value);
            }
            fn merge_slice(&mut self, wire: &[u8]) -> bool {
                self.merge_from_bytes(wire).is_ok()
            }
            fn merge_shared(&mut self, wire: Bytes) -> bool {
                self.merge_from_bytes_shared(wire).is_ok()
            }
            fn encoded(&self) -> Vec<u8> {
                self.serialize().unwrap()
            }
        }
        impl Native for $ty {
            fn forward(&self) -> Segments {
                let mut sink = Segments::default();
                self.encode(&mut sink).unwrap();
                sink.flush();
                sink
            }
            fn reported_shared_bytes(&self) -> usize {
                self.shared_bytes_len()
            }
        }
    };
}
native!(default_generated::Node);
native!(boxed_generated::Node);

impl Node for peer::Node {
    fn slice(wire: &[u8]) -> Option<Self> {
        Self::decode(wire).ok()
    }
    fn shared(wire: Bytes) -> Option<Self> {
        Self::decode(wire).ok()
    }
    fn root(&self) -> i32 {
        self.n
    }
    fn child_ref(&self) -> Option<&Self> {
        self.child.as_deref()
    }
    fn change_child(&mut self, value: i32) {
        self.child.as_deref_mut().unwrap().n = value;
    }
    fn merge_slice(&mut self, wire: &[u8]) -> bool {
        self.merge(wire).is_ok()
    }
    fn merge_shared(&mut self, wire: Bytes) -> bool {
        self.merge(wire).is_ok()
    }
    fn encoded(&self) -> Vec<u8> {
        self.encode_to_vec()
    }
}

#[derive(Default)]
struct Segments {
    parts: Vec<Bytes>,
    pending: BytesMut,
    shared: usize,
}
impl Segments {
    fn flush(&mut self) {
        if !self.pending.is_empty() {
            self.parts.push(self.pending.split().freeze());
        }
    }
    fn flatten(&self) -> Vec<u8> {
        self.parts.iter().flat_map(|p| p.iter().copied()).collect()
    }
}
impl WireOut for Segments {
    fn put_u8(&mut self, value: u8) {
        self.pending.extend_from_slice(&[value]);
    }
    fn put_slice(&mut self, value: &[u8]) {
        self.pending.extend_from_slice(value);
    }
    fn put_shared(&mut self, bytes: &Bytes) {
        self.flush();
        self.parts.push(bytes.clone());
        self.shared += bytes.len();
    }
    fn supports_shared(&self) -> bool {
        true
    }
}

fn field(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut output = vec![tag];
    prost::encoding::encode_varint(payload.len() as u64, &mut output);
    output.extend_from_slice(payload);
    output
}
fn depth_wire(depth: u8) -> Vec<u8> {
    let mut wire = vec![8, 1];
    for n in 2..=depth {
        let mut parent = vec![8, n];
        parent.extend(field(18, &wire));
        wire = parent;
    }
    wire
}
struct Fixture {
    name: &'static str,
    wire: Bytes,
    expected_root: i32,
    expected_sum: i32,
    present: bool,
}
fn fixtures() -> Vec<Fixture> {
    [
        ("flat", vec![8, 1], 1, 1, false),
        ("empty-child", vec![18, 0], 0, 0, true),
        ("single", depth_wire(2), 2, 3, true),
        (
            "duplicate",
            vec![8, 1, 18, 2, 8, 4, 18, 2, 8, 3],
            1,
            4,
            true,
        ),
        ("depth8", depth_wire(8), 8, 36, true),
    ]
    .into_iter()
    .map(
        |(name, wire, expected_root, expected_sum, present)| Fixture {
            name,
            wire: wire.into(),
            expected_root,
            expected_sum,
            present,
        },
    )
    .collect()
}

fn check<N: Node>(fixtures: &[Fixture]) {
    for f in fixtures {
        let peer = peer::Node::decode(f.wire.clone()).unwrap();
        for m in [
            N::slice(&f.wire).unwrap(),
            N::shared(f.wire.clone()).unwrap(),
        ] {
            assert_eq!(m.root(), f.expected_root);
            assert_eq!(m.all(), f.expected_sum);
            assert_eq!(m.child_ref().is_some(), f.present);
            assert_eq!(peer::Node::decode(m.encoded().as_slice()).unwrap(), peer);
        }
    }
    assert!(N::slice(&[18, 1, 128]).is_none());
    for payload in [vec![18, 1, 128], vec![18, 3, 18, 1, 128]] {
        assert!(N::shared(payload.into()).is_none());
    }
}

fn check_native<N: Native>() {
    for shared in [false, true] {
        for already_read in [false, true] {
            let initial = Bytes::from_static(&[18, 4, 8, 4, 24, 7]);
            let mut m = if shared {
                N::shared(initial).unwrap()
            } else {
                N::slice(&initial).unwrap()
            };
            if already_read {
                assert_eq!(m.child_ref().unwrap().root(), 4);
            }
            let invalid = Bytes::from_static(&[18, 4, 8, 9, 18, 1]);
            assert!(
                !(if shared {
                    m.merge_shared(invalid)
                } else {
                    m.merge_slice(&invalid)
                })
            );
            assert_eq!(m.child_ref().unwrap().root(), 9);
            assert_eq!(m.encoded(), [18, 4, 8, 9, 24, 7]);
        }
    }
}

fn invoke<T>(name: &str, wire: &[u8], iterations: usize, mut work: impl FnMut(usize) -> T) {
    let warm = (iterations / 10).max(1);
    for index in 0..warm {
        black_box(work(index));
    }
    #[cfg(feature = "allocations")]
    count::start();
    let wall = Instant::now();
    let start = cpu_ns();
    for index in warm..warm + iterations {
        black_box(work(index));
    }
    let cpu = cpu_ns() - start;
    let wall = wall.elapsed().as_nanos();
    #[cfg(feature = "allocations")]
    let (requests, bytes) = count::stop();
    #[cfg(not(feature = "allocations"))]
    let (requests, bytes) = (0, 0);
    println!(
        "{name},{iterations},{cpu},{wall},{requests},{bytes},{}",
        hash(wire)
    );
}

fn regular<N: Node>(fixtures: &[Fixture], rotation: usize, iterations: usize) {
    for position in 0..fixtures.len() {
        let f = &fixtures[(position + rotation) % fixtures.len()];
        for shared in [false, true] {
            let mode = if shared { "shared" } else { "slice" };
            let parse = || {
                if shared {
                    N::shared(black_box(f.wire.clone())).unwrap()
                } else {
                    N::slice(black_box(&f.wire)).unwrap()
                }
            };
            for kind in ["parse", "parent", "read"] {
                let name = format!("{}-{mode}-{kind}", f.name);
                match kind {
                    "parse" => invoke(&name, &f.wire, iterations, |_| parse()),
                    "parent" => invoke(&name, &f.wire, iterations, |_| parse().root()),
                    _ => invoke(&name, &f.wire, iterations, |_| parse().all()),
                }
            }
        }
    }
    let initial = Bytes::from_static(&[18, 2, 8, 4]);
    let later = Bytes::from_static(&[18, 2, 8, 5]);
    let n = iterations / 4;
    for state in ["unread", "read", "mutated"] {
        for shared in [false, true] {
            let mut messages: Vec<N> = (0..n + (n / 10).max(1))
                .map(|_| {
                    let mut m = if shared {
                        N::shared(initial.clone())
                    } else {
                        N::slice(&initial)
                    }
                    .unwrap();
                    match state {
                        "read" => {
                            black_box(m.child_ref().unwrap().root());
                        }
                        "mutated" => m.change_child(7),
                        _ => (),
                    }
                    m
                })
                .collect();
            let label = format!("merge-{state}-{}", if shared { "shared" } else { "slice" });
            invoke(&label, &later, n, |index| {
                let m = &mut messages[index];
                assert!(if shared {
                    m.merge_shared(black_box(later.clone()))
                } else {
                    m.merge_slice(black_box(&later))
                });
            });
            assert!(messages.iter().all(|m| m.child_ref().unwrap().root() == 5));
        }
    }
}

fn forward<N: Native>(eager: bool, measure: bool, count: usize) {
    let mut payload = vec![8, 4];
    payload.extend(field(26, &vec![3; pbrs::rt::SHARED_SEND_THRESHOLD]));
    for duplicate in [false, true] {
        let initial = if duplicate {
            field(18, &field(18, &payload))
        } else {
            field(18, &payload)
        };
        let mut input = initial.clone();
        let canonical = if duplicate {
            input.extend(field(18, &[8, 5]));
            let mut nested = vec![8, 5];
            nested.extend(field(18, &payload));
            field(18, &nested)
        } else {
            initial
        };
        let source = Bytes::from(input);
        assert_ne!(
            peer::Node::decode(source.clone()).unwrap().encode_to_vec(),
            canonical
        );
        for shared in [false, true] {
            let parse = || {
                if shared {
                    N::shared(source.clone())
                } else {
                    N::slice(&source)
                }
                .unwrap()
            };
            let m = parse();
            let sink = m.forward();
            assert_eq!(sink.flatten(), canonical);
            let expected = if shared && !eager { payload.len() } else { 0 };
            assert_eq!(sink.shared, expected);
            assert_eq!(m.reported_shared_bytes(), expected);
            if expected != 0 {
                let begin = source.as_ptr() as usize;
                assert!(sink.parts.iter().any(|part| {
                    let address = part.as_ptr() as usize;
                    part.len() == expected
                        && address >= begin
                        && address + part.len() <= begin + source.len()
                }));
            }
            let label = format!(
                "forward-{}-{}",
                if duplicate { "duplicate" } else { "untouched" },
                if shared { "shared" } else { "slice" }
            );
            if measure {
                let n = (count / 80).max(32);
                invoke(&format!("{label}-stored"), &source, n, |_| m.forward());
                invoke(&format!("{label}-combined"), &source, n, |_| {
                    parse().forward()
                });
            } else {
                println!(
                    "{label} source={} output={} shared={}",
                    source.len(),
                    canonical.len(),
                    sink.shared
                );
            }
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let fixtures = fixtures();
    check::<default_generated::Node>(&fixtures);
    check::<boxed_generated::Node>(&fixtures);
    check::<peer::Node>(&fixtures);
    check_native::<default_generated::Node>();
    check_native::<boxed_generated::Node>();
    if args[1] == "verify" {
        forward::<default_generated::Node>(false, false, 0);
        forward::<boxed_generated::Node>(true, false, 0);
        return;
    }
    let rotation: usize = args[2].parse().unwrap();
    let n: usize = args[3].parse().unwrap();
    match args[1].as_str() {
        "default" => {
            regular::<default_generated::Node>(&fixtures, rotation, n);
            forward::<default_generated::Node>(false, true, n);
        }
        "boxed" => {
            regular::<boxed_generated::Node>(&fixtures, rotation, n);
            forward::<boxed_generated::Node>(true, true, n);
        }
        "prost" => regular::<peer::Node>(&fixtures, rotation, n),
        _ => panic!("unknown backend"),
    }
}
