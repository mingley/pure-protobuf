//! Compare the generated slice and shared parsers with the oracle file from peers.py.
use pbrs::gencode::TestAllTypesProto3;
use pbrs::rt::Bytes;
use pbrs::{Parse, Serialize};

#[test]
fn every_two_byte_prefix_before_a_sibling() {
    let path = std::env::var_os("PBRS_PACKED_ORACLE").unwrap();
    let cases = std::fs::read_to_string(path).unwrap();
    assert_eq!(cases.lines().count(), 65_536);
    for (pair, line) in (0..=u16::MAX).zip(cases.lines()) {
        let [a, b] = pair.to_be_bytes();
        let mut input = vec![0xda, 4, 2, a, b];
        input.extend([0x9a, 5, 4, 1, 0, 0, 0, 0xda, 4, 1, 9]);
        let slice = TestAllTypesProto3::parse(&input);
        let shared = TestAllTypesProto3::parse_bytes(Bytes::from(input));
        for result in [slice, shared] {
            if line == "error" {
                assert!(result.is_err(), "accepted {a}, {b}");
            } else {
                let message = result.unwrap();
                let expected: Vec<_> = line
                    .as_bytes()
                    .chunks_exact(2)
                    .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                    .collect();
                assert_eq!(message.serialize().unwrap(), expected, "{a}, {b}");
                let ids = message.packed_int32();
                if a < 128 {
                    assert!(ids.iter().eq([i32::from(a), i32::from(b), 9]));
                } else {
                    assert!(ids.iter().eq([i32::from(a & 127) + 128 * i32::from(b), 9]));
                }
                assert!(message.packed_sfixed32().iter().eq([1]));
            }
        }
    }
}
