use bytes::{Bytes, BytesMut};
use pbrs::{Parse, Serialize, WireOut};
use prost::Message;
use std::hint::black_box;
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod old {
    include!("original.rs");
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod boxed {
    include!("boxed.rs");
}
include!("cpu.rs");
#[derive(Default)]
struct Segments {
    parts: Vec<Bytes>,
    inline: BytesMut,
    shared: usize,
}
impl Segments {
    fn flush(&mut self) {
        if !self.inline.is_empty() {
            self.parts.push(self.inline.split().freeze());
        }
    }
    fn total(&self) -> usize {
        self.parts.iter().map(|p| p.len()).sum::<usize>() + self.inline.len()
    }
}
impl WireOut for Segments {
    fn put_u8(&mut self, b: u8) {
        self.inline.extend_from_slice(&[b]);
    }
    fn put_slice(&mut self, s: &[u8]) {
        self.inline.extend_from_slice(s);
    }
    fn put_shared(&mut self, s: &Bytes) {
        self.flush();
        self.shared += s.len();
        self.parts.push(s.clone());
    }
    fn supports_shared(&self) -> bool {
        true
    }
}
macro_rules! native {
    ($run:ident,$m:ident) => {
        mod $run {
            use super::*;
            pub fn vec(src: &Bytes) -> usize {
                let m = $m::Envelope::parse_bytes(src.clone()).unwrap();
                black_box(m.serialize().unwrap()).len()
            }
            pub fn segments(src: &Bytes) -> Segments {
                let m = $m::Envelope::parse_bytes(src.clone()).unwrap();
                let mut out = Segments::default();
                m.encode(&mut out).unwrap();
                out
            }
            pub fn segmented(src: &Bytes) -> usize {
                let o = black_box(segments(src));
                o.total()
            }
        }
    };
}
native!(a, old);
native!(b, boxed);
#[allow(dead_code, unused)]
mod peer {
    include!("prost.rs");
}
fn prost_vec(src: &Bytes) -> usize {
    let m = peer::Envelope::decode(src.clone()).unwrap();
    black_box(m.encode_to_vec()).len()
}
fn main() {
    let original = peer::Envelope {
        meta: Some(peer::Meta {
            trace: "x".repeat(32768),
            id: 7,
            ts: 0,
        }),
        body: "body".into(),
    };
    let src = Bytes::from(original.encode_to_vec());
    for (mut result, shared) in [(a::segments(&src), true), (b::segments(&src), false)] {
        result.flush();
        assert_eq!(result.shared > 0, shared);
        let length = src.len();
        let start = src.as_ptr() as usize;
        let inside: usize = result
            .parts
            .iter()
            .filter(|b| {
                let p = b.as_ptr() as usize;
                p >= start && p + b.len() <= start + length
            })
            .map(|b| b.len())
            .sum();
        assert_eq!(inside, result.shared);
        let encoded: Vec<_> = result
            .parts
            .iter()
            .flat_map(|p| p.iter().copied())
            .collect();
        assert_eq!(encoded, src);
        assert_eq!(
            peer::Envelope::decode(encoded.as_slice()).unwrap(),
            original
        );
        eprintln!(
            "wire={} shared={} within-source={inside}",
            encoded.len(),
            result.shared
        );
    }
    let args: Vec<_> = std::env::args().collect();
    let ops: [(&str, fn(&Bytes) -> usize); 5] = [
        ("default-segments", a::segmented),
        ("boxed-segments", b::segmented),
        ("default-vec", a::vec),
        ("boxed-vec", b::vec),
        ("prost-vec", prost_vec),
    ];
    let iters: usize = args[1].parse().unwrap();
    let block: usize = args[2].parse().unwrap();
    for j in 0..5 {
        let (label, op) = ops[if block < 5 {
            (block + j) % 5
        } else {
            (block + 5 - j) % 5
        }];
        for _ in 0..32 {
            black_box(op(black_box(&src)));
        }
        #[cfg(feature = "allocations")]
        count::start();
        let start = cpu_ns();
        let mut check = 0;
        for _ in 0..iters {
            check += black_box(op(black_box(&src)));
        }
        let ns = cpu_ns() - start;
        #[cfg(feature = "allocations")]
        let (calls, bytes) = count::stop();
        #[cfg(not(feature = "allocations"))]
        let (calls, bytes) = (0, 0);
        assert_eq!(check, src.len() * iters);
        println!("{label},{iters},{ns},{calls},{bytes},{check}");
    }
}
