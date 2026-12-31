#![no_main]

use libfuzzer_sys::fuzz_target;
use pbrs::gencode::{TestAllTypesEdition2023, TestAllTypesProto2, TestAllTypesProto3};
use pbrs::testdata::Person;
use pbrs::{DescriptorPool, DynamicMessage, MergeFrom, MessageDescriptor, Parse, Serialize};
use std::sync::{Arc, OnceLock};

const MAX_FUZZ_INPUT_BYTES: usize = 64 * 1024; // 64 KiB

/// Generated and dynamic parsing must agree, printing must never panic, and
/// merging two inputs must equal parsing their concatenation when fields track
/// presence.
macro_rules! check_against_dynamic {
    ($ty:ty, $name:literal, $data:expr, $same_values:expr, $merges:expr) => {{
        static DESC: OnceLock<Arc<MessageDescriptor>> = OnceLock::new();
        let pool = pbrs::gencode::conformance_pool();
        let desc = DESC.get_or_init(|| pool.get_message($name).expect("conformance message"));
        let dynamic = |bytes: &[u8]| {
            DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), bytes)
        };
        let data: &[u8] = $data;
        let generated = <$ty>::parse(data);
        let reflected = dynamic(data);
        assert_eq!(
            generated.is_ok(),
            reflected.is_ok(),
            "generated and dynamic parsing disagree on {}",
            $name
        );
        if let (Ok(generated), Ok(reflected)) = (generated, reflected) {
            let bytes = generated.serialize().expect("serialize generated");
            let again = dynamic(&bytes).expect("dynamic parse of generated output");
            if $same_values {
                assert_eq!(
                    again.serialize().expect("serialize dynamic"),
                    reflected.serialize().expect("serialize dynamic"),
                    "generated and dynamic values disagree on {}",
                    $name
                );
            }
            let _ = generated.to_json();
            let _ = generated.to_text();
            let _ = format!("{generated:?}");
            let _ = reflected.to_json();
            let _ = reflected.to_text_with_unknown();

            // Where both halves are valid, merge them.
            let split = data.len() / 2;
            if let (true, Ok(mut head), Ok(tail)) = (
                $merges,
                <$ty>::parse(&data[..split]),
                <$ty>::parse(&data[split..]),
            ) {
                head.merge_from(&tail);
                let merged = head.serialize().expect("serialize merged");
                assert_eq!(
                    dynamic(&merged).expect("parse merged").serialize().unwrap(),
                    again.serialize().unwrap(),
                    "merge disagrees with concatenation on {}",
                    $name
                );
            }
        }
    }};
}

pub fn fuzz_wire(data: &[u8]) {
    let data = if data.len() > MAX_FUZZ_INPUT_BYTES {
        &data[..MAX_FUZZ_INPUT_BYTES]
    } else {
        data
    };

    // 1. Generated TestAllTypesProto3: covers all scalar types, repeated, packed, maps, oneofs
    if let Ok(msg) = TestAllTypesProto3::parse(data) {
        if let Ok(bytes) = msg.serialize() {
            let reparsed = TestAllTypesProto3::parse(&bytes);
            assert!(
                reparsed.is_ok(),
                "re-parsing serialized TestAllTypesProto3 must succeed"
            );
            if let Ok(reparsed_msg) = reparsed {
                if let Ok(re_bytes) = reparsed_msg.serialize() {
                    assert_eq!(
                        bytes, re_bytes,
                        "wire round-trip serialization must be idempotent for TestAllTypesProto3"
                    );
                }
            }
        }
    }

    // A default in the second half overwrites the first in a concatenation but
    // not in a merge, because proto3 scalars have no presence.
    check_against_dynamic!(
        TestAllTypesProto3,
        "protobuf_test_messages.proto3.TestAllTypesProto3",
        data,
        true,
        false
    );
    // Generated repeated closed enums keep unknown numbers in the field, while
    // dynamic messages move them to the unknown fields.
    check_against_dynamic!(
        TestAllTypesProto2,
        "protobuf_test_messages.proto2.TestAllTypesProto2",
        data,
        false,
        true
    );
    check_against_dynamic!(
        TestAllTypesEdition2023,
        "protobuf_test_messages.editions.TestAllTypesEdition2023",
        data,
        true,
        true
    );

    // 2. Hand-written Person: covers v4 accessor shape and nested messages
    if let Ok(msg) = Person::parse(data) {
        if let Ok(bytes) = msg.serialize() {
            let reparsed = Person::parse(&bytes);
            assert!(
                reparsed.is_ok(),
                "re-parsing serialized Person must succeed"
            );
            if let Ok(reparsed_msg) = reparsed {
                if let Ok(re_bytes) = reparsed_msg.serialize() {
                    assert_eq!(
                        bytes, re_bytes,
                        "wire round-trip serialization must be idempotent for Person"
                    );
                }
            }
        }
    }

    // 3. DynamicMessage parsing: schema-driven dynamic wire decoding
    static DYN_SETUP: OnceLock<(Arc<DescriptorPool>, Arc<MessageDescriptor>)> = OnceLock::new();
    let (pool, desc) = DYN_SETUP.get_or_init(|| {
        let pool = pbrs::gencode::conformance_pool();
        let desc = pool
            .get_message("protobuf_test_messages.proto3.TestAllTypesProto3")
            .expect("TestAllTypesProto3 descriptor must exist in conformance pool");
        (pool, desc)
    });

    if let Ok(msg) = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), data) {
        if let Ok(bytes) = msg.serialize() {
            let reparsed =
                DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &bytes);
            assert!(
                reparsed.is_ok(),
                "re-parsing serialized DynamicMessage must succeed"
            );
            if let Ok(reparsed_msg) = reparsed {
                if let Ok(re_bytes) = reparsed_msg.serialize() {
                    assert_eq!(
                        bytes, re_bytes,
                        "wire round-trip serialization must be idempotent for DynamicMessage"
                    );
                }
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    fuzz_wire(data);
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_smoke_seeded_corpus() {
        let corpus: &[&[u8]] = &[
            b"",
            &[0x08, 0xff],
            &[
                0x08, 0x01, 0x12, 0x03, b'a', b'd', b'a', 0x1a, 0x06, b'a', b'd', b'a', b'@', b'e',
                b'x', 0x32, 0x05, 0x0a, 0x03, b'n', b'y', b'c',
            ],
            &[0x08, 0x07, 0x72, 0x03, b'a', b'd', b'a'],
        ];
        for input in corpus {
            fuzz_wire(input);
        }
    }
}
