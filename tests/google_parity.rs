//! Regressions found by `fuzz/differential.py`, which compares generated and
//! reflective messages with Google's runtime. Expected results are Google's.
#![cfg(all(feature = "json", feature = "text"))]
#![allow(
    clippy::cast_possible_truncation,
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail by panicking"
)]

use pbrs::gencode::{TestAllTypesProto2, TestAllTypesProto3, conformance_pool};
use pbrs::{DynamicMessage, MergeFrom, Parse, ParseError, Serialize};

const PROTO2: &str = "protobuf_test_messages.proto2.TestAllTypesProto2";
const PROTO3: &str = "protobuf_test_messages.proto3.TestAllTypesProto3";

fn dynamic(
    name: &str,
    read: impl FnOnce(
        std::sync::Arc<pbrs::MessageDescriptor>,
        Option<std::sync::Arc<pbrs::DescriptorPool>>,
    ) -> Result<DynamicMessage, ParseError>,
) -> Result<DynamicMessage, ParseError> {
    let pool = conformance_pool();
    read(pool.get_message(name).unwrap(), Some(pool))
}

/// Canonical JSON for a proto3 JSON input, checked on both message kinds.
fn json3(input: &str) -> Option<String> {
    let reflective = dynamic(PROTO3, |desc, pool| {
        DynamicMessage::from_json_with_pool(desc, pool, input, false)
    })
    .ok()
    .map(|message| message.to_json().unwrap());
    let generated = TestAllTypesProto3::from_json(input)
        .ok()
        .map(|message| message.to_json().unwrap());
    assert_eq!(reflective, generated, "{input}");
    reflective
}

fn json_field(name: &str, value: &str) -> Option<String> {
    let out = json3(&format!("{{\"{name}\":{value}}}"))?;
    let prefix = format!("{{\"{name}\":");
    Some(match out.strip_prefix(&prefix) {
        Some(rest) => rest.strip_suffix('}').unwrap().to_owned(),
        None => out,
    })
}

/// Canonical text for a text input, checked on both message kinds.
fn text(name: &str, input: &str) -> Option<String> {
    let reflective = dynamic(name, |desc, pool| {
        DynamicMessage::from_text_with_pool(desc, pool, input)
    })
    .ok()
    .map(|message| message.to_text().unwrap());
    let generated = if name == PROTO3 {
        TestAllTypesProto3::from_text(input)
            .ok()
            .map(|message| message.to_text().unwrap())
    } else {
        TestAllTypesProto2::from_text(input)
            .ok()
            .map(|message| message.to_text().unwrap())
    };
    assert_eq!(reflective, generated, "{input}");
    reflective
}

fn accepted(value: &str) -> Option<String> {
    Some(value.to_owned())
}

#[test]
fn json_floats_print_shortest_and_accept_their_own_maximum() {
    assert_eq!(json_field("optionalFloat", "0.1"), accepted("0.1"));
    for spelling in ["3.4028235e+38", "\"3.4028235e38\""] {
        assert_eq!(
            json_field("optionalFloat", spelling),
            accepted("3.4028235e+38")
        );
    }
    assert_eq!(json_field("optionalFloat", "3.4028236e38"), None);
}

#[test]
fn json_integers_are_exact_and_never_wrap() {
    assert_eq!(
        json_field("optionalInt64", "9.007199254740993e15"),
        accepted("\"9007199254740993\"")
    );
    assert_eq!(
        json_field("optionalInt64", "1e18"),
        accepted("\"1000000000000000000\"")
    );
    assert_eq!(
        json_field("optionalUint64", "\"18446744073709551615.0\""),
        accepted("\"18446744073709551615\"")
    );
    assert_eq!(json_field("optionalUint64", "18446744073709551616"), None);
    assert_eq!(json_field("optionalInt64", "1.5"), None);
    assert_eq!(json_field("optionalInt32", "1e10000000000"), None);
    assert_eq!(json_field("optionalInt32", "\".\""), None);
    // 2^32 + 1 used to become 1.
    assert_eq!(json_field("optionalNestedEnum", "4294967297"), None);
    assert_eq!(json_field("optionalValue", "1e400"), None);
}

#[test]
fn json_rejects_numbers_outside_a_closed_enum() {
    let input = r#"{"optionalNestedEnum":99}"#;
    assert!(TestAllTypesProto2::from_json(input).is_err());
    let read = |ignore| {
        dynamic(PROTO2, |desc, pool| {
            DynamicMessage::from_json_with_pool(desc, pool, input, ignore)
        })
    };
    assert!(read(false).is_err());
    assert_eq!(read(true).unwrap().to_json().unwrap(), "{}");
    assert_eq!(json_field("optionalNestedEnum", "99"), accepted("99"));
}

