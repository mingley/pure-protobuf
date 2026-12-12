// replay.sh prepends the PK-14b peers, wire oracle, clocks and allocator.
#[derive(Clone, Copy)]
enum Input {
    Built,
    Parsed,
    Edited,
}

fn measure<M>(
    wire: &[u8],
    rounds: u32,
    reuse: bool,
    preflight: bool,
    prepare: impl Fn() -> M,
    size: impl Fn(&M) -> usize,
    encode: impl Fn(&M, &mut Vec<u8>) -> Option<Vec<u8>>,
) {
    // One preflight, one first write, one repeat, then six more repeats.
    let mut phases: [Totals; 5] = std::array::from_fn(|_| Totals::default());
    let mut out = if reuse {
        vec![0x55; wire.len()]
    } else {
        vec![]
    };
    black_box(&mut out);
    for round in 0..=rounds {
        let msg = phases[0].write(&prepare);
        if preflight {
            assert_eq!(phases[1].write(|| size(black_box(&msg))), wire.len());
        }
        for write in 0..if preflight { 8 } else { 1 } {
            let phase = match write {
                0 => 2,
                1 => 3,
                _ => 4,
            };
            out.clear();
            let new = phases[phase].write(|| encode(black_box(&msg), black_box(&mut out)));
            assert_eq!(new.is_none(), reuse);
            assert!(new.as_ref().unwrap_or(&out) == wire);
        }
        if round == 0 {
            phases = std::array::from_fn(|_| Totals::default());
        }
    }
    for t in phases {
        println!("{},{},{},{}", t.cpu, t.wall, t.calls, t.bytes);
    }
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["check"] {
        return check();
    }
    let [peer, source, sink, mode, words, rounds] = args.as_slice() else {
        panic!("expected peer source sink mode words rounds")
    };
    let n: u32 = words.parse().unwrap();
    let rounds = rounds.parse().unwrap();
    assert!(n > 0 && rounds > 0);
    let reuse = sink == "reuse";
    let preflight = mode == "size";
    assert!(reuse || sink == "owned");
    assert!(preflight || mode == "direct");
    let input = match source.as_str() {
        "built" => Input::Built,
        "parsed" => Input::Parsed,
        "edited" => Input::Edited,
        _ => panic!("unknown input"),
    };
    let wire = expected(n);
    let mut target = wire.clone();
    if matches!(input, Input::Edited) {
        let offset = wire.len() - 4;
        target[offset..].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    match peer.as_str() {
        "pbrs" => measure(
            &target,
            rounds,
            reuse,
            preflight,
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
            |m, out| {
                if reuse {
                    m.encode(out).unwrap();
                    None
                } else {
                    Some(m.serialize().unwrap())
                }
            },
        ),
        "prost" => measure(
            &target,
            rounds,
            reuse,
            preflight,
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
            |m, out| {
                if reuse {
                    m.encode(out).unwrap();
                    None
                } else {
                    Some(m.encode_to_vec())
                }
            },
        ),
        _ => panic!("unknown peer"),
    }
}
