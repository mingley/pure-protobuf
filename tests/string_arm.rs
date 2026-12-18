//! Isolate name_4kib vs blob_4kib using shipped Parse/Serialize.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests are sync; generated fixtures live in the test crate"
)]
use pbrs::gencode::{TestAllTypesProto2, TestAllTypesProto3};
use pbrs::rt::{LazyBytes, LazyStr, Wire, require_utf8};
use pbrs::{Parse, Serialize};
use std::time::Instant;

fn median_ns(samples: usize, iters: u32, mut f: impl FnMut()) -> f64 {
    let mut xs: Vec<f64> = (0..samples)
        .map(|_| {
            for _ in 0..iters / 10 {
                f();
            }
            let t = Instant::now();
            for _ in 0..iters {
                f();
                std::hint::black_box(());
            }
            t.elapsed().as_secs_f64() * 1e9 / f64::from(iters)
        })
        .collect();
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs[samples / 2]
}

#[test]
fn fourk_string_vs_bytes_parse_components() {
    let payload = vec![b'x'; 4096];
    let mut smsg = TestAllTypesProto3::new();
    smsg.set_optional_string(std::str::from_utf8(&payload).unwrap());
    let sw = Serialize::serialize(&smsg).expect("string wire");
    let mut bmsg = TestAllTypesProto3::new();
    bmsg.set_optional_bytes(payload.as_slice());
    let bw = Serialize::serialize(&bmsg).expect("bytes wire");
    assert_eq!(sw.len(), bw.len());

    let iters = 20_000u32;
    let samples = 7usize;
    let parse_s = median_ns(samples, iters, || {
        let _ = TestAllTypesProto3::parse(&sw).unwrap();
    });
    let parse_b = median_ns(samples, iters, || {
        let _ = TestAllTypesProto3::parse(&bw).unwrap();
    });
    let utf8 = median_ns(samples, iters, || {
        let _ = std::str::from_utf8(&payload).unwrap();
    });
    let req = median_ns(samples, iters, || {
        require_utf8(&payload).unwrap();
    });
    let ensure = median_ns(samples, iters, || {
        let mut slot = None;
        let _ = Wire::ensure(&mut slot, &sw);
    });
    let parse_span = median_ns(samples, iters, || {
        let mut slot = None;
        // skip 3-byte tag/len prefix: 0x0a 0x80 0x20, payload at 3..4099
        let _ = LazyStr::from_parse_span(&mut slot, &sw, 3, sw.len()).unwrap();
    });
    let bytes_wire = median_ns(samples, iters, || {
        let mut slot = None;
        let w = Wire::ensure(&mut slot, &bw).window(3, bw.len());
        let _ = LazyBytes::from_wire(w);
    });

    eprintln!(
        "string_arm TAT parse string={parse_s:.1} bytes={parse_b:.1} delta={:.1} utf8={utf8:.1} require_utf8={req:.1} ensure={ensure:.1} from_parse_span={parse_span:.1} bytes_from_wire={bytes_wire:.1} wire_len={}",
        parse_s - parse_b,
        sw.len()
    );
    assert!(parse_s > 0.0 && parse_b > 0.0, "shipped Parse must run");
}

#[test]
fn kernel_strings_case_roundtrip() {
    let mut m = TestAllTypesProto3::new();
    m.set_optional_string("the quick brown fox jumps over the lazy dog");
    m.set_optional_string_piece("string piece payload for encode/decode");
    m.set_optional_cord("cord-shaped string used as a singular field");
    for s in ["alpha", "beta", "gamma", "delta"] {
        m.repeated_string_mut().push(s);
    }
    let wire = Serialize::serialize(&m).expect("strings wire");
    let p = TestAllTypesProto3::parse(&wire).expect("shipped Parse");
    assert_eq!(
        p.optional_string(),
        "the quick brown fox jumps over the lazy dog"
    );
    assert_eq!(
        p.optional_string_piece(),
        "string piece payload for encode/decode"
    );
    assert_eq!(
        p.optional_cord(),
        "cord-shaped string used as a singular field"
    );
    assert_eq!(p.repeated_string().len(), 4);
    assert_eq!(p.repeated_string().get(0).unwrap(), "alpha");
    assert_eq!(p.repeated_string().get(3).unwrap(), "delta");
}

