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
    fn initialize_c(desc: *const u8, n: usize);
    fn finish_c();
    fn verify_c(data: *const u8, len: usize);
    fn run_c(data: *const u8, len: usize, n: usize);
    fn process_ns() -> u64;
}

fn verify(data: &[u8]) {
    let m = cases::Scalars::parse(data).unwrap();
    assert_eq!((m.id(), m.seq(), m.ok(), i32::from(m.status()), m.ts(), m.lat()),
               (7, 3, true, 1, 1_700_000_000, 1.5));
    assert_eq!(m.serialize().unwrap(), data);
    assert!(cases::Scalars::parse(&[0x31, 0x05]).is_err());
    unsafe { verify_c(data.as_ptr(), data.len()); }
}

#[inline(never)]
fn run_rust(data: &[u8], n: usize) {
    for _ in 0..n {
        let message = cases::Scalars::parse(black_box(data)).unwrap();
        black_box(&message);
        drop(message);
    }
}

fn main() {
    let data: &[u8] = include_bytes!("../wire.bin");
    let descriptor = include_bytes!("../mini.txt");
    unsafe { initialize_c(descriptor.as_ptr(), descriptor.len()); }
    verify(data);
    if std::env::args().nth(1).as_deref() == Some("verify") {
        unsafe { finish_c(); }
        println!("six typed fields, exact round trips and invalid control passed");
        return;
    }
    let n = 600_000usize;
    run_rust(data, 20_000);
    unsafe { run_c(data.as_ptr(), data.len(), 20_000); }
    println!("pair,slot,implementation,iterations,cpu_ns");
    for pair in 0..8 {
        for slot in 0..2 {
            let rust = (pair + slot) % 2 == 0;
            let start = unsafe { process_ns() };
            if rust { run_rust(data, n) } else { unsafe { run_c(data.as_ptr(), data.len(), n) } }
            let elapsed = unsafe { process_ns() } - start;
            println!("{pair},{slot},{},{n},{elapsed}", if rust { "pbrs" } else { "upb" });
        }
    }
    verify(data);
    unsafe { finish_c(); }
}
