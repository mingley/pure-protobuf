use bytes::Bytes;
use pbrs::{ClearAndParse, Parse, Serialize};
use prost::Message;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod base {
    include!("base/codec_cases.rs");
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod direct {
    include!("direct/codec_cases.rs");
}
#[allow(dead_code, unused)]
mod peer {
    include!("prost.rs");
}
include!("cpu.rs");

struct Fixture {
    name: &'static str,
    wire: Bytes,
    env: bool,
    sum: u64,
}
fn node_sum(n: i32, present: bool, child: i32) -> u64 {
    n as u64 + u64::from(present) * 100 + child as u64
}
fn env_sum(len: usize, present: bool, id: i64) -> u64 {
    len as u64 * 100 + u64::from(present) + id as u64 * 10
}
fn sub(number: u8, data: &[u8]) -> Vec<u8> {
    let mut w = vec![number * 8 + 2];
    prost::encoding::encode_varint(data.len() as u64, &mut w);
    w.extend(data);
    w
}
fn fixtures() -> Vec<Fixture> {
    let mut fs = Vec::new();
    let nodes = [
        ("flat", vec![8, 1], node_sum(1, false, 0)),
        ("empty", vec![18, 0], node_sum(0, true, 0)),
        ("empty-twice", vec![18, 0, 18, 0], node_sum(0, true, 0)),
        ("one", vec![8, 1, 18, 2, 8, 3], node_sum(1, true, 3)),
        (
            "empty-first",
            vec![8, 1, 18, 0, 18, 2, 8, 3],
            node_sum(1, true, 3),
        ),
        (
            "empty-last",
            vec![8, 1, 18, 2, 8, 3, 18, 0],
            node_sum(1, true, 3),
        ),
        (
            "duplicate",
            vec![8, 1, 18, 2, 8, 4, 18, 2, 8, 3],
            node_sum(1, true, 3),
        ),
    ];
    for (name, wire, sum) in nodes {
        fs.push(Fixture {
            name,
            wire: wire.into(),
            env: false,
            sum,
        });
    }
    let mut deep = vec![8, 8];
    for n in (1..8).rev() {
        let mut p = vec![8, n];
        p.extend(sub(2, &deep));
        deep = p;
    }
    fs.push(Fixture {
        name: "depth-eight",
        wire: deep.into(),
        env: false,
        sum: node_sum(1, true, 2),
    });
    for (n, names) in [
        (
            8,
            [
                "short-body",
                "short-empty-first",
                "short-empty-last",
                "short-child",
            ],
        ),
        (
            4096,
            ["4k-body", "4k-empty-first", "4k-empty-last", "4k-child"],
        ),
        (
            65536,
            ["64k-body", "64k-empty-first", "64k-empty-last", "64k-child"],
        ),
    ] {
        let body = sub(2, &vec![b'x'; n]);
        let empty = sub(1, &[]);
        let child = sub(1, &[8, 7]);
        let cases = [
            body.clone(),
            [empty.clone(), body.clone()].concat(),
            [body.clone(), empty].concat(),
            [child, body].concat(),
        ];
        for (i, (name, wire)) in names.into_iter().zip(cases).enumerate() {
            fs.push(Fixture {
                name,
                wire: wire.into(),
                env: true,
                sum: env_sum(n, i != 0, if i == 3 { 7 } else { 0 }),
            });
        }
    }
    fs
}
type Op = fn(&Fixture, bool) -> u64;
macro_rules! native {
    ($name:ident,$module:ident) => {
        mod $name {
            use super::*;
            pub fn run(f: &Fixture, shared: bool) -> u64 {
                if f.env {
                    let m = if shared {
                        $module::Envelope::parse_bytes(f.wire.clone())
                    } else {
                        $module::Envelope::parse(&f.wire)
                    }
                    .unwrap();
                    env_sum(m.body().as_bytes().len(), m.has_meta(), m.meta().id())
                } else {
                    let m = if shared {
                        $module::Node::parse_bytes(f.wire.clone())
                    } else {
                        $module::Node::parse(&f.wire)
                    }
                    .unwrap();
                    node_sum(
                        m.n(),
                        m.has_child(),
                        if m.has_child() { m.child().n() } else { 0 },
                    )
                }
            }
            pub fn encoded(f: &Fixture, shared: bool) -> Vec<u8> {
                if f.env {
                    let m = if shared {
                        $module::Envelope::parse_bytes(f.wire.clone())
                    } else {
                        $module::Envelope::parse(&f.wire)
                    }
                    .unwrap();
                    m.serialize().unwrap()
                } else {
                    let m = if shared {
                        $module::Node::parse_bytes(f.wire.clone())
                    } else {
                        $module::Node::parse(&f.wire)
                    }
                    .unwrap();
                    m.serialize().unwrap()
                }
            }
            pub fn edges() {
                for (depth, ok) in [(99, true), (100, false), (101, false)] {
                    let mut m = $module::Node::new();
                    let mut pos = 0;
                    let mut w = None;
                    assert_eq!(
                        m.merge_inner(&[18, 0], &mut w, &mut pos, depth, true, None)
                            .is_ok(),
                        ok
                    );
                    if ok {
                        assert!(m.has_child());
                    }
                }
                for src in [
                    &[18, 0, 18, 3, 8, 3, 8][..],
                    &[18, 2, 8, 7, 18, 3, 8, 3, 8][..],
                ] {
                    let mut m = $module::Node::new();
                    assert!(m.merge_from_bytes(src).is_err());
                    assert!(m.has_child());
                    assert_eq!(m.child().n(), 3);
                }
                let mut m = $module::Node::new();
                let mut pos = 0;
                let mut w = Some(pbrs::rt::Wire::from_slice(&[18, 2, 8, 9]));
                m.merge_inner(&[18, 2, 8, 4], &mut w, &mut pos, 0, true, None)
                    .unwrap();
                assert_eq!(m.child().n(), 9);
                let mut m = $module::Node::new();
                let mut pos = 0;
                let mut w = Some(pbrs::rt::Wire::from_slice(&[18, 2, 0, 0]));
                assert!(
                    m.merge_inner(&[18, 2, 8, 4], &mut w, &mut pos, 0, true, None)
                        .is_err()
                );
                let mut unknown = sub(2, &[8, 7, 24, 9]);
                unknown.extend([18, 0]);
                let m = $module::Node::parse(&unknown).unwrap();
                assert_eq!(m.child().n(), 7);
                assert!(m.serialize().unwrap().windows(2).any(|x| x == [24, 9]));
            }
        }
    };
}
native!(shipping, base);
native!(trial, direct);
fn prost_run(f: &Fixture, shared: bool) -> u64 {
    if f.env {
        let m = if shared {
            peer::Envelope::decode(f.wire.clone())
        } else {
            peer::Envelope::decode(f.wire.as_ref())
        }
        .unwrap();
        env_sum(
            m.body.len(),
            m.meta.is_some(),
            m.meta.as_ref().map_or(0, |x| x.id),
        )
    } else {
        let m = if shared {
            peer::Node::decode(f.wire.clone())
        } else {
            peer::Node::decode(f.wire.as_ref())
        }
        .unwrap();
        node_sum(m.n, m.child.is_some(), m.child.as_ref().map_or(0, |c| c.n))
    }
}
fn verify(fs: &[Fixture]) {
    shipping::edges();
    trial::edges();
    for f in fs {
        for shared in [false, true] {
            for op in [shipping::run as Op, trial::run, prost_run] {
                assert_eq!(op(f, shared), f.sum, "{}", f.name);
            }
            let b = shipping::encoded(f, shared);
            let t = trial::encoded(f, shared);
            assert_eq!(b, t);
            if f.env {
                let peer = peer::Envelope::decode(f.wire.as_ref()).unwrap();
                assert_eq!(peer::Envelope::decode(b.as_slice()).unwrap(), peer);
                assert_eq!(b, peer.encode_to_vec());
            } else {
                let peer = peer::Node::decode(f.wire.as_ref()).unwrap();
                assert_eq!(peer::Node::decode(b.as_slice()).unwrap(), peer);
                assert_eq!(b, peer.encode_to_vec());
            }
        }
    }
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let fs = fixtures();
    verify(&fs);
    if args[1] == "verify" {
        println!(
            "verified {} original and roundtripped messages through slice and shared input; invalid partial merges, retained source, unknown and recursion checks passed",
            fs.len()
        );
        return;
    }
    let scale: usize = args[1].parse().unwrap();
    let block: usize = args[2].parse().unwrap();
    let ops = [
        ("base", shipping::run as Op),
        ("trial", trial::run as Op),
        ("prost", prost_run as Op),
    ];
    for i in 0..fs.len() {
        let f = &fs[(block + i) % fs.len()];
        let loops = if f.wire.len() > 16384 {
            scale / 32
        } else if f.wire.len() > 256 {
            scale / 4
        } else {
            scale
        };
        for shared in [false, true] {
            for j in 0..3 {
                let idx = if block >= 3 {
                    (block + 3 - j) % 3
                } else {
                    (block + j) % 3
                };
                let (name, op) = ops[idx];
                for _ in 0..(loops / 10).max(1) {
                    black_box(op(black_box(f), shared));
                }
                #[cfg(feature = "allocations")]
                count::start();
                let start = cpu_ns();
                let mut checksum = 0u64;
                for _ in 0..loops {
                    checksum += black_box(op(black_box(f), shared));
                }
                let ns = cpu_ns() - start;
                #[cfg(feature = "allocations")]
                let (calls, bytes) = count::stop();
                #[cfg(not(feature = "allocations"))]
                let (calls, bytes) = (0, 0);
                assert_eq!(checksum, f.sum * loops as u64);
                println!(
                    "{},{},{name},{loops},{ns},{calls},{bytes},{checksum}",
                    f.name,
                    if shared { "shared" } else { "slice" }
                );
            }
        }
    }
}
