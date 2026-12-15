use pbrs::{
    Parse, Serialize,
    rt::{Bytes, Wire},
};
use prost::Message;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/bench.rs"));
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/bench.rs"));
}

fn verify(input: &[u8], valid: &[String], error_end: Option<usize>) {
    let accepted = error_end.is_none();
    assert_eq!(peer::Strings::decode(input).is_ok(), accepted);
    let mut expected = vec!["seed".to_owned()];
    expected.extend_from_slice(valid);
    let canonical = peer::Strings { values: expected }.encode_to_vec();
    for shared in [false, true] {
        let parsed = if shared {
            native::Strings::parse_bytes(Bytes::copy_from_slice(input))
        } else {
            native::Strings::parse(input)
        };
        assert_eq!(parsed.is_ok(), accepted);
        let mut msg = native::Strings::new();
        msg.values_mut().push("seed");
        let mut pos = 0;
        let mut slot = shared.then(|| Wire::from_bytes(Bytes::copy_from_slice(input)));
        let result = msg.merge_inner(input, &mut slot, &mut pos, 0, true, None);
        assert_eq!(result.is_ok(), accepted);
        assert_eq!(pos, error_end.unwrap_or(input.len()));
        drop(slot);
        let mut out = Vec::new();
        msg.encode(&mut out).unwrap();
        assert_eq!(out, canonical);
        if !shared {
            let mut other = native::Strings::new();
            other.values_mut().push("seed");
            assert_eq!(other.merge_bytes(input, 0).is_ok(), accepted);
            assert_eq!(other, msg);
        }
    }
}

fn main() {
    let mut cases = 0;
    for n in [1, 2, 7, 8, 9, 37, 128] {
        for len in [0, 1, 23, 24, 25, 26, 27, 80, 127, 128, 257] {
            let mut values = vec!["x".repeat(len); n];
            if len >= 3 {
                values[n - 1].replace_range(len - 3.., "東");
            }
            let bytes = peer::Strings {
                values: values.clone(),
            }
            .encode_to_vec();
            verify(&bytes, &values, None);
            cases += 1;
            let size = bytes.len() / n;
            if len != 0 {
                let mut bad = bytes.clone();
                for i in 0..n {
                    let end = size * (i + 1);
                    bad[end - 1] = 0xff;
                    verify(&bad, &values[..i], Some(end));
                    cases += 1;
                    bad[end - 1] = bytes[end - 1];
                }
            }
            if n >= 8 && len < 128 {
                for overlong_tag in [false, true] {
                    let index = 5 * size + usize::from(!overlong_tag);
                    let mut other = bytes.clone();
                    other[index] |= 0x80;
                    other.insert(index + 1, 0);
                    verify(&other, &values, None);
                    cases += 1;
                }
            }
        }
    }
    let mut input = peer::Strings {
        values: vec!["a".to_owned(); 7],
    }
    .encode_to_vec();
    let good = vec!["a".to_owned(); 7];
    let error_end = input.len() + 3;
    input.extend_from_slice(b"\x0a\x01\xc2\x0a\x01\x80");
    verify(&input, &good, Some(error_end));
    cases += 1;
    println!("{cases} sequences verified on slice and shared input");
}
