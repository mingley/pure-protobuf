// replay.sh prefixes the proof consumer's allocator and process clock.
extern crate prost as prost14;
extern crate prost_types as prost_types14;

use pbrs::{Parse, Serialize, gencode::TestAllTypesProto3 as P};
use prost::Message;
use std::hint::black_box;
use std::time::Instant;

#[allow(dead_code)]
mod peer {
    include!("../../../../bench/src/peer_gen/prost14_tat.rs");
}
use peer::TestAllTypesProto3 as R;

fn built(n: u32) -> P {
    let mut message = P::new();
    message.set_packed_fixed32(0..n);
    message
}

fn other(n: u32) -> R {
    R {
        packed_fixed32: (0..n).collect(),
        ..R::default()
    }
}

fn expected(n: u32) -> Vec<u8> {
    if n == 0 {
        return vec![];
    }
    let mut wire = vec![0x8a, 5]; // field 81, wire type 2
    let mut len = n.checked_mul(4).unwrap();
    while len >= 128 {
        wire.push(len as u8 | 128);
        len >>= 7;
    }
    wire.push(len as u8);
    wire.extend((0..n).flat_map(u32::to_le_bytes));
    wire
}

fn check() {
    for n in [
        0, 1, 4, 31, 32, 4095, 4096, 250_000, 262_144, 1_250_000, 1_310_720,
    ] {
        let wire = expected(n);
        let p = built(n).serialize().unwrap();
        let r = other(n).encode_to_vec();
        assert!(p == wire && r == wire);
        let mut from_prost = P::parse(&r).unwrap();
        let mut from_pbrs = R::decode(p.as_slice()).unwrap();
        assert!(from_prost.packed_fixed32().iter().eq(0..n));
        assert!(from_pbrs.packed_fixed32.iter().copied().eq(0..n));
        assert!(from_prost.serialize().unwrap() == wire);
        if n != 0 {
            from_prost.packed_fixed32_mut().set(0, u32::MAX);
            from_pbrs.packed_fixed32[0] = u32::MAX;
            let mut out = Vec::with_capacity(wire.len());
            from_prost.encode(&mut out).unwrap();
            assert!(out != wire && out == from_pbrs.encode_to_vec());
            assert_eq!(out.len(), from_prost.serialized_len());
            assert_eq!(
                R::decode(out.as_slice()).unwrap().packed_fixed32[0],
                u32::MAX
            );
        }
        if n == 4 {
            std::fs::write("four.bin", p).unwrap();
        }
    }
    #[cfg(feature = "allocations")]
    for n in [250_000, 1_250_000] {
        // Does sizing a new field move the payload allocation out of encode?
        let message = built(n);
        let wire = expected(n);
        let mut out = Vec::with_capacity(wire.len());
        let mut size = Totals::default();
        let mut write = Totals::default();
        assert_eq!(size.write(|| message.serialized_len()), wire.len());
        write.write(|| message.encode(&mut out).unwrap());
        assert!(out == wire);
        println!(
            "n={n} size calls/bytes={}/{} then append={}/{}",
            size.calls, size.bytes, write.calls, write.bytes
        );
    }
    // Invalid field length and a truncated, otherwise aligned run.
    for wire in [[0x8a, 5, 3, 1, 2, 3], [0x8a, 5, 4, 1, 2, 3]] {
        assert!(P::parse(&wire).is_err() && R::decode(wire.as_slice()).is_err());
    }
}

#[derive(Default)]
struct Totals {
    cpu: u128,
    wall: u128,
    calls: u64,
    bytes: u64,
}

impl Totals {
    fn write<T>(&mut self, f: impl FnOnce() -> T) -> T {
        let cpu = cpu_ns();
        let start = Instant::now();
        #[cfg(feature = "allocations")]
        count::start();
        let out = black_box(f());
        #[cfg(feature = "allocations")]
        {
            let (calls, bytes) = count::stop();
            self.calls += calls;
            self.bytes += bytes;
        }
        self.wall += start.elapsed().as_nanos();
        self.cpu += cpu_ns() - cpu;
        out
    }
}

fn run<M>(
    wire: &[u8],
    pass: &str,
    reuse: bool,
    iters: u32,
    make: impl Fn() -> M,
    own: impl Fn(&M) -> Vec<u8>,
    append: impl Fn(&M, &mut Vec<u8>),
) {
    let mut totals = Totals::default();
    let mut buf = Vec::new();
    if reuse {
        buf.resize(wire.len(), 0x55);
        black_box(&buf);
    }
    // Discard the first sample. Retain its message only for repeat.
    // Fresh also times construction. First takes the message as given.
    let mut message = None;
    for i in 0..=iters {
        if pass != "repeat" {
            message = None;
        }
        if pass != "fresh" && message.is_none() {
            message = Some(make());
        }
        buf.clear();
        let out = totals.write(|| {
            let msg = black_box(message.get_or_insert_with(&make));
            if reuse {
                append(msg, black_box(&mut buf));
                None
            } else {
                Some(own(msg))
            }
        });
        assert!(out.as_ref().unwrap_or(&buf) == wire);
        if i == 0 {
            totals = Totals::default();
        }
    }
    println!(
        "{},{},{},{}",
        totals.cpu, totals.wall, totals.calls, totals.bytes
    );
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["check"] {
        check();
        return;
    }
    let [peer, source, pass, sink, n, iters] = args.as_slice() else {
        panic!("wrong args")
    };
    let n = n.parse().unwrap();
    let iters = iters.parse().unwrap();
    let wire = expected(n);
    let reuse = sink == "reuse";
    let parsed = source == "parsed";
    assert!(pass == "repeat" || pass == "first" || (pass == "fresh" && !parsed));
    assert!(reuse || sink == "owned");
    assert!(parsed || source == "built");
    assert!(iters > 0);
    match peer.as_str() {
        "pbrs" => run(
            &wire,
            pass,
            reuse,
            iters,
            || {
                if parsed {
                    P::parse(&wire).unwrap()
                } else {
                    built(n)
                }
            },
            |m| m.serialize().unwrap(),
            |m, buf| m.encode(buf).unwrap(),
        ),
        "prost" => run(
            &wire,
            pass,
            reuse,
            iters,
            || {
                if parsed {
                    R::decode(wire.as_slice()).unwrap()
                } else {
                    other(n)
                }
            },
            Message::encode_to_vec,
            |m, buf| m.encode(buf).unwrap(),
        ),
        _ => panic!("unknown peer"),
    }
}
