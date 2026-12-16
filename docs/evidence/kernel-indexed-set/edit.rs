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

const WARM: usize = 8192;

fn value(i: usize) -> u64 {
    (i as u64) ^ 0x9e3779b97f4a7c15
}

#[inline(never)]
fn edit(batch: &mut Batch, index: usize, word: u64) {
    black_box(&mut *batch).longs_mut().set(index, word);
    black_box(&*batch);
}

#[inline(never)]
fn record_window(run: &mut dyn FnMut()) {
    run();
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let wire = std::fs::read(&args[1]).unwrap();
    let mut batch = Batch::parse(&wire).unwrap();
    assert_eq!(batch.serialize().unwrap(), wire);
    let count = args[2].parse::<usize>().unwrap();
    let op = args[3].as_str();
    let mut expected: Vec<_> = batch.longs().iter().collect();
    let size = expected.len();
    assert!(size.is_power_of_two());
    let position = op.parse::<usize>().ok();
    let index = |i| position.unwrap_or(i & (size - 1));
    let changing = position.is_some() || op == "cycle";
    if changing {
        for i in 0..WARM {
            edit(&mut batch, index(i), value(i));
            expected[index(i)] = value(i);
        }
    }
    let mut run = || match op {
        "parse" => {
            for _ in 0..count {
                black_box(Batch::parse(black_box(&wire)).unwrap());
            }
        }
        "write" => {
            for _ in 0..count {
                black_box(black_box(&batch).serialize().unwrap());
            }
        }
        "read" => {
            for _ in 0..count {
                black_box(black_box(&batch).longs().iter().fold(0, u64::wrapping_add));
            }
        }
        "push" => {
            for _ in 0..count {
                let mut next = Batch::new();
                for word in black_box(&expected) {
                    next.longs_mut().push(*word);
                }
                black_box(next);
            }
        }
        _ => {
            assert!(changing);
            for i in 0..count {
                edit(&mut batch, index(i), value(i));
            }
        }
    };
    #[cfg(feature = "meter")]
    let [requests, bytes, frees] = meter::count(|| record_window(&mut run));
    #[cfg(not(feature = "meter"))]
    let elapsed = {
        let start = cpu_ns();
        record_window(&mut run);
        cpu_ns() - start
    };
    if changing {
        for i in 0..count {
            expected[index(i)] = value(i);
        }
    }
    assert!(batch.longs().iter().eq(expected.iter().copied()));
    let out = batch.serialize().unwrap();
    assert_eq!(out.len(), wire.len());
    if let Some(target) = args.get(4) {
        std::fs::write(target, out).unwrap();
    }
    #[cfg(feature = "meter")]
    println!("{requests} {bytes} {frees}");
    #[cfg(not(feature = "meter"))]
    println!(
        "{elapsed} {}",
        expected[index(if count == 0 { WARM } else { count } - 1)]
    );
}
