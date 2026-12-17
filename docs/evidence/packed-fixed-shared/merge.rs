// build.sh supplies the generated message types, process clock and allocation meter.
fn values(fixed: bool, start: u32, n: u32) -> R {
    let mut message = R::default();
    let range = start..start + n;
    if fixed {
        message.packed_fixed32 = range.collect();
    } else {
        message.packed_int64 = range.map(i64::from).collect();
    }
    message
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [peer, codec, action, words, runs, updates] = args.as_slice() else {
        panic!("expected peer codec action words runs updates")
    };
    let shared = peer.ends_with("-shared");
    let peer = peer.strip_suffix("-shared").unwrap_or(peer);
    let fixed = codec == "fixed";
    let read = action == "read";
    let edit = action == "edit";
    let write = !read && action != "parse";
    let n: u32 = words.parse().unwrap();
    let runs: u32 = runs.parse().unwrap();
    let updates: u32 = updates.parse().unwrap();
    assert!(fixed || codec == "int64");
    assert!((read && fixed) || edit || action == "parse" || action == "write" || action == "size");
    assert!(n > 0 && updates > 0 && n % runs == 0);
    let mut input = Vec::new();
    for run in 0..runs {
        values(fixed, run * (n / runs), n / runs)
            .encode(&mut input)
            .unwrap();
    }
    // Both peers receive an Arc-backed immutable Bytes handle in shared mode.
    // Charge cloning to each iteration. The slice control sees the same backing.
    let input = pbrs::rt::Bytes::from_owner(std::sync::Arc::<[u8]>::from(input));
    let mut canonical = values(fixed, 0, n);
    if edit {
        if fixed {
            canonical.packed_fixed32[n as usize - 1] = u32::MAX;
        } else {
            canonical.packed_int64[n as usize - 1] = -1;
        }
    }
    let target = canonical.encode_to_vec();
    if fixed && !edit {
        assert_eq!(target, expected(n));
    }
    let mut output = Vec::with_capacity(target.len());
    let sized_only = action == "size";

    let mut once = |verify: bool| {
        output.clear();
        if peer == "pbrs" {
            let mut msg = if shared {
                P::parse_bytes(black_box(&input).clone()).unwrap()
            } else {
                P::parse(black_box(input.as_ref())).unwrap()
            };
            if read {
                let sum: u64 = msg.packed_fixed32().iter().map(u64::from).sum();
                assert_eq!(black_box(sum), u64::from(n) * u64::from(n - 1) / 2);
            }
            if edit {
                if fixed {
                    msg.packed_fixed32_mut().set((n - 1) as usize, u32::MAX);
                } else {
                    msg.packed_int64_mut().set((n - 1) as usize, -1);
                }
            }
            if write || verify {
                let size = black_box(msg.serialized_len());
                if verify {
                    assert_eq!(size, target.len());
                }
                if !sized_only || verify {
                    msg.encode(&mut output).unwrap();
                }
            }
            black_box(&msg);
        } else {
            let mut msg = if shared {
                R::decode(black_box(&input).clone()).unwrap()
            } else {
                R::decode(black_box(input.as_ref())).unwrap()
            };
            if read {
                let sum: u64 = msg.packed_fixed32.iter().copied().map(u64::from).sum();
                assert_eq!(black_box(sum), u64::from(n) * u64::from(n - 1) / 2);
            }
            if edit {
                if fixed {
                    msg.packed_fixed32[n as usize - 1] = u32::MAX;
                } else {
                    msg.packed_int64[n as usize - 1] = -1;
                }
            }
            if write || verify {
                let size = black_box(msg.encoded_len());
                if verify {
                    assert_eq!(size, target.len());
                }
                if !sized_only || verify {
                    msg.encode(&mut output).unwrap();
                }
            }
            black_box(&msg);
        }
        if verify {
            assert_eq!(output, target);
        }
        black_box(&output);
    };
    assert!(peer == "pbrs" || peer == "prost");
    once(true);
    let (c0, b0, l0, _) = snapshot();
    reset_peak();
    let cpu = cpu_ns();
    let start = Instant::now();
    for _ in 0..updates {
        once(false);
    }
    let elapsed = start.elapsed().as_nanos();
    let used = cpu_ns() - cpu;
    let (calls, bytes, live, peak) = snapshot();
    assert_eq!(live, l0);
    println!(
        "{used},{elapsed},{},{},{}",
        calls - c0,
        bytes - b0,
        peak - l0
    );
}
