// Standalone generated consumer. It never instantiates a setter.
use pbrs::Parse;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod p {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
}

fn main() {
    let wire: &[u8] = black_box(&[0x32, 1, 1]);
    let source = p::Rpc32::parse(wire).unwrap();
    for _ in 0..20_000 {
        let unread = black_box(&source).clone();
        drop(black_box(unread));
        let current = p::Rpc32::parse(black_box(wire)).unwrap();
        assert!(black_box(&current).ids().iter().eq([1]));
        let copy = black_box(current.clone());
        drop(current);
        assert!(black_box(&copy).ids().iter().eq([1]));
    }
}
