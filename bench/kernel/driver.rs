use protobuf::{Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused, clippy::wrong_self_convention)]
mod generated {
    include!(env!("BATCH_RS"));
}
use generated::Batch;

#[cfg(feature = "count")]
mod count;

fn scan(msg: &Batch) -> u64 {
    let bytes = |v: &[u8]| v.len() as u64 + v.iter().map(|&b| b as u64).sum::<u64>();
    let mut sum = bytes(msg.single());
    for value in msg.values() {
        sum += 1 + bytes(value);
    }
    for label in msg.labels() {
        sum += 1 + bytes(label.as_bytes());
    }
    sum
}

#[cfg(not(feature = "count"))]
fn cpu_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes exactly one timespec to this live buffer.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) },
        0
    );
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

fn measure(n: usize, work: impl Fn()) {
    let batch = || {
        for _ in 0..n {
            work();
        }
    };
    for _ in 0..16 {
        batch();
    }
    #[cfg(feature = "count")]
    count::report(batch);
    #[cfg(not(feature = "count"))]
    {
        let mut samples = [0; 256];
        let start = cpu_ns();
        for sample in &mut samples {
            let wall = std::time::Instant::now();
            batch();
            *sample = wall.elapsed().as_nanos();
        }
        let cpu = cpu_ns() - start;
        samples.sort_unstable();
        println!("{cpu} {} {}", samples[127], samples[253]);
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "Synchronous CLI loads fixtures before measurement"
)]
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let wire = std::fs::read(&args[2]).unwrap();
    let expected = std::fs::read(&args[3]).unwrap();
    let n = args[4].parse().unwrap();
    let checksum: u64 = args[5].parse().unwrap();
    let source = Batch::parse(&wire).unwrap();
    for value in [&source, &source.clone()] {
        assert_eq!(value.serialized_len(), expected.len());
        assert_eq!(value.serialize().unwrap(), expected);
        assert_eq!(scan(value), checksum);
    }
    // Use a fresh, unvisited source so validation cannot warm a lazy field.
    let source = Batch::parse(&wire).unwrap();
    let parse = || Batch::parse(black_box(wire.as_slice())).unwrap();
    let copy = || black_box(&source).clone();
    match args[1].as_str() {
        "parse" => measure(n, || {
            black_box(&parse());
        }),
        "clone" => measure(n, || {
            black_box(&copy());
        }),
        "scan" => measure(n, || {
            black_box(scan(black_box(&source)));
        }),
        "parse_scan" => measure(n, || {
            black_box(scan(&parse()));
        }),
        "clone_scan" => measure(n, || {
            black_box(scan(&copy()));
        }),
        "encode" => measure(n, || {
            black_box(black_box(&source).serialize().unwrap());
        }),
        _ => panic!("unknown operation"),
    }
}
