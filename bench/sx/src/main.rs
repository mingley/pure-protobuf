//! Owned-message codec adapter for SX's bench/grpc/run-codec.sh.
use pbrs::{Parse, Serialize};
use prost::Message;
use std::{
    env, fs,
    hint::black_box,
    path::PathBuf,
    time::{Duration, Instant},
};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/bench.rs"));
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/bench.rs"));
}

fn batch(n: u64, mut operation: impl FnMut()) -> Duration {
    let start = Instant::now();
    for _ in 0..n {
        operation();
    }
    start.elapsed()
}

// Use the SX batch duration and number of samples for both implementations.
fn measure(name: &str, shape: &str, op: &str, bytes: usize, mut operation: impl FnMut()) {
    let mut n = 1;
    loop {
        let elapsed = batch(n, &mut operation);
        if elapsed >= Duration::from_millis(20) {
            n = ((n as u128 * 100_000_000 / elapsed.as_nanos()) as u64).max(1);
            break;
        }
        n *= 2;
    }
    let mut times: [f64; 15] =
        std::array::from_fn(|_| batch(n, &mut operation).as_nanos() as f64 / n as f64);
    times.sort_by(f64::total_cmp);
    println!(
        r#"{{"impl":"{name}","shape":"{shape}","op":"{op}","ns":{:.2},"min_ns":{:.2},"bytes":{bytes},"n":{n}}}"#,
        times[7], times[0],
    );
}

fn codec<T>(
    name: &str,
    shape: &str,
    input: &[u8],
    parse: impl Fn(&[u8]) -> T,
    encode: impl Fn(&T, &mut Vec<u8>),
) {
    measure(name, shape, "decode", input.len(), || {
        black_box(parse(black_box(input)));
    });
    let message = parse(input);
    let mut output = Vec::with_capacity(input.len());
    measure(name, shape, "encode", input.len(), || {
        output.clear();
        encode(black_box(&message), &mut output);
        black_box(&output);
    });
    assert_eq!(output, input, "{name} {shape} changed the wire bytes");
}

fn check<T: Parse + Serialize, R: Message + Default>(bytes: &[u8]) -> (T, R) {
    let mut output = Vec::with_capacity(bytes.len());
    let pbrs = T::parse(bytes).unwrap();
    pbrs.encode(&mut output).unwrap();
    assert_eq!(output, bytes, "pbrs round trip");
    let prost = R::decode(output.as_slice()).unwrap();
    output.clear();
    prost.encode(&mut output).unwrap();
    assert_eq!(output, bytes, "Prost round trip");
    (pbrs, prost)
}

// Warm encode can reuse packed bytes without ever iterating the fields.
// Check lengths, order and values independently of the timed checksums.
fn check_packed(numbers: &[u8], large: &[u8]) {
    let (p, r) = check::<native::Numbers, peer::Numbers>(numbers);
    assert!(p.counts().iter().eq(r.counts));
    assert!(p.deltas().iter().eq(r.deltas));
    assert!(p.ids().iter().eq(r.ids));
    assert!(
        p.values()
            .iter()
            .map(f64::to_bits)
            .eq(r.values.into_iter().map(f64::to_bits))
    );

    let (p, r) = check::<native::Large, peer::Large>(large);
    assert_eq!(p.records().len(), r.records.len());
    for (record, reference) in p.records().iter().zip(r.records) {
        assert!(record.counts().iter().eq(reference.counts));
    }
}

// A validated packed payload can still be encoded. Force every value to
// be read in a separate control, without changing either SX operation.
fn sum(values: impl Iterator<Item = u64>) -> u64 {
    values.fold(0, u64::wrapping_add)
}

fn packed<T: Parse, R: Message + Default>(
    shape: &str,
    bytes: &[u8],
    run: Option<bool>,
    native: impl Fn(T) -> u64,
    peer: impl Fn(R) -> u64,
) {
    let pbrs = |input: &[u8]| native(T::parse(input).unwrap());
    let prost = |input: &[u8]| peer(R::decode(input).unwrap());
    assert_eq!(pbrs(bytes), prost(bytes), "{shape} packed values");
    match run {
        None => (),
        Some(true) => measure("prost", shape, "decode_packed", bytes.len(), || {
            black_box(prost(black_box(bytes)));
        }),
        Some(false) => measure("pbrs", shape, "decode_packed", bytes.len(), || {
            black_box(pbrs(black_box(bytes)));
        }),
    }
}

