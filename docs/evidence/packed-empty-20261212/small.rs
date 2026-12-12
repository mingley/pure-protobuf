// Additional modes for PK-14b. The original CLI still checks first writes.
fn fixture(case: &str, first: u32) -> Vec<u8> {
    let mut wire = Vec::new();
    if matches!(case, "cold" | "mixed" | "edit-mixed") {
        // Packed int64, field 76, values 0 and 129.
        wire.extend([0xe2, 4, 3, 0, 0x81, 1]);
    }
    if !matches!(case, "empty" | "cleared" | "cold") {
        let mut fixed = expected(if case == "wide" { 256 } else { 16 });
        let start = fixed.len() - if case == "wide" { 1024 } else { 64 };
        fixed[start..start + 4].copy_from_slice(&first.to_le_bytes());
        wire.extend(fixed);
    }
    if matches!(case, "mixed" | "edit-mixed") {
        wire.extend([0xb2, 5, 16]); // double, field 86
        wire.extend(0.5f64.to_le_bytes());
        wire.extend((-0.0f64).to_le_bytes());
    }
    wire
}

fn batches(
    expected: &[Vec<u8>; 2],
    reuse: bool,
    rounds: u32,
    mut send: impl FnMut(&mut Vec<u8>, u32),
) {
    const BATCH: usize = 64;
    let mut buffers: [Vec<u8>; BATCH] = std::array::from_fn(|_| {
        if reuse {
            vec![0x55; expected[0].len()]
        } else {
            Vec::new()
        }
    });
    let mut totals = Totals::default();
    for round in 0..=rounds {
        for buf in &mut buffers {
            if reuse {
                buf.clear();
            } else {
                *buf = Vec::new();
            }
        }
        totals.write(|| {
            for (i, buf) in buffers.iter_mut().enumerate() {
                send(buf, (i % 2) as u32);
            }
        });
        for (i, buf) in buffers.iter().enumerate() {
            assert_eq!(*buf, expected[i % 2]);
        }
        if round == 0 {
            totals = Totals::default();
        }
    }
    println!(
        "{},{},{},{}",
        totals.cpu, totals.wall, totals.calls, totals.bytes
    );
}

fn small(args: &[String]) {
    let [peer, case, sink, rounds] = args else {
        panic!("bad arguments")
    };
    let case = case.as_str();
    assert!(matches!(
        case,
        "empty" | "cleared" | "cold" | "one" | "wide" | "mixed" | "edit" | "edit-mixed"
    ));
    let edit = matches!(case, "edit" | "edit-mixed");
    let reuse = sink == "reuse";
    assert!(reuse || sink == "owned");
    let rounds: u32 = rounds.parse().unwrap();
    assert!(rounds > 0);
    let outputs = [fixture(case, 0), fixture(case, u32::from(edit))];
    match peer.as_str() {
        "pbrs" => {
            let mut msg = P::parse(&outputs[0]).unwrap();
            if case == "cleared" {
                msg.set_packed_int32([1]);
                msg.packed_int32_mut().clear();
            }
            batches(&outputs, reuse, rounds, |out, first| {
                let m = black_box(&mut msg);
                if edit {
                    m.packed_fixed32_mut().set(0, black_box(first));
                }
                if reuse {
                    m.encode(out).unwrap();
                } else {
                    *out = m.serialize().unwrap();
                }
            });
        }
        "prost" => {
            let mut msg = R::decode(outputs[0].as_slice()).unwrap();
            if case == "cleared" {
                msg.packed_int32.push(1);
                msg.packed_int32.clear();
            }
            batches(&outputs, reuse, rounds, |out, first| {
                let m = black_box(&mut msg);
                if edit {
                    m.packed_fixed32[0] = black_box(first);
                }
                if reuse {
                    m.encode(out).unwrap();
                } else {
                    *out = m.encode_to_vec();
                }
            });
        }
        _ => panic!("unknown peer"),
    }
}
