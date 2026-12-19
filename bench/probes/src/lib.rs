//! Wall-clock diagnostics for the HelloRequest string field.

use pbrs::rt::{decode_tag, read_len_span, LazyStr, Wire};
use pbrs::{ClearAndParse, Parse, Serialize};
use prost::Message;
use protobuf_tonic::hello::HelloRequest;
use std::hint::black_box;
use std::time::Instant;

#[allow(dead_code, reason = "Only the request type is measured")]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/helloworld.rs"));
}

use generated::HelloRequest as ProstHello;

const SAMPLES: usize = 15;
const ITERATIONS: u32 = 40_000;

fn median_ns<R>(mut work: impl FnMut() -> R) -> f64 {
    let mut batch = |n| {
        let start = Instant::now();
        for _ in 0..n {
            black_box(work());
        }
        start.elapsed().as_secs_f64() * 1e9 / f64::from(n)
    };
    batch(ITERATIONS / 10);
    let mut samples = [0.0; SAMPLES];
    for time in &mut samples {
        *time = batch(ITERATIONS);
    }
    samples.sort_by(f64::total_cmp);
    samples[SAMPLES / 2]
}

fn fixture(name: &str) -> Vec<u8> {
    let mut request = HelloRequest::new();
    request.set_name(name);
    let wire = request.serialize().expect("pbrs encoding");
    let peer = ProstHello { name: name.into() };
    assert_eq!(wire, peer.encode_to_vec());
    assert_eq!(HelloRequest::parse(&wire).unwrap().name(), name);
    assert_eq!(ProstHello::decode(wire.as_slice()).unwrap(), peer);
    wire
}

/// Compare fresh decodes, including destruction of each message.
pub fn compare(names: &[&str]) {
    println!("Median ns per decode, {SAMPLES} samples of {ITERATIONS} iterations");
    println!("name bytes   wire bytes       pbrs      Prost");
    for name in names {
        let wire = fixture(name);
        let input = wire.as_slice();
        let pbrs = median_ns(|| HelloRequest::parse(black_box(input)).unwrap());
        let prost = median_ns(|| ProstHello::decode(black_box(input)).unwrap());
        println!(
            "{:10} {:12} {pbrs:10.1} {prost:10.1}",
            name.len(),
            wire.len()
        );
    }
}

fn string_range(input: &[u8]) -> (usize, usize) {
    let mut cursor = 0;
    let tag = decode_tag(input, &mut cursor).unwrap();
    debug_assert_eq!(tag, (1, pbrs::rt::WIRE_LEN));
    read_len_span(input, &mut cursor).unwrap()
}

/// Time overlapping components separately. Their costs cannot be added.
pub fn components(name: &str) {
    compare(&[name]);
    let wire = fixture(name);
    let input = wire.as_slice();
    let (start, end) = string_range(input);
    assert_eq!(&input[start..end], name.as_bytes());

    let mut parent = None;
    let field = LazyStr::from_parse_span(&mut parent, input, start, end).unwrap();
    assert_eq!(field.as_bytes(), name.as_bytes());
    println!("Retained parent frame  {}", parent.is_some());
    println!("Overlapping operations, median ns");

    fn report<R>(label: &str, work: impl FnMut() -> R) {
        println!("{label:27} {:9.1}", median_ns(work));
    }

    report("pbrs default", HelloRequest::default);
    report("Prost default", ProstHello::default);
    report("pbrs default and merge", || {
        let mut request = HelloRequest::default();
        request.merge_from_bytes(black_box(input)).unwrap();
        request
    });
    report("tag and length", || string_range(black_box(input)));
    report("UTF-8 validation", || {
        std::str::from_utf8(black_box(&input[start..end])).unwrap()
    });
    report("String copy", || black_box(name).to_owned());
    report("payload copy", || {
        Wire::from_slice(black_box(&input[start..end]))
    });
    report("frame copy", || Wire::from_slice(black_box(input)));
    report("checked field storage", || {
        LazyStr::from_parse_span(&mut None, black_box(input), start, end).unwrap()
    });
    report("read and store field", || {
        let data = black_box(input);
        let (s, e) = string_range(data);
        LazyStr::from_parse_span(&mut None, data, s, e).unwrap()
    });
    report("force parent copy and view", || {
        let data = black_box(input);
        let (s, e) = string_range(data);
        std::str::from_utf8(&data[s..e]).unwrap();
        LazyStr::from_span(&Wire::from_slice(data), s, e)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_and_component_inputs_match() {
        assert!(fixture("").is_empty());
        for len in [3, 23, 24, 30, 31, 127, 128, 4096] {
            let data = fixture(&"x".repeat(len));
            let (start, end) = string_range(&data);
            assert_eq!(end - start, len);
            let field = LazyStr::from_parse_span(&mut None, &data, start, end).unwrap();
            assert_eq!(field.as_bytes(), &data[start..end]);
        }
    }
}
