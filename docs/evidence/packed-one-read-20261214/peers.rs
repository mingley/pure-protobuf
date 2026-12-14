//! Check generated integer getters against the Google results from peers.py.
use pbrs::gencode::TestAllTypesProto3 as Message;
use pbrs::rt::Bytes;
use pbrs::{Parse, Serialize};

#[test]
fn packed_integer_fields_match_google() {
    let cases = std::fs::read_to_string(std::env::var_os("PBRS_PACKED_ORACLE").unwrap()).unwrap();
    assert_eq!(cases.lines().count(), 6 * 256);
    for (index, line) in cases.lines().enumerate() {
        let field = 75 + index / 256;
        let tag = (field << 3) | 2;
        let wire = [128 | (tag & 127) as u8, (tag >> 7) as u8, 1, index as u8];
        for result in [
            Message::parse(&wire),
            Message::parse_bytes(Bytes::copy_from_slice(&wire)),
        ] {
            if line == "error" {
                assert!(result.is_err(), "accepted {wire:?}");
                continue;
            }
            let message = result.unwrap();
            let expected = line.parse::<i128>().unwrap();
            let values = match field {
                75 => message.packed_int32().iter().map(i128::from).eq([expected]),
                76 => message.packed_int64().iter().map(i128::from).eq([expected]),
                77 => message
                    .packed_uint32()
                    .iter()
                    .map(i128::from)
                    .eq([expected]),
                78 => message
                    .packed_uint64()
                    .iter()
                    .map(i128::from)
                    .eq([expected]),
                79 => message
                    .packed_sint32()
                    .iter()
                    .map(i128::from)
                    .eq([expected]),
                80 => message
                    .packed_sint64()
                    .iter()
                    .map(i128::from)
                    .eq([expected]),
                _ => unreachable!(),
            };
            assert!(values, "wrong value for {wire:?}");
            assert_eq!(message.serialize().unwrap(), wire);
        }
    }
}
