// replay.sh supplies the generated messages, clocks, expected bytes and allocator.
fn run<M: Default>(
    shape: &str,
    words: u32,
    batches: usize,
    mut replace: impl FnMut(&mut M, &mut Vec<u32>),
    write: impl Fn(&M, &mut Vec<u8>),
) {
    const BATCH: usize = 64;
    let original = expected(words);
    let mut changed = original.clone();
    let last = changed.len() - 4;
    changed[last..].copy_from_slice(&u32::MAX.to_le_bytes());

    #[cfg(feature = "allocations")]
    if batches == 0 {
        assert_ne!(shape, "move");
        let mut out = Vec::with_capacity(original.len());
        let mut msg = M::default();
        let before = counting::snapshot().live_bytes;
        let mut results = [(0, 0, 0); 4];
        for (row, n) in results.iter_mut().zip([words, 16, 0, 16]) {
            let mut input = (0..n).collect();
            replace(&mut msg, &mut input);
            drop(input);
            let filled = counting::snapshot().live_bytes - before;
            out.clear();
            write(&msg, &mut out);
            let encoded = counting::snapshot().live_bytes - before;
            assert_eq!(out, expected(n));
            *row = (n, filled, encoded);
        }
        drop(msg);
        assert_eq!(counting::snapshot().live_bytes, before);
        for (n, filled, encoded) in results {
            println!("{n},{filled},{encoded}");
        }
        return;
    }

    assert!(batches > 0);
    let mut messages: Vec<M> = (0..BATCH).map(|_| M::default()).collect();
    let mut values: Vec<Vec<u32>> = (0..BATCH).map(|_| (0..words).collect()).collect();
    let mut outputs: Vec<Vec<u8>> = (0..BATCH)
        .map(|_| Vec::with_capacity(original.len()))
        .collect();
    let mut total = (0, 0);
    for round in 0..=batches {
        for v in &mut values {
            if shape == "move" {
                *v = (0..words).collect();
            }
            v[words as usize - 1] = if round % 2 == 0 { words - 1 } else { u32::MAX };
        }
        for out in &mut outputs {
            out.clear();
        }
        let cpu = cpu_ns();
        let start = Instant::now();
        for ((m, v), out) in messages.iter_mut().zip(&mut values).zip(&mut outputs) {
            replace(black_box(m), black_box(v));
            write(black_box(m), black_box(out));
        }
        let elapsed = start.elapsed().as_nanos();
        let used = cpu_ns() - cpu;
        if round > 0 {
            total.0 += used;
            total.1 += elapsed;
        }
        let target = if round % 2 == 0 { &original } else { &changed };
        assert!(outputs.iter().all(|out| out == target));
    }
    println!("{},{}", total.0, total.1);
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [peer, shape, words, batches] = args.as_slice() else {
        panic!("invalid arguments")
    };
    let shape = shape.as_str();
    let n: u32 = words.parse().unwrap();
    let batches: usize = batches.parse().unwrap();
    assert!(n >= 16);
    match peer.as_str() {
        "pbrs" => run(
            shape,
            n,
            batches,
            |m: &mut P, v| match shape {
                "move" => m.set_packed_fixed32(std::mem::take(v)),
                "copy" => m.set_packed_fixed32(v.iter().copied()),
                "refill" => {
                    let mut field = m.packed_fixed32_mut();
                    field.clear();
                    field.extend(v.iter().copied());
                }
                _ => panic!("unknown replacement"),
            },
            |m, out| m.encode(out).unwrap(),
        ),
        "prost" => run(
            shape,
            n,
            batches,
            |m: &mut R, v| match shape {
                "move" => m.packed_fixed32 = std::mem::take(v),
                "copy" => m.packed_fixed32 = v.to_vec(),
                "refill" => {
                    m.packed_fixed32.clear();
                    m.packed_fixed32.extend_from_slice(v);
                }
                _ => panic!("unknown replacement"),
            },
            |m, out| m.encode(out).unwrap(),
        ),
        _ => panic!("unknown peer"),
    }
}
