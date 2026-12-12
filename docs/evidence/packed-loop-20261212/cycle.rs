// replay.sh prepends the generated peers, wire oracle, clocks and allocation counters.
#[derive(Clone, Copy)]
enum Input {
    Built,
    Parsed,
    Edited,
}

fn measure<M>(
    target: &[u8],
    reuse: bool,
    sends: u32,
    updates: u32,
    prepare: impl Fn() -> M,
    size: impl Fn(&M) -> usize,
    append: impl Fn(&M, &mut Vec<u8>),
    owned: impl Fn(&M) -> Vec<u8>,
) {
    let mut out = if reuse {
        vec![0x55; target.len()]
    } else {
        Vec::new()
    };
    black_box(&mut out);
    {
        let msg = prepare();
        assert_eq!(size(&msg), target.len());
        for _ in 0..sends {
            if reuse {
                out.clear();
                append(&msg, &mut out);
                assert!(out == target);
            } else {
                assert!(owned(&msg) == target);
            }
        }
    }

    let mut lengths = 0_u64;
    let (calls0, bytes0, live0, _) = snapshot();
    reset_peak();
    let cpu = cpu_ns();
    let start = Instant::now();
    for _ in 0..updates {
        let msg = prepare();
        lengths += black_box(size(black_box(&msg))) as u64;
        for _ in 0..sends {
            if reuse {
                out.clear();
                append(black_box(&msg), black_box(&mut out));
                black_box(out.as_slice());
            } else {
                drop(black_box(owned(black_box(&msg))));
            }
        }
    }
    let wall = start.elapsed().as_nanos();
    let cpu = cpu_ns() - cpu;
    let (calls, bytes, live, peak) = snapshot();
    assert_eq!(live, live0);
    assert_eq!(lengths, target.len() as u64 * u64::from(updates));
    println!(
        "{cpu},{wall},{},{},{}",
        calls - calls0,
        bytes - bytes0,
        peak - live0
    );
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [peer, source, sink, words, sends, updates] = args.as_slice() else {
        panic!("expected peer source sink words sends updates")
    };
    let n: u32 = words.parse().unwrap();
    let sends: u32 = sends.parse().unwrap();
    let updates: u32 = updates.parse().unwrap();
    assert!(n > 0 && matches!(sends, 1 | 2 | 8) && updates > 0);
    let reuse = sink == "reuse";
    assert!(reuse || sink == "owned");
    let input = match source.as_str() {
        "built" => Input::Built,
        "parsed" => Input::Parsed,
        "edited" => Input::Edited,
        _ => panic!("unknown input"),
    };
    let wire = expected(n);
    let mut target = wire.clone();
    if matches!(input, Input::Edited) {
        target[wire.len() - 4..].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    match peer.as_str() {
        "pbrs" => measure(
            &target,
            reuse,
            sends,
            updates,
            || match input {
                Input::Built => built(black_box(n)),
                Input::Parsed => P::parse(black_box(&wire)).unwrap(),
                Input::Edited => {
                    let mut msg = P::parse(black_box(&wire)).unwrap();
                    msg.packed_fixed32_mut().set((n - 1) as usize, u32::MAX);
                    msg
                }
            },
            |m| m.serialized_len(),
            |m, out| m.encode(out).unwrap(),
            |m| m.serialize().unwrap(),
        ),
        "prost" => measure(
            &target,
            reuse,
            sends,
            updates,
            || match input {
                Input::Built => other(black_box(n)),
                Input::Parsed => R::decode(black_box(wire.as_slice())).unwrap(),
                Input::Edited => {
                    let mut msg = R::decode(black_box(wire.as_slice())).unwrap();
                    msg.packed_fixed32[(n - 1) as usize] = u32::MAX;
                    msg
                }
            },
            Message::encoded_len,
            |m, out| m.encode(out).unwrap(),
            Message::encode_to_vec,
        ),
        _ => panic!("unknown peer"),
    }
}
