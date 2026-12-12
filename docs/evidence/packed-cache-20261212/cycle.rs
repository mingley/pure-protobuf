// Appended to the same clock, counting allocator and checked peer imports as fixed.rs.
fn cycle<M: Default>(
    words: u32,
    rounds: usize,
    owned: bool,
    set: impl Fn(&mut M, u32),
    edit: impl Fn(&mut M, u32),
    encode: impl Fn(&M, &mut Vec<u8>),
    serialize: impl Fn(&M) -> Vec<u8>,
) {
    const BATCH: usize = 64;
    let original = expected(words);
    let mut changed = original.clone();
    let last = changed.len() - 4;
    changed[last..].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut totals: [Totals; 5] = Default::default();
    let mut outputs: Vec<Vec<u8>> = (0..BATCH)
        .map(|_| Vec::with_capacity(if owned { 0 } else { original.len() }))
        .collect();
    for round in 0..=rounds {
        let mut messages: Vec<M> = (0..BATCH).map(|_| M::default()).collect();
        totals[0].write(|| {
            for m in &mut messages {
                set(black_box(m), black_box(words));
            }
        });
        for stage in [1, 2, 4] {
            if stage == 4 {
                totals[3].write(|| {
                    for m in &mut messages {
                        edit(black_box(m), black_box(words - 1));
                    }
                });
            }
            for out in &mut outputs {
                if owned {
                    *out = Vec::new();
                } else {
                    out.clear();
                }
            }
            totals[stage].write(|| {
                for (m, out) in messages.iter().zip(&mut outputs) {
                    if owned {
                        *out = serialize(black_box(m));
                    } else {
                        encode(black_box(m), black_box(out));
                    }
                }
            });
            let reference = if stage == 4 { &changed } else { &original };
            assert!(outputs.iter().all(|out| out == reference));
        }
        if round == 0 {
            totals = Default::default();
        }
    }
    for t in totals {
        println!("{},{},{},{}", t.cpu, t.wall, t.calls, t.bytes);
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [peer, n, sink, count] = args.as_slice() else {
        panic!("expected peer, words, sink and batches")
    };
    let words: u32 = n.parse().unwrap();
    let rounds: usize = count.parse().unwrap();
    assert!(words > 0 && rounds > 0 && matches!(sink.as_str(), "owned" | "reuse"));
    let owned = sink == "owned";
    match peer.as_str() {
        "pbrs" => cycle(
            words,
            rounds,
            owned,
            |m: &mut P, n| m.set_packed_fixed32(0..n),
            |m, i| m.packed_fixed32_mut().set(i as usize, u32::MAX),
            |m, out| m.encode(out).unwrap(),
            |m| m.serialize().unwrap(),
        ),
        "prost" => cycle(
            words,
            rounds,
            owned,
            |m: &mut R, n| m.packed_fixed32 = (0..n).collect(),
            |m, i| m.packed_fixed32[i as usize] = u32::MAX,
            |m, out| m.encode(out).unwrap(),
            Message::encode_to_vec,
        ),
        _ => panic!("unknown peer"),
    }
}
