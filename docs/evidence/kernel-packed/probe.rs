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
fn record_window(value: &Batch, write: bool) -> usize {
    let msg = black_box(value);
    if write {
        black_box(msg.serialize().unwrap()).len()
    } else {
        black_box(msg.serialized_len())
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let data = std::fs::read(&args[1]).unwrap();
    let value = Batch::parse(&data).unwrap();
    assert_eq!(value.serialized_len(), data.len());
    assert_eq!(value.serialize().unwrap(), data);
    if args[2] == "check" {
        return;
    }
    let write = match args[2].as_str() {
        "write" => true,
        "size" => false,
        _ => panic!("unknown operation"),
    };
    let n = args[3].parse::<usize>().unwrap();
    let mut sum = 0;
    #[cfg(feature = "meter")]
    {
        let [calls, bytes, frees] = meter::count(|| {
            for _ in 0..n {
                sum += record_window(&value, write);
            }
        });
        println!("{calls} {bytes} {frees}");
    }
    #[cfg(not(feature = "meter"))]
    {
        use std::time::Instant;
        let mut samples = Vec::with_capacity(n);
        if args.len() == 4 {
            for _ in 0..1024 {
                black_box(record_window(&value, write));
            }
        }
        let start = cpu_ns();
        for _ in 0..n {
            let t = Instant::now();
            sum += record_window(&value, write);
            samples.push(t.elapsed().as_nanos());
        }
        let cpu = cpu_ns() - start;
        samples.sort_unstable();
        println!(
            "{cpu} {} {}",
            samples[(n - 1) / 2],
            samples[(99 * n).div_ceil(100) - 1]
        );
    }
    assert_eq!(sum, n * data.len());
}