#[test]
fn json_times_follow_the_documented_grammar() {
    let time = |value: &str| json_field("optionalTimestamp", &format!("\"{value}\""));
    for (value, expected) in [
        ("2020-02-29T00:00:00Z", "\"2020-02-29T00:00:00Z\""),
        ("1970-01-01T00:00:00.1Z", "\"1970-01-01T00:00:00.100Z\""),
        ("1970-01-01T01:00:00+01:00", "\"1970-01-01T00:00:00Z\""),
    ] {
        assert_eq!(time(value), accepted(expected), "{value}");
    }
    for value in [
        "2019-02-29T00:00:00Z",
        "1900-02-29T00:00:00Z",
        "2020-04-31T00:00:00Z",
        "1970-1-1T0:0:0Z",
        "1970-01-01T00:00:00.Z",
        "1970-01-01T00:00:00.5xZ",
        "1970-01-01T00:00:00.0000000001Z",
        "1970-01-01T23:59:60Z",
        "1970-01-01T00:00:00+24:00",
        " 1970-01-01T00:00:00Z",
        "9999-12-31T23:59:59-01:00",
    ] {
        assert_eq!(time(value), None, "{value}");
    }
    let duration = |value: &str| json_field("optionalDuration", &format!("\"{value}\""));
    assert_eq!(duration("-0.5s"), accepted("\"-0.500s\""));
    for value in ["1.-5s", "1.+5s", "1.s", "--1s", " 1s", "1.0000000001s", "s"] {
        assert_eq!(duration(value), None, "{value}");
    }
}

#[test]
fn json_bytes_reject_padding_inside_the_data() {
    assert_eq!(json_field("optionalBytes", "\"AA\""), accepted("\"AA==\""));
    for value in [
        "\"AA==AA==\"",
        "\"AAAA====\"",
        "\"AA=\"",
        "\"A\"",
        "\"A===\"",
    ] {
        assert_eq!(json_field("optionalBytes", value), None, "{value}");
    }
}

