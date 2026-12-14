//! Compare the generated slice and shared parsers with the oracle file from peers.py.
use pbrs::gencode::TestAllTypesProto3;
use pbrs::rt::Bytes;
use pbrs::{Parse, Serialize};

#[test]
fn one_byte_then_another_run() {
    let path = std::env::var_os("PBRS_PACKED_ORACLE").unwrap();
    let cases = std::fs::read_to_string(path).unwrap();
    assert_eq!(cases.lines().count(), 256);
    for (byte, line) in (0..=u8::MAX).zip(cases.lines()) {
        let mut input = vec![0xda, 4, 1, byte];
        input.extend([0x9a, 5, 4, 1, 0, 0, 0, 0xda, 4, 1, 9]);
        let slice = TestAllTypesProto3::parse(&input);
        let shared = TestAllTypesProto3::parse_bytes(Bytes::from(input));
        for result in [slice, shared] {
            if line == "error" {
                assert!(result.is_err(), "accepted {byte}");
            } else {
                let message = result.unwrap();
                let expected: Vec<_> = line
                    .as_bytes()
                    .chunks_exact(2)
                    .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                    .collect();
                assert_eq!(message.serialize().unwrap(), expected);
                assert!(message.packed_int32().iter().eq([i32::from(byte), 9]));
                assert!(message.packed_sfixed32().iter().eq([1]));
            }
        }
    }
}
