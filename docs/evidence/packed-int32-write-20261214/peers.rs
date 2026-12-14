//! Run as an integration test with PBRS_PACKED_ORACLE pointing to peers.py output.
use pbrs::gencode::TestAllTypesProto3 as Message;
use pbrs::rt::Bytes;
use pbrs::{Parse, Serialize};

fn decode(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0);
    hex.as_bytes()
        .chunks_exact(2)
        .map(|v| u8::from_str_radix(std::str::from_utf8(v).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn packed_int32_writes_match_google() {
    let path = std::env::var_os("PBRS_PACKED_ORACLE").unwrap();
    let rows = std::fs::read_to_string(path).unwrap();
    assert_eq!(rows.lines().count(), 700);
    for (index, line) in rows.lines().enumerate() {
        let [input, expected, edited]: [&str; 3] =
            line.split(':').collect::<Vec<_>>().try_into().unwrap();
        let wire = Bytes::from(decode(input));
        for result in [Message::parse(&wire), Message::parse_bytes(wire.clone())] {
            if expected == "error" {
                assert!(result.is_err(), "accepted row {index}");
            } else {
                let msg = result.unwrap();
                let canonical = decode(expected);
                assert_eq!(msg.serialize().unwrap(), canonical, "row {index}");
                assert_eq!(msg.serialized_len(), canonical.len());
                let mut copy = msg.clone();
                copy.packed_int32_mut().push(-1);
                assert_eq!(copy.serialize().unwrap(), decode(edited), "edited {index}");
                assert_eq!(msg.serialize().unwrap(), canonical, "original {index}");
            }
        }
    }
}
