// Compile with --cfg cycle for indices 0..255, or without it for index 0.
// Arguments: path/to/f3-256 fresh|held iterations [output-wire-path]
use protobuf::{Parse, RepeatedMut, Serialize};
use std::hint::black_box;

#[allow(nonstandard_style, unused)]
mod generated {
    include!("packed.u.pb.rs");
}
use generated::*;
include!("clock.rs");

const LEN: usize = 256;
const MASK: usize = if cfg!(cycle) { LEN - 1 } else { 0 };
const WARMUP: usize = 8192;

// The eight words in kernel-packed/cases.py's fixed64 fixture.
const WORDS: [u64; 8] = [
    0,
    1,
    1 << 63,
    0x7ff0_0000_0000_0000,
    0xfff0_0000_0000_0000,
    0x7ff8_abcd_ef01_2345,
    0x7ff0_0000_0012_3456,
    u64::MAX,
];

#[inline(never)]
fn fresh(batch: &mut Batch, index: usize, value: u64) {
    black_box(&mut *batch).longs_mut().set(index, value);
    black_box(&*batch);
}

#[inline(never)]
fn held(view: &mut RepeatedMut<'_, u64>, index: usize, value: u64) {
    black_box(&mut *view).set(index, value);
    black_box(&*view);
}

#[inline(always)]
fn edits(batch: &mut Batch, keep: bool, count: usize) {
    if keep {
        let mut view = batch.longs_mut();
        for i in 0..count {
            held(&mut view, i & MASK, i as u64);
        }
    } else {
        for i in 0..count {
            fresh(batch, i & MASK, i as u64);
        }
    }
}

#[inline(never)]
fn record_window(batch: &mut Batch, keep: bool, count: usize) {
    edits(batch, keep, count);
}

fn check(batch: &Batch, expected: &[u64; LEN]) {
    assert_eq!(batch.longs().len(), LEN);
    assert!(batch.longs().iter().eq(expected.iter().copied()));
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert!(matches!(args.len(), 4 | 5));
    let keep = match args[2].as_str() {
        "fresh" => false,
        "held" => true,
        _ => panic!("expected fresh or held"),
    };
    let count: usize = args[3].parse().unwrap();
    assert!(count >= LEN && count.is_multiple_of(LEN));

    let wire = std::fs::read(&args[1]).unwrap();
    let mut batch = Batch::parse(&wire).unwrap();
    let mut expected = std::array::from_fn(|i| WORDS[i % WORDS.len()]);
    check(&batch, &expected);
    assert_eq!(wire.len(), 3 + LEN * 8);
    assert_eq!(batch.serialize().unwrap(), wire);

    edits(&mut batch, keep, WARMUP);
    let start = cpu_ns();
    record_window(&mut batch, keep, count);
    let elapsed = cpu_ns() - start;

    // A whole number of cycles overwrites every slot touched by warmup.
    if cfg!(cycle) {
        expected = std::array::from_fn(|i| (count - LEN + i) as u64);
    } else {
        expected[0] = (count - 1) as u64;
    }
    check(&batch, &expected);
    let output = batch.serialize().unwrap();
    assert_eq!(output.len(), wire.len());
    check(&Batch::parse(&output).unwrap(), &expected);
    if let Some(path) = args.get(4) {
        std::fs::write(path, output).unwrap();
    }
    println!("{elapsed}");
}