#[test]
fn json_any_never_drops_its_payload() {
    let any = |value: &str| json_field("optionalAny", value);
    assert_eq!(
        any(r#"{"@type":"type.googleapis.com/google.protobuf.Duration","value":"1s"}"#),
        accepted(r#"{"@type":"type.googleapis.com/google.protobuf.Duration","value":"1s"}"#)
    );
    assert_eq!(any("{}"), accepted("{}"));
    for value in [
        r#"{"@type":1}"#,
        r#"{"@type":""}"#,
        r#"{"@type":"type.googleapis.com/google.protobuf.Empty","value":1}"#,
    ] {
        assert_eq!(any(value), None, "{value}");
    }
    assert_eq!(json_field("repeatedEmpty", "[5]"), None);
    // An unknown type, then a payload that is not a Duration.
    for body in [
        "optional_any { type_url: \"x/a.b.C\" value: \"\\010\\001\" }",
        "optional_any { type_url: \"x/google.protobuf.Duration\" value: \"\\010\" }",
    ] {
        assert!(
            TestAllTypesProto3::from_text(body)
                .unwrap()
                .to_json()
                .is_err()
        );
    }
}

#[test]
fn text_maps_inside_recursive_messages_stay_maps() {
    let input = "recursive_message { map_bool_bool { key: false } }";
    let message = dynamic(PROTO3, |desc, pool| {
        DynamicMessage::from_text_with_pool(desc, pool, input)
    })
    .unwrap();
    assert_eq!(
        message.to_json().unwrap(),
        r#"{"recursiveMessage":{"mapBoolBool":{"false":false}}}"#
    );
}

#[test]
fn text_states_each_singular_field_and_oneof_once() {
    for (name, input) in [
        (PROTO2, "optional_int32: 1 optional_int32: 1"),
        (
            PROTO2,
            "optional_nested_message {} optional_nested_message {}",
        ),
        (PROTO2, "oneof_bool: false oneof_nested_message {}"),
        (PROTO3, "optional_int32: 1 optional_int32: 2"),
        (PROTO3, "oneof_uint32: 0 oneof_string: \"\""),
    ] {
        assert_eq!(text(name, input), None, "{input}");
    }
    assert_eq!(
        text(PROTO3, "optional_int32: 0 optional_int32: 2"),
        accepted("optional_int32: 2\n")
    );
}

#[test]
fn text_floats_reject_words_that_contain_an_e() {
    for value in ["hello", "1e", "e", "1e+"] {
        assert_eq!(text(PROTO3, &format!("optional_double: {value}")), None);
    }
    assert_eq!(
        text(PROTO3, "optional_double: 1e99999999999999999999"),
        accepted("optional_double: inf\n")
    );
}

#[test]
fn printing_deeply_nested_unknown_bytes_does_not_overflow_the_stack() {
    // Each layer is an unknown length-delimited field 9999 around the last.
    let mut data = Vec::new();
    for _ in 0..4000 {
        let mut layer = vec![0xfa, 0xf0, 0x04];
        let mut len = data.len();
        while len > 127 {
            layer.push((len & 127) as u8 | 128);
            len >>= 7;
        }
        layer.push(len as u8);
        layer.extend_from_slice(&data);
        data = layer;
    }
    let message = TestAllTypesProto3::parse(&data).unwrap();
    let text = message.to_text_with_unknown().unwrap();
    assert_eq!(text.matches("9999 {").count(), 10);
}

#[test]
fn nested_map_strings_are_checked_before_a_lazy_child_is_stored() {
    // recursive_message (27) holds map_string_string (69); then
    // optional_struct (304) holds fields (1) with a message value.
    let nested = |entry: &[u8]| {
        let mut map = vec![0xaa, 0x04, entry.len() as u8];
        map.extend_from_slice(entry);
        let mut outer = vec![0xda, 0x01, map.len() as u8];
        outer.extend_from_slice(&map);
        outer
    };
    for entry in [
        &b"\x0a\x01\xff"[..],
        b"\x12\x01\xff",
        b"\x12\x00\x0a\x01\xff",
    ] {
        assert!(TestAllTypesProto3::parse(&nested(entry)).is_err());
        let reflective = dynamic(PROTO3, |desc, pool| {
            DynamicMessage::parse_with_pool(desc, pool, &nested(entry))
        });
        assert!(reflective.is_err());
        // Proto2 strings are not checked.
        let mut proto2 = nested(entry);
        proto2[0..2].copy_from_slice(&[0xda, 0x01]);
        assert!(TestAllTypesProto2::parse(&proto2).is_ok());
    }
    let valid = nested(b"\x0a\x01a\x12\x01b");
    assert_eq!(
        TestAllTypesProto3::parse(&valid)
            .unwrap()
            .serialize()
            .unwrap(),
        valid
    );
    let bad_struct = b"\x82\x13\x09\x0a\x07\x0a\x01\xff\x12\x02\x08\x00";
    assert!(TestAllTypesProto3::parse(bad_struct).is_err());
}

/// Google's maps hold one entry per key, so repeated merges cannot grow them.
/// Native maps append while parsing and drop shadowed entries as they grow.
#[test]
fn repeated_merges_do_not_accumulate_map_entries() {
    for keys in [1, 3, 20, 300] {
        let mut update = TestAllTypesProto3::new();
        for key in 0..keys {
            update.map_int32_int32_mut().insert(key, key);
            update
                .recursive_message_mut()
                .map_string_string_mut()
                .insert(key.to_string().as_str(), "value");
        }
        let mut state = TestAllTypesProto3::new();
        for _ in 0..100 {
            state.merge_from(&update);
        }
        assert_eq!(state, update);
        assert!(state.serialized_len() <= 4 * update.serialized_len() + 64);
    }
}

/// Google copies messages in memory, so the parse limit does not apply.
#[test]
fn merging_into_an_empty_message_keeps_deep_trees() {
    let depth = |message: &TestAllTypesProto3| {
        let mut levels = 0;
        let mut message = message.as_view();
        while message.has_recursive_message() {
            message = message.recursive_message();
            levels += 1;
        }
        levels
    };
    let mut deep = TestAllTypesProto3::new();
    for _ in 0..150 {
        let mut parent = TestAllTypesProto3::new();
        parent.set_recursive_message(deep);
        parent.set_oneof_uint32(1);
        deep = parent;
    }
    let mut merged = TestAllTypesProto3::new();
    merged.merge_from(&deep);
    assert_eq!(depth(&merged), 150);
    assert_eq!(merged.oneof_uint32(), 1);
}

fn nested(levels: usize, leaf: TestAllTypesProto3) -> TestAllTypesProto3 {
    (0..levels).fold(leaf, |child, _| {
        let mut parent = TestAllTypesProto3::new();
        parent.set_recursive_message(child);
        parent
    })
}

#[test]
fn merging_into_a_populated_message_keeps_deep_trees() {
    let mut source_leaf = TestAllTypesProto3::new();
    source_leaf.set_optional_int32(7);
    source_leaf.repeated_int32_mut().push(2);
    let mut target_leaf = TestAllTypesProto3::new();
    target_leaf.set_optional_string("kept");
    target_leaf.repeated_int32_mut().push(1);
    let source = nested(150, source_leaf);
    for target_levels in [0, 1, 99, 150] {
        let mut merged = nested(target_levels, target_leaf.clone());
        merged.merge_from(&source);
        let mut message = merged.as_view();
        let mut levels = 0;
        while message.has_recursive_message() {
            message = message.recursive_message();
            levels += 1;
        }
        assert_eq!(levels, 150, "target of {target_levels} levels");
        assert_eq!(message.optional_int32(), 7);
        let values: Vec<i32> = message.repeated_int32().iter().collect();
        if target_levels == 150 {
            assert_eq!(message.optional_string(), "kept");
            assert_eq!(values, [1, 2]);
        } else {
            assert_eq!(values, [2]);
        }
    }
}

/// Merging must equal parsing the two serialized messages back to back.
#[test]
fn merging_matches_concatenated_wire_for_every_kind_of_field() {
    let proto3 = [
        r#"{}"#,
        r#"{"optionalInt32":1,"optionalString":"a","repeatedInt32":[1,2],"repeatedString":["x"],
            "mapInt32Int32":{"1":1,"2":2},"mapStringNestedMessage":{"k":{"a":1}},
            "optionalNestedMessage":{"a":4,"corecursive":{"optionalInt32":3,"repeatedInt32":[5]}},
            "repeatedNestedMessage":[{"a":1}],"oneofString":"s","optionalNestedEnum":"BAZ",
            "optionalBoolWrapper":false,"repeatedNestedEnum":["BAR"]}"#,
        r#"{"optionalInt64":"9","optionalBytes":"AQI=","repeatedInt32":[3],"repeatedString":["y"],
            "mapInt32Int32":{"2":3,"4":4},"mapStringNestedMessage":{"k":{"corecursive":{}}},
            "optionalNestedMessage":{"corecursive":{"optionalInt64":"8","repeatedInt32":[6]}},
            "repeatedNestedMessage":[{}],"oneofNestedMessage":{"a":1},"optionalFloat":-0.0,
            "optionalInt32Wrapper":0,"optionalStruct":{"f":[1,null]}}"#,
        r#"{"oneofNestedMessage":{"corecursive":{"oneofUint32":0}},"optionalStruct":{"g":true},
            "optionalNestedMessage":{},"packedDouble":[1.5],"unpackedInt32":[0]}"#,
        r#"{"oneofUint32":0,"recursiveMessage":{"recursiveMessage":{}}}"#,
    ];
    let unknown: &[u8] = &[0xba, 0xe2, 0x09, 0x01, 0x07];
    for a in proto3 {
        for b in proto3 {
            let mut left = TestAllTypesProto3::from_json(a).unwrap();
            let mut wire = TestAllTypesProto3::from_json(b)
                .unwrap()
                .serialize()
                .unwrap();
            wire.extend_from_slice(unknown);
            let right = TestAllTypesProto3::parse(&wire).unwrap();
            let joined = [left.serialize().unwrap(), wire].concat();
            left.merge_from(&right);
            let expected = TestAllTypesProto3::parse(&joined).unwrap();
            assert_eq!(left, expected, "{a} + {b}");
            assert_eq!(
                TestAllTypesProto3::parse(&left.serialize().unwrap()).unwrap(),
                expected,
                "{a} + {b}"
            );
        }
    }
    let proto2 = [
        r#"{}"#,
        r#"{"optionalInt32":0,"data":{"groupInt32":1},"defaultInt32":5,"oneofString":""}"#,
        r#"{"data":{"groupUint32":2},"optionalString":"","oneofUint32":0,
            "messageSetCorrect":{}, "mapStringString":{"a":"b"}}"#,
        r#"{"data":{},"optionalNestedEnum":"FOO","optionalNestedMessage":{}}"#,
    ];
    for a in proto2 {
        for b in proto2 {
            let mut left = TestAllTypesProto2::from_json(a).unwrap();
            let right = TestAllTypesProto2::from_json(b).unwrap();
            let joined = [left.serialize().unwrap(), right.serialize().unwrap()].concat();
            left.merge_from(&right);
            assert_eq!(
                left,
                TestAllTypesProto2::parse(&joined).unwrap(),
                "{a} + {b}"
            );
        }
    }
}

