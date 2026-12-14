//! Verify the retained payload fallback for a custom codec.
use pbrs::rt::{Packed, PackedCodec, ParseError, VarintI32, Wire};

enum Custom {}

impl PackedCodec for Custom {
    type Elem = i32;
    const REUSE_CANONICAL_INT32: bool = true;
    fn validate(bytes: &[u8]) -> Result<(), ParseError> {
        VarintI32::validate(bytes)
    }
    fn decode(bytes: &[u8], values: &mut Vec<i32>) -> Result<(), ParseError> {
        VarintI32::decode(bytes, values)
    }
    fn encode(_: &[i32], _: &mut Vec<u8>) {}
}

#[test]
fn retained_input_with_empty_custom_encoding() {
    for bytes in [&[4][..], &[9, 0x80, 1]] {
        for window in [false, true] {
            let mut ids = Packed::<Custom>::new();
            if window {
                ids.append_wire(Wire::from_slice(bytes)).unwrap();
            } else {
                ids.append_bytes(bytes).unwrap();
            }
            assert!(!ids.iter().as_slice().is_empty());
            assert_eq!(ids.packed_bytes(), Some(bytes));
            assert_eq!(ids.packed_bytes(), Some(bytes));
        }
    }
}