fn main() {
    let mut args = env::args_os().skip(1);
    let path = PathBuf::from(args.next().expect("pass SX's codec/data directory"));
    let flags: Vec<_> = args.collect();
    let check_only = flags.iter().any(|f| f == "--check");
    let prost = flags.iter().any(|f| f == "--prost");
    let control = flags.iter().any(|f| f == "--packed");
    assert_eq!(
        flags.len(),
        check_only as usize + prost as usize + control as usize,
        "expected [--check] [--prost] [--packed]"
    );

    // Complete preflight before reporting even the first timing.
    #[allow(
        clippy::disallowed_methods,
        reason = "synchronous fixture reads before timing"
    )]
    let load = |name: &str, size: usize| {
        let bytes = fs::read(path.join(format!("{name}.pb"))).unwrap();
        assert_eq!(bytes.len(), size, "{name} fixture length");
        bytes
    };
    let small = load("small", 54);
    let nested = load("nested", 223);
    let numbers = load("numbers", 3672);
    let strings = load("strings", 4523);
    let large = load("large", 114754);
    check::<native::Small, peer::Small>(&small);
    check::<native::Nested, peer::Nested>(&nested);
    check::<native::Strings, peer::Strings>(&strings);
    check_packed(&numbers, &large);

    let run = (control && !check_only).then_some(prost);
    packed(
        "numbers",
        &numbers,
        run,
        |m: native::Numbers| {
            sum(m.counts().iter())
                .wrapping_add(sum(m.deltas().iter().map(|x| x as u64)))
                .wrapping_add(sum(m.values().iter().map(f64::to_bits)))
                .wrapping_add(sum(m.ids().iter().map(u64::from)))
        },
        |m: peer::Numbers| {
            sum(m.counts.iter().copied())
                .wrapping_add(sum(m.deltas.iter().map(|&x| x as u64)))
                .wrapping_add(sum(m.values.iter().map(|x| x.to_bits())))
                .wrapping_add(sum(m.ids.iter().copied().map(u64::from)))
        },
    );
    packed(
        "large",
        &large,
        run,
        |m: native::Large| {
            sum(m
                .records()
                .iter()
                .map(|r| sum(r.counts().iter().map(u64::from))))
        },
        |m: peer::Large| {
            sum(m
                .records
                .iter()
                .map(|r| sum(r.counts.iter().copied().map(u64::from))))
        },
    );
    if control || check_only {
        return;
    }
    macro_rules! compare {
        ($ty:ident, $input:ident) => {
            if prost {
                codec(
                    "prost",
                    stringify!($input),
                    &$input,
                    |b| peer::$ty::decode(b).unwrap(),
                    |m, dst| m.encode(dst).unwrap(),
                );
            } else {
                codec(
                    "pbrs",
                    stringify!($input),
                    &$input,
                    |b| native::$ty::parse(b).unwrap(),
                    |m, dst| m.encode(dst).unwrap(),
                );
            }
        };
    }
    compare!(Small, small);
    compare!(Nested, nested);
    compare!(Numbers, numbers);
    compare!(Strings, strings);
    compare!(Large, large);
}

#[cfg(test)]
mod tests {
    use super::*;
    const NUMBERS: &[u8] = include_bytes!(concat!(env!("SX_GRPC_DIR"), "/codec/data/numbers.pb"));
    const LARGE: &[u8] = include_bytes!(concat!(env!("SX_GRPC_DIR"), "/codec/data/large.pb"));

    #[test]
    fn packed_values_preserve_record_boundaries_order_and_float_bits() {
        check_packed(NUMBERS, LARGE);
    }

    #[test]
    fn both_decoders_reject_truncated_packed_payloads() {
        let truncated = &NUMBERS[..NUMBERS.len() - 1];
        assert!(native::Numbers::parse(truncated).is_err());
        assert!(peer::Numbers::decode(truncated).is_err());
    }

    #[test]
    fn nested_labels_keep_the_inline_boundary_across_merged_children() {
        let mut initial = peer::Nested::default();
        let left = initial.left.get_or_insert_default();
        left.id = 7;
        left.label = "old".into();
        left.leaf.get_or_insert_default().x = -3;
        for n in [23, 24] {
            let label = format!("{}é", "x".repeat(n - 2));
            let branch = peer::Branch {
                label: label.clone(),
                ..Default::default()
            };
            // These 25- and 26-byte children straddle the short-window guard.
            assert_eq!(branch.encoded_len(), n + 2);
            let mut wire = initial.encode_to_vec();
            peer::Nested {
                left: Some(branch.clone()),
                children: vec![branch],
                ..Default::default()
            }
            .encode(&mut wire)
            .unwrap();
            let frame = pbrs::rt::Bytes::from(wire);
            let expected = peer::Nested::decode(frame.as_ref())
                .unwrap()
                .encode_to_vec();
            let parsed = native::Nested::parse_bytes(frame.clone()).unwrap();
            let offsets: Vec<_> = frame
                .windows(n)
                .enumerate()
                .filter_map(|(i, bytes)| (bytes == label.as_bytes()).then_some(i))
                .collect();
            assert_eq!(offsets.len(), 2);
            let child = parsed.children().get(0).unwrap();
            let pointers = [
                parsed.left().label().as_bytes().as_ptr(),
                child.label().as_bytes().as_ptr(),
            ];
            for (ptr, offset) in pointers.into_iter().zip(offsets) {
                assert_eq!(ptr == frame[offset..].as_ptr(), n == 24);
                let mut bad = frame.to_vec();
                bad[offset + n - 1] = 0xff;
                assert!(peer::Nested::decode(bad.as_slice()).is_err());
                assert!(native::Nested::parse(&bad).is_err());
                assert!(native::Nested::parse_bytes(bad.into()).is_err());
            }
            assert_eq!(
                native::Nested::parse(&frame).unwrap().serialize().unwrap(),
                expected
            );
            drop(frame);
            // The replacement label must coexist with the first occurrence's id and leaf.
            assert_eq!(parsed.serialize().unwrap(), expected);
        }
    }
}