/// Google's decoders drop the bits of a ten-byte varint above 64. They refuse
/// an eleventh byte, and lengths and tags of more than five bytes.
#[test]
fn ten_byte_varints_drop_the_bits_above_64() {
    let parse = |bytes: &[u8]| {
        let generated = TestAllTypesProto3::parse(bytes).ok();
        let reflective = dynamic(PROTO3, |desc, pool| {
            DynamicMessage::parse_with_pool(desc, pool, bytes)
        });
        assert_eq!(generated.is_some(), reflective.is_ok(), "{bytes:x?}");
        generated
    };
    for (body, value) in [(0xff_u8, u64::MAX >> 1), (0x80, 0)] {
        for tenth in 0..=0xff_u8 {
            let varint = [&[body; 9][..], &[tenth]].concat();
            let expected = (tenth < 0x80).then_some(value | (u64::from(tenth) << 63));
            let field = |tag: &[u8]| parse(&[tag, &varint].concat());

            // Fields 1 to 6 and 13 are the singular varint types.
            assert_eq!(
                field(&[0x08]).map(|m| m.optional_int32()),
                expected.map(|v| v as i32)
            );
            assert_eq!(
                field(&[0x10]).map(|m| m.optional_int64()),
                expected.map(|v| i64::from_ne_bytes(v.to_ne_bytes()))
            );
            assert_eq!(
                field(&[0x18]).map(|m| m.optional_uint32()),
                expected.map(|v| v as u32)
            );
            assert_eq!(field(&[0x20]).map(|m| m.optional_uint64()), expected);
            assert_eq!(
                field(&[0x68]).map(|m| m.optional_bool()),
                expected.map(|v| v != 0)
            );

            // Packed uint64 is field 78 and packed bool is field 87.
            for before in [0, 1, 7, 54, 64, 100] {
                let run = [&vec![1; before][..], &varint, &[1; 3]].concat();
                let packed = parse(&[&[0xf2, 4, run.len() as u8][..], &run].concat());
                if let Some(message) = &packed {
                    let mut built = TestAllTypesProto3::new();
                    built.set_packed_uint64(message.packed_uint64().iter());
                    assert_eq!(message.serialize().unwrap(), built.serialize().unwrap());
                }
                let values = packed.map(|m| m.packed_uint64().iter().collect::<Vec<_>>());
                assert_eq!(
                    values,
                    expected.map(|v| [vec![1; before], vec![v, 1, 1, 1]].concat())
                );
                let packed = parse(&[&[0xba, 5, run.len() as u8][..], &run].concat());
                let values = packed.map(|m| m.packed_bool().iter().collect::<Vec<_>>());
                assert_eq!(
                    values,
                    expected.map(|v| [vec![true; before], vec![v != 0, true, true, true]].concat())
                );
            }
        }
    }

    for (length, valid) in [
        (&[0x82, 0x80, 0x80, 0x80, 0][..], true),
        (&[0x82, 0x80, 0x80, 0x80, 0x80, 0], false),
        (
            &[0x82, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0],
            false,
        ),
    ] {
        for tag in [&[0x72][..], &[0xf2, 4], &[0xf2, 0x7f]] {
            let bytes = [tag, length, &[1, 2]].concat();
            assert_eq!(parse(&bytes).is_some(), valid, "{bytes:x?}");
        }
    }
}

/// An undeclared closed value keeps all 64 of its bits among unknown fields.
#[test]
fn undeclared_closed_values_keep_their_wire_number() {
    // Field 22 is optional_foreign_enum. Field 52 is repeated_foreign_enum.
    let number = [0x80, 0x80, 0x80, 0x80, 8];
    let single = [&[0xb0, 1][..], &number].concat();
    let unpacked = [&[0xa0, 3][..], &number].concat();
    let packed = [&[0xa2, 3, 5][..], &number].concat();
    for (input, expected) in [
        (&single, &single),
        (&unpacked, &unpacked),
        (&packed, &unpacked),
    ] {
        let generated = TestAllTypesProto2::parse(input).unwrap();
        assert_eq!(&generated.serialize().unwrap(), expected);
        let reflective = dynamic(PROTO2, |desc, pool| {
            DynamicMessage::parse_with_pool(desc, pool, input)
        });
        assert_eq!(&reflective.unwrap().serialize().unwrap(), expected);
    }
}
