// Diagnostic for canonical Batch.longs only. No input mutation in the measured loop.
use protobuf::{Parse, Serialize, rt as wire, runtime::FieldKind};
use std::{hint::black_box, mem::size_of};
#[allow(nonstandard_style, unused)]
mod generated {
    include!("packed.u.pb.rs");
}
use generated::*;
#[cfg(feature = "meter")]
mod meter;
#[cfg(not(feature = "meter"))]
include!("clock.rs");
include!("kernel_methods.rs");

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Generated,
    Slots,
    Pairs,
    Padded,
    Dense,
    Contiguous,
    Whole,
}

const MODES: [Mode; 7] = [
    Mode::Generated,
    Mode::Slots,
    Mode::Pairs,
    Mode::Padded,
    Mode::Dense,
    Mode::Contiguous,
    Mode::Whole,
];

struct Input {
    parsed: Batch,
    canonical: Vec<u8>,
    slots: Vec<FieldKind>,
    padded: Vec<[u64; 2]>,
    dense: Vec<u64>,
    le: Vec<[u8; 8]>,
}

impl Input {
    fn new(canonical: Vec<u8>) -> Self {
        let parsed = Batch::parse(&canonical).unwrap();
        assert_eq!(parsed.serialize().unwrap(), canonical);
        assert_eq!(parsed.serialized_len(), canonical.len());
        let dense: Vec<u64> = parsed.longs().iter().collect();
        assert!(!dense.is_empty());
        assert_eq!(size_of::<FieldKind>(), size_of::<[u64; 2]>());
        let slots = dense.iter().copied().map(FieldKind::U64).collect();
        let padded = dense.iter().map(|&word| [0, word]).collect();
        let le = dense.iter().copied().map(u64::to_le_bytes).collect();
        Self { parsed, canonical, slots, padded, dense, le }
    }
}

#[inline(never)]
fn fill(data: &Input, mode: Mode, out: &mut Vec<u8>) {
    if mode == Mode::Slots {
        encode_fixed_packed(FixedPacking::Bits64, 3, &data.slots, out);
        return;
    }
    let len = 8 * data.dense.len() as u64;
    if out.capacity() == 0 {
        out.reserve(delimited_len(3, len).max(16) as usize);
    }
    if mode == Mode::Whole {
        out.extend_from_slice(&data.canonical);
        return;
    }
    wire::encode_len_header(out, 3, len);
    match mode {
        Mode::Pairs => append_fixed64_pairs(&data.slots, out),
        Mode::Padded => out.extend(data.padded.iter().flat_map(|word| word[1].to_le_bytes())),
        Mode::Dense => out.extend(data.dense.iter().copied().flat_map(u64::to_le_bytes)),
        Mode::Contiguous => out.extend_from_slice(data.le.as_flattened()),
        _ => unreachable!(),
    }
}

#[inline(never)]
fn record_window(data: &Input, mode: Mode, reuse: bool, scratch: &mut Vec<u8>) -> usize {
    let data = black_box(data);
    if mode == Mode::Generated {
        return black_box(data.parsed.serialize().unwrap()).len();
    }
    let mut fresh = Vec::new();
    let out = if reuse { scratch } else { &mut fresh };
    out.clear();
    fill(data, mode, out);
    black_box(out.as_slice()).len()
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let input = Input::new(std::fs::read(&args[1]).unwrap());
    let size = input.canonical.len();
    for mode in MODES.into_iter().skip(1) {
        for mut out in [Vec::new(), Vec::with_capacity(size)] {
            fill(&input, mode, &mut out);
            assert_eq!(out, input.canonical, "{mode:?}");
        }
    }
    if args[2] == "check" {
        return;
    }
    let mode = MODES.into_iter().find(|m| format!("{m:?}") == args[2]).unwrap();
    let reuse = args[3] == "reuse";
    assert!(args[3] == "fresh" || reuse);
    assert!(!reuse || mode != Mode::Generated);
    let n = args[4].parse::<usize>().unwrap();
    let mut scratch = if reuse { Vec::with_capacity(size) } else { Vec::new() };
    let mut sum = 0;
    #[cfg(feature = "meter")]
    {
        let [requests, bytes, frees] = meter::count(|| {
            for _ in 0..n {
                sum += record_window(&input, mode, reuse, &mut scratch);
            }
        });
        println!("{requests} {bytes} {frees}");
    }
    #[cfg(not(feature = "meter"))]
    {
        for _ in 0..8192 {
            record_window(&input, mode, reuse, &mut scratch);
        }
        let start = cpu_ns();
        for _ in 0..n {
            sum += record_window(&input, mode, reuse, &mut scratch);
        }
        let elapsed = cpu_ns() - start;
        println!("{elapsed} {sum}");
    }
    assert_eq!(sum, n * size);
}
