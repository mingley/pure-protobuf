use protobuf::{Parse, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused)]
mod generated {
    include!("packed.u.pb.rs");
}
use generated::*;

#[cfg(feature = "meter")]
mod meter;
#[cfg(not(feature = "meter"))]
include!("clock.rs");

#[inline(never)]
fn record_window(source: &Batch) {
    let copy = black_box(source).clone();
    black_box(&copy);
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let parsed = Batch::parse(&data).unwrap();
    assert_eq!(parsed.serialized_len(), data.len());
    assert_eq!(parsed.serialize().unwrap(), data);
    let copy = parsed.clone();
    assert_eq!(copy.serialize().unwrap(), data);
    drop(copy);
    if args[2] == "check" {
        return;
    }
    assert_eq!(args[2], "read");
    let n = args[3].parse::<usize>().unwrap();
    let run = || {
        for _ in 0..n {
            record_window(&parsed);
        }
    };
    #[cfg(feature = "meter")]
    {
        let [calls, bytes, frees] = meter::count(run);
        println!("{calls} {bytes} {frees}");
    }
    #[cfg(not(feature = "meter"))]
    {
        if args.len() > 4 {
            run();
            return;
        }
        let mut samples = [0u64; 256];
        for _ in 0..16 {
            run();
        }
        let start = cpu_ns();
        for time in &mut samples {
            let wall = std::time::Instant::now();
            run();
            *time = wall.elapsed().as_nanos() as u64;
        }
        let cpu = cpu_ns() - start;
        samples.sort_unstable();
        println!("{} {} {}", cpu, samples[127], samples[253]);
    }
}