#[test]
fn checked_string_matches_utf8_at_inline_boundaries() {
    let fragments: &[&[u8]] = &[
        b"\0",
        b"\x7f",
        "é".as_bytes(),
        "€".as_bytes(),
        "🦀".as_bytes(),
        b"\x80",
        b"\xff",
        b"\xc2",
        b"\xe2\x82",
        b"\xc0\xaf",
        b"\xed\xa0\x80",
        b"\xf4\x90\x80\x80",
    ];
    for len in 1..=31u8 {
        let mut original = vec![(14 << 3) | 2, len]; // TestAllTypesProto3.optional_string
        original.resize(2 + usize::from(len), b'a');
        for fragment in fragments.iter().filter(|f| f.len() <= usize::from(len)) {
            for start in 2..=original.len() - fragment.len() {
                let mut wire = original.clone();
                wire[start..start + fragment.len()].copy_from_slice(fragment);
                let expected = std::str::from_utf8(&wire[2..]);
                // A following bytes field keeps the checked string out of
                // the near-whole-field path, including at the inline limit.
                let mut padded = wire.clone();
                padded.extend_from_slice(&[(15 << 3) | 2, 8]);
                padded.extend_from_slice(b"abcdefgh");
                for wire in [&wire, &padded] {
                    for parsed in [
                        TestAllTypesProto3::parse(wire),
                        TestAllTypesProto3::parse_bytes(wire.clone().into()),
                    ] {
                        match &expected {
                            Ok(expected) => {
                                let message = parsed.expect("valid UTF-8");
                                assert_eq!(
                                    message.optional_string().as_bytes(),
                                    expected.as_bytes()
                                );
                                assert_eq!(
                                    message.serialize().unwrap().as_slice(),
                                    wire.as_slice()
                                );
                            }
                            Err(_) => {
                                assert!(parsed.is_err(), "invalid field accepted: {wire:02x?}")
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn unchecked_strings_round_trip_across_inline_boundaries() {
    for len in [23u8, 24, 25, 26, 27, 30, 31, 80] {
        let mut input = vec![(14 << 3) | 2, len];
        input.resize(2 + usize::from(len), 0x80);
        for parsed in [
            TestAllTypesProto2::parse(&input),
            TestAllTypesProto2::parse_bytes(input.clone().into()),
        ] {
            let message = parsed.expect("proto2 permits non-UTF-8 string bytes");
            let mut copy = message.clone();
            copy.set_optional_string("changed");
            assert_eq!(copy.optional_string(), "changed");
            assert_eq!(message.optional_string().as_bytes(), &input[2..]);
            assert_eq!(message.serialize().unwrap(), input);
        }
    }
}

#[test]
fn repeated_string_helper_rejects_inconsistent_inputs() {
    let mut values = pbrs::Repeated::new();
    let input = b"\x0a\x01a".repeat(64);
    for (tag, mut pos) in [
        (0, 1),
        (11, 1),
        (130, 1),
        (10, usize::MAX),
        (10, input.len()),
    ] {
        assert!(LazyStr::merge_run(&mut values, &mut None, &input, &mut pos, tag).is_err());
        assert!(values.is_empty());
    }
    for parent in [Wire::empty(), Wire::from_slice(&b"\x0a\x01b".repeat(64))] {
        let mut pos = 1;
        assert!(LazyStr::merge_run(&mut values, &mut Some(parent), &input, &mut pos, 10).is_err());
        assert!(values.is_empty());
    }
}
