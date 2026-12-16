use protobuf::{Parse, Serialize};
use std::hint::black_box;
#[allow(nonstandard_style, unused)]
mod generated {
    include!("control.u.pb.rs");
}
use generated::*;

#[inline(never)]
fn record_window<T: Parse>(wire: &[u8]) {
    let value = T::parse(black_box(wire)).unwrap();
    black_box(&value);
}

fn run<T: Parse + Serialize>(wire: &[u8]) {
    assert_eq!(T::parse(wire).unwrap().serialize().unwrap(), wire);
    for _ in 0..8 {
        record_window::<T>(wire);
    }
}

fn main() {
    assert!(Prefix::parse(&[8, 1, 42, 2, 8, 5]).is_err());
    assert!(Prefix::parse(&[42, 0, 32, 1]).is_err());
    assert!(Prefix::parse(&[42, 2, 8, 0, 32, 0, 8, 0]).is_ok());
    assert!(Children::parse(&[10, 2, 8, 7, 10, 0]).is_err());
    match std::env::args().nth(1).unwrap().as_str() {
        "leaf" => run::<Leaf>(&[8, 5]),
        "prefix" => run::<Prefix>(&[32, 5]),
        "nested" => run::<Prefix>(&[32, 5, 42, 2, 8, 6]),
        "first" => run::<Nest>(&[10, 2, 8, 6, 24, 5]),
        "absent" => run::<Nest>(&[24, 5]),
        "repeated" => run::<Children>(&[10, 2, 8, 6].repeat(32)),
        _ => unreachable!(),
    }
}
