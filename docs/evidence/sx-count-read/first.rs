// The PK-33j consumer provides the generated modules and matching timer windows.
use pbrs::rt::{PackedCodec, VarintU32};
use std::{cell::RefCell, sync::OnceLock};

fn input_for(raw: &[u8], case: &str) -> Vec<u8> {
    let Some((kind, len)) = case.split_once('-') else {
        return earlier_input(raw, case);
    };
    if !matches!(kind, "small" | "mixed") {
        return earlier_input(raw, case);
    }
    let n: usize = len.parse().unwrap();
    assert!((4..=9).contains(&n));
    let mut m = peer::Large::decode(raw).unwrap();
    m.records.truncate(64);
    m.blob.clear();
    for (j, r) in m.records.iter_mut().enumerate() {
        *r = peer::Record::default();
        r.counts = (0..n)
            .map(|i| {
                let value = ((17 * j + i) % 128) as u32;
                if kind == "mixed" && (i + j) % 2 == 0 {
                    value + 128
                } else {
                    value
                }
            })
            .collect();
    }
    m.encode_to_vec()
}

fn check_special() {
    for payload in [
        &[1, 2, 3, 4, 5][..],
        &[1, 2, 3, 4, 0x85, 0],
        &[1, 2, 3, 4, 0x80, 0x80, 0x80, 0x80, 16], // 2^32
        &[0xff, 0xff, 0xff, 0xff, 15, 0, 1, 2, 3],
    ] {
        let mut wire = Vec::new();
        field(5, payload, &mut wire);
        let expected = peer::Record::decode(&wire[..]).unwrap();
        let bytes = expected.encode_to_vec();
        for mut r in [
            native::Record::parse(&wire).unwrap(),
            native::Record::parse_bytes(Bytes::copy_from_slice(&wire)).unwrap(),
        ] {
            let clone = r.clone();
            let start = std::sync::Barrier::new(3);
            std::thread::scope(|scope| {
                for _ in 0..2 {
                    scope.spawn(|| {
                        start.wait();
                        for _ in 0..16 {
                            assert!(r.counts().iter().eq(expected.counts.iter().copied()));
                            let mut out = Vec::new();
                            r.encode(&mut out).unwrap();
                            assert_eq!(out, bytes);
                        }
                    });
                }
                start.wait();
            });
            r.counts_mut().push(99);
            assert!(clone.counts().iter().eq(expected.counts.iter().copied()));
            assert!(
                r.counts()
                    .iter()
                    .eq(expected.counts.iter().copied().chain([99]))
            );
            let mut out = Vec::new();
            clone.encode(&mut out).unwrap();
            assert_eq!(out, bytes);
        }
    }
    for payload in [&[1, 2, 3, 4, 5, 128][..], &[128; 11]] {
        let mut input = vec![42, 2, 1, 2];
        field(5, payload, &mut input);
        let b = Bytes::copy_from_slice(&input);
        assert!(native::Record::parse(&input).is_err());
        assert!(native::Record::parse_bytes(b.clone()).is_err());
        assert!(peer::Record::decode(&input[..]).is_err());
        assert!(peer::Record::decode(b).is_err());
    }
}

#[cfg(feature = "allocations")]
fn histogram(raw: &[u8]) {
    for shared in [false, true] {
        let owner = shared.then(|| Bytes::copy_from_slice(raw));
        let m = native::Large::parse_input(raw, owner.as_ref());
        drop(owner);
        let peer = peer::Large::decode(raw).unwrap();
        let mut hist = std::collections::BTreeMap::new();
        for (record, expected) in m.records().iter().zip(&peer.records) {
            let mut payload = Vec::new();
            VarintU32::encode(&expected.counts, &mut payload);
            count::start();
            let ok = record.counts().iter().eq(expected.counts.iter().copied());
            let (calls, bytes) = count::stop();
            let freed = count::FREED.load(std::sync::atomic::Ordering::SeqCst);
            assert!(ok);
            count::start();
            let again = record.counts().iter().eq(expected.counts.iter().copied());
            assert_eq!(count::stop(), (0, 0));
            assert!(again);
            let key = (
                expected.counts.len(),
                payload.len(),
                calls,
                bytes,
                bytes - freed,
            );
            *hist.entry(key).or_insert(0) += 1;
        }
        let src = if shared { "shared" } else { "slice" };
        for ((len, size, calls, bytes, retained), n) in hist {
            println!("{src} {len} {size} {calls} {bytes} {retained} {n}");
        }
    }
}

fn components(raw: &[u8], op: &str, n: usize) {
    let m = peer::Large::decode(raw).unwrap();
    let payloads: Vec<_> = m
        .records
        .iter()
        .map(|r| {
            let mut buf = Vec::new();
            VarintU32::encode(&r.counts, &mut buf);
            let mut out = Vec::new();
            VarintU32::decode(&buf, &mut out).unwrap();
            assert_eq!(out, r.counts);
            (buf, out.capacity())
        })
        .collect();
    match op {
        "fresh" | "reserved" => sample(
            n,
            1,
            || {
                let out: Vec<_> = payloads
                    .iter()
                    .map(|p| {
                        if op == "reserved" {
                            Vec::with_capacity(p.1)
                        } else {
                            Vec::new()
                        }
                    })
                    .collect();
                RefCell::new(out)
            },
            |outputs| {
                let mut outputs = outputs.borrow_mut();
                for ((buf, _), dest) in payloads.iter().zip(outputs.iter_mut()) {
                    VarintU32::decode(black_box(buf), dest).unwrap();
                }
                black_box(outputs.as_slice());
            },
        ),
        "cold" | "warm" => sample(
            n,
            1,
            || {
                (0..payloads.len())
                    .map(|_| {
                        if op == "warm" {
                            OnceLock::from(Vec::<u32>::new())
                        } else {
                            OnceLock::new()
                        }
                    })
                    .collect::<Vec<_>>()
            },
            |cells| {
                for c in cells {
                    black_box(c.get_or_init(Vec::new));
                }
            },
        ),
        _ => panic!("unknown component"),
    }
}

pub fn dispatch() {
    let args: Vec<_> = env::args().collect();
    let raw = fs::read(PathBuf::from(&args[1]).join("large.pb")).unwrap();
    match args[2].as_str() {
        "check" => {
            run();
            check_special();
            for len in 4..=9 {
                for kind in ["small", "mixed"] {
                    verify(&raw, &format!("{kind}-{len}"));
                }
            }
            println!(
                "record {} large {} packed {}",
                size_of::<native::Record>(),
                size_of::<native::Large>(),
                size_of::<pbrs::rt::PackedU32>()
            );
        }
        #[cfg(feature = "allocations")]
        "hist" => histogram(&raw),
        "parts" => components(&raw, &args[3], args[4].parse().unwrap()),
        _ => {
            drop(raw);
            run()
        }
    }
}
