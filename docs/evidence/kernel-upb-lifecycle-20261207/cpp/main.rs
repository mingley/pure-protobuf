use protobuf::{Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused, clippy::all)]
mod cases {
    mod generated {
        include!("cases.rs");
    }
    pub use generated::*;
}

extern "C" {
    fn verify_cpp(data: *const u8, len: i32) -> bool;
    fn run_cpp(data: *const u8, len: i32, n: u64) -> u64;
    fn clock_ns(process_cpu: i32) -> u64;
}

fn verify(wire: &[u8]) {
    let m = cases::Scalars::parse(wire).unwrap();
    assert_eq!(
        (
            m.id(),
            m.seq(),
            m.ok(),
            i32::from(m.status()),
            m.ts(),
            m.lat()
        ),
        (7, 3, true, 1, 1_700_000_000, 1.5)
    );
    assert_eq!(m.serialize().unwrap(), wire);
    assert!(cases::Scalars::parse(&[0x31, 0x05]).is_err());
    assert!(unsafe { verify_cpp(wire.as_ptr(), wire.len() as i32) });
}

#[inline(never)]
fn run_rust(wire: &[u8], n: u64) -> u64 {
    let mut sum: u64 = 0;
    for _ in 0..n {
        let m = cases::Scalars::parse(black_box(wire)).unwrap();
        let digest = m.id() as u64
            ^ ((m.seq() as u64) << 8)
            ^ ((m.ok() as u64) << 16)
            ^ ((i32::from(m.status()) as u64) << 24)
            ^ (m.ts() as u64)
            ^ m.lat().to_bits();
        sum = sum.wrapping_add(digest);
    }
    sum
}

fn main() {
    let wire = include_bytes!("../wire.bin");
    verify(wire);
    let peer = std::env::args().nth(1).unwrap();
    if peer == "verify" {
        return;
    }
    let run = |n| match peer.as_str() {
        "cpp" => unsafe { run_cpp(wire.as_ptr(), wire.len() as i32, n) },
        "pbrs" => run_rust(wire, n),
        _ => panic!("unknown peer"),
    };
    let digest = 7_u64 ^ (3 << 8) ^ (1 << 16) ^ (1 << 24) ^ 1_700_000_000 ^ 1.5_f64.to_bits();
    assert_eq!(run(20_000), digest.wrapping_mul(20_000));
    let n = 600_000;
    let wall_start = unsafe { clock_ns(0) };
    let cpu_start = unsafe { clock_ns(1) };
    let sum = run(n);
    let cpu = unsafe { clock_ns(1) } - cpu_start;
    let wall = unsafe { clock_ns(0) } - wall_start;
    assert_eq!(sum, digest.wrapping_mul(n));
    verify(wire);
    println!("{n},{cpu},{wall},{sum}");
}
