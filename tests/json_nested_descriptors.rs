//! Pool-backed JSON must resolve nested messages through canonical descriptors.
#![cfg(feature = "json")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "small schema and JSON fixtures with detecting assertions"
)]

use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, MapKeyValue,
    MessageDescriptor, Presence, Serialize, Value,
};
use std::sync::Arc;

fn pool() -> Arc<DescriptorPool> {
    Arc::new(
        DescriptorPool::from_file_descriptor_set(include_bytes!(
            "fixtures/json_nested_descriptors.fds"
        ))
        .unwrap(),
    )
}

fn decode(json: &str, ignore_unknown: bool) -> Result<DynamicMessage, pbrs::ParseError> {
    let pool = pool();
    DynamicMessage::from_json_with_pool(
        pool.get_message("json_nested.Parent").unwrap(),
        Some(pool),
        json,
        ignore_unknown,
    )
}

fn message(value: &Value) -> &DynamicMessage {
    let Value::Message(message) = value else {
        panic!("expected message value")
    };
    message
}

fn map_value<'a>(message: &'a DynamicMessage, field: u32, key: &str) -> &'a Value {
    message
        .get_map(field)
        .unwrap()
        .get(&MapKeyValue::String(key.into()))
        .unwrap()
}

fn assert_roundtrip(parsed: &DynamicMessage) {
    let json = parsed.to_json().unwrap();
    assert_eq!(decode(&json, false).unwrap(), *parsed);
    let pool = pool();
    assert_eq!(
        DynamicMessage::parse_with_pool(
            pool.get_message("json_nested.Parent").unwrap(),
            Some(pool),
            &parsed.serialize().unwrap(),
        )
        .unwrap(),
        *parsed
    );
}

#[test]
fn nested_maps_resolve_singular_repeated_map_and_oneof_children() {
    for json in [
        r#"{"child":{"numbers":{"x":7}}}"#,
        r#"{"children":[{"numbers":{"x":7}}]}"#,
        r#"{"byName":{"x":{"numbers":{"x":7}}}}"#,
        r#"{"selected":{"numbers":{"x":7}}}"#,
    ] {
        assert_roundtrip(&decode(json, false).unwrap());
    }
    let parsed = decode(r#"{"child":{"numbers":{"x":7}}}"#, false).unwrap();
    let child = message(parsed.get_singular(1).unwrap());
    assert_eq!(map_value(child, 1, "x"), &Value::Int32(7));
    assert!(child.descriptor().field(1).unwrap().is_map);
}

#[test]
fn nested_messages_keep_the_pool_when_detached() {
    let parent = decode(
        r#"{"children":[{"states":{"a":"READY"}}],"byName":{"b":{}},"selected":{}}"#,
        false,
    )
    .unwrap();
    let pool = Arc::downgrade(parent.pool().unwrap());
    let children = [
        message(parent.get_repeated(2).unwrap().first().unwrap()).clone(),
        message(map_value(&parent, 3, "b")).clone(),
        message(parent.get_singular(4).unwrap()).clone(),
    ];
    drop(parent);
    for child in &children {
        assert!(Arc::ptr_eq(child.pool().unwrap(), &pool.upgrade().unwrap()));
    }
    assert_eq!(map_value(&children[0], 4, "a"), &Value::Enum(1));
    drop(children);
    assert!(pool.upgrade().is_none());
}

#[test]
fn repeated_enum_names_resolve_from_a_link_or_the_pool() {
    let pool = pool();
    let state = pool.get_enum("json_nested.State").unwrap();
    for (linked, pool) in [(Some(state), None), (None, Some(pool))] {
        let mut field = FieldDescriptor::new(
            "states",
            1,
            FieldType::Enum,
            Cardinality::Repeated,
            Presence::Explicit,
        );
        field.type_name = Some(".json_nested.State".into());
        field.enum_ty = linked;
        let desc = Arc::new(
            MessageDescriptor::builder("manual.Batch")
                .field(field)
                .build(),
        );
        let read = |ignore| {
            DynamicMessage::from_json_with_pool(
                desc.clone(),
                pool.clone(),
                r#"{"states":["READY","UNKNOWN_NAME",0,"READY"]}"#,
                ignore,
            )
        };
        assert!(read(false).is_err());
        assert_eq!(
            read(true).unwrap().get_repeated(1).unwrap(),
            [Value::Enum(1), Value::Enum(0), Value::Enum(1)]
        );
    }
}

#[test]
fn recursive_and_imported_map_values_use_resolved_children() {
    let parsed = decode(
        r#"{"child":{"descendants":{"left":{"descendants":{"right":{"numbers":{"x":11}}}}},"imported":{"foreign":{"numbers":{"y":13}}},"states":{"ready":"READY"}}}"#,
        false,
    )
    .unwrap();
    let child = message(parsed.get_singular(1).unwrap());
    let left = message(map_value(child, 2, "left"));
    let right = message(map_value(left, 2, "right"));
    assert_eq!(map_value(right, 1, "x"), &Value::Int32(11));
    let imported = message(map_value(child, 3, "foreign"));
    assert_eq!(map_value(imported, 1, "y"), &Value::Int32(13));
    assert_eq!(map_value(child, 4, "ready"), &Value::Enum(1));
    assert_roundtrip(&parsed);
}

#[test]
fn nested_json_keeps_unknown_duplicate_oneof_and_enum_policies() {
    let unknown = r#"{"child":{"numbers":{"x":7},"extra":1}}"#;
    assert_eq!(
        decode(unknown, false).unwrap_err().to_string(),
        "parse error"
    );
    let ignored = decode(unknown, true).unwrap();
    let child = message(ignored.get_singular(1).unwrap());
    assert_eq!(map_value(child, 1, "x"), &Value::Int32(7));
    assert!(decode(r#"{"child":{"numbers":{"x":1,"x":2}}}"#, false).is_err());
    assert!(decode(r#"{"selected":{},"scalar":1}"#, false).is_err());
    let unknown_enum = r#"{"child":{"states":{"x":"NO_SUCH_VALUE"}}}"#;
    assert!(decode(unknown_enum, false).is_err());
    assert!(decode(unknown_enum, true).is_ok());
}

#[test]
fn decoded_keys_must_be_unique_even_in_ignored_values() {
    for input in [
        r#"{"scalar":1,"extra":2,"scalar":3}"#,
        r#"{"extra":{"x":null,"\u0078":2}}"#,
        r#"{"child":{"numbers":{"x":7,"y":8,"\u0078":9}}}"#,
        r#"{"scalar":7,"extra":[{"x":1,"\u0078":2}]}"#,
    ] {
        assert_eq!(
            pbrs::json::parse(input).unwrap_err().to_string(),
            "parse error",
            "{input}"
        );
        assert!(decode(input, true).is_err(), "{input}");
    }
    // Distinct spellings can still identify the same field after parsing.
    for input in [
        r#"{"byName":{},"by_name":{}}"#,
        r#"{"by_name":{},"byName":{}}"#,
    ] {
        assert!(pbrs::json::parse(input).is_ok());
        assert_eq!(decode(input, true).unwrap_err().to_string(), "parse error");
    }
    let input = r#"{"extra":[{"x":1},{"\u0078":2}],"scalar":7}"#;
    assert_eq!(
        decode(input, true).unwrap().get_singular(5),
        Some(&Value::Int32(7))
    );
}

fn google_pool() -> Arc<DescriptorPool> {
    Arc::new(
        DescriptorPool::from_file_descriptor_set(include_bytes!(
            "../vendor/google/conformance_fds.bin"
        ))
        .unwrap(),
    )
}

#[test]
fn aliases_conflict_even_when_the_value_is_not_stored() {
    let pool = google_pool();
    let desc = pool
        .get_message("protobuf_test_messages.proto3.TestAllTypesProto3")
        .unwrap();
    let read = |json: &str| {
        DynamicMessage::from_json_with_pool(desc.clone(), Some(pool.clone()), json, true)
    };
    read(r#"{"optionalInt32":null,"optionalString":"ok"}"#).unwrap();
    assert!(read(r#"{"optionalInt32":null,"optionalString":"ok","optional_int32":7}"#).is_err());

    for (proto, json, value) in [
        ("optional_int32", "optionalInt32", "null"),
        ("optional_int32", "optionalInt32", "0"),
        ("repeated_int32", "repeatedInt32", "[]"),
        (
            "optional_nested_enum",
            "optionalNestedEnum",
            r#""UNKNOWN_VALUE""#,
        ),
    ] {
        for (a, b) in [(proto, json), (json, proto)] {
            let single = format!(r#""{a}":{value},"unknown":1"#);
            // Exercise both the first resolved field and a later one.
            for prefix in ["", r#""fieldname1":1,"#] {
                read(&format!("{{{prefix}{single}}}")).unwrap();
                let input = format!(r#"{{{prefix}{single},"{b}":{value}}}"#);
                assert!(pbrs::json::parse(&input).is_ok(), "{input}");
                assert!(read(&input).is_err(), "{input}");
            }
        }
    }
}

#[test]
fn sparse_extensions_are_distinct_but_their_aliases_conflict() {
    let pool = google_pool();
    let parent = "protobuf_test_messages.proto2.TestAllTypesProto2";
    let desc = pool
        .get_message(&format!("{parent}.MessageSetCorrect"))
        .unwrap();
    let read = |json: &str| {
        DynamicMessage::from_json_with_pool(desc.clone(), Some(pool.clone()), json, false)
    };
    let [a, b] =
        [1, 2].map(|n| format!("{parent}.MessageSetCorrectExtension{n}.message_set_extension"));
    let msg = read(&format!(r#"{{"[{a}]":{{}},"[{b}]":{{}}}}"#)).unwrap();
    assert!(msg.has_extension(1_547_769));
    assert!(msg.has_extension(4_135_312));
    for key in [a, b] {
        read(&format!(r#"{{"{key}":null}}"#)).unwrap();
        let input = format!(r#"{{"[{key}]":null,"{key}":{{}}}}"#);
        assert!(read(&input).is_err(), "{input}");
    }
}

#[test]
fn child_before_ignored_or_known_fields_is_decoded_once() {
    let expected = decode(r#"{"child":{"numbers":{"k":4}}}"#, false).unwrap();
    let actual = decode(r#"{"child":{"numbers":{"k":4}},"extra":1}"#, true).unwrap();
    assert_eq!(actual, expected);
    let input = r#"{"child":{"numbers":{"k":4}},"extra":1,"byName":{},"scalar":2}"#;
    let expected = decode(r#"{"scalar":2,"child":{"numbers":{"k":4}}}"#, false).unwrap();
    assert_eq!(decode(input, true).unwrap(), expected);
    assert!(decode(r#"{"child":{"numbers":false},"extra":1}"#, true).is_err());
    assert!(decode(r#"{"child":{},"extra":1,"child":null}"#, true).is_err());
}

#[test]
fn oneof_null_and_ignored_enum_follow_the_same_order_at_every_depth() {
    let pool = google_pool();
    let desc = pool
        .get_message("protobuf_test_messages.proto3.TestAllTypesProto3")
        .unwrap();
    let read =
        |s: &str| DynamicMessage::from_json_with_pool(desc.clone(), Some(pool.clone()), s, true);
    // With preserve_order the JSON map walks these keys in insertion order.
    // Otherwise it sorts them. Compare with the existing nested decoder.
    for input in [
        r#"{"oneofString":"x","oneofNullValue":null}"#,
        r#"{"oneofNullValue":null,"oneofString":"x"}"#,
        r#"{"oneofString":"x","oneofEnum":"BAD"}"#,
        r#"{"oneofEnum":"BAD","oneofString":"x"}"#,
        r#"{"oneofString":"x","optionalInt32":3,"oneofUint32":4}"#,
    ] {
        let top = read(input).map(|m| m.serialize().unwrap());
        let nested = read(&format!(r#"{{"recursiveMessage":{input}}}"#))
            .map(|m| message(m.get_singular(27).unwrap()).serialize().unwrap());
        assert_eq!(top, nested, "{input}");
    }
}

#[test]
fn empty_root_matches_whitespace_and_still_rejects_trailing_input() {
    let empty = pbrs::json::parse("{}").unwrap();
    for input in ["{}", " { }\n"] {
        assert_eq!(pbrs::json::parse(input).unwrap(), empty);
        assert!(
            decode(input, false)
                .unwrap()
                .serialize()
                .unwrap()
                .is_empty()
        );
    }
    for input in ["{}{}", "{}0", "{}x"] {
        assert!(pbrs::json::parse(input).is_err());
        assert!(decode(input, true).is_err());
    }
}

#[test]
fn escaped_root_names_survive_lookahead_and_oneof_buffering() {
    for input in [
        r#"{"scal\u0061r":7,"by\u004eame":{},"child":{}}"#,
        r#"{"by_name":{},"\u0063hild":{},"scalar":7}"#,
    ] {
        for ignore in [false, true] {
            let msg = decode(input, ignore).unwrap();
            assert_eq!(msg.get_singular(5), Some(&Value::Int32(7)));
            assert!(msg.get_singular(1).is_some());
        }
    }
    for input in [
        r#"{"by\u004eame":{},"child":{},"by_name":{}}"#,
        r#"{"by_name":{},"\u0063hild":{},"by\u004eame":{}}"#,
        r#"{"é":0,"child":{},"\u00e9":1}"#,
        r#"{"\u0024serde_json::private::Number":"42"}"#,
        r#"{"scalar":7,"bad\uD800":1}"#,
    ] {
        for ignore in [false, true] {
            assert!(decode(input, ignore).is_err(), "{input}");
        }
    }
}

#[test]
fn ignored_keys_are_unique_after_unescaping_and_preserve_the_depth_limit() {
    for input in [
        r#"{"x":null,"y":{},"\u0078":3}"#,
        r#"{"\u0078":1,"scalar":2,"x":{}}"#,
        r#"{"x":[{"k":1,"\u006b":2}]}"#,
        r#"{"scalar":null,"x":1,"scal\u0061r":2}"#,
    ] {
        assert!(decode(input, true).is_err(), "{input}");
    }
    let parsed = decode(r#"{"\u0079":1,"x":2,"scal\u0061r":3}"#, true).unwrap();
    assert_eq!(parsed.get_singular(5), Some(&Value::Int32(3)));

    for n in [126, 127] {
        let nested = format!(r#"{{"extra":{}0{}}}"#, "[".repeat(n), "]".repeat(n));
        assert_eq!(pbrs::json::parse(&nested).is_ok(), n == 126);
        assert_eq!(decode(&nested, true).is_ok(), n == 126);
    }
}

#[test]
fn ignored_values_follow_the_same_rules_as_the_json_parser() {
    for (fragment, valid) in [
        (
            r#"[true,false,null,-1,18446744073709551616,1e400,"\uD83E\uDDEA"]"#,
            true,
        ),
        (r#"[{"x":1},{"\u0078":2,"nested":{"x":3}}]"#, true),
        (r#"{"\u0024serde_json::private::Number":"42"}"#, true),
        (r#"{"k":1,"$serde_json::private::Number":"literal"}"#, true),
        (r#"[{"x":1,"y":{},"\u0078":2}]"#, false),
        (r#"{"x":{"k":0,"k":null}}"#, false),
        (r#"{"\uD800":0}"#, false),
        (r#"["\uD800"]"#, false),
        (r#"{"x":"\q"}"#, false),
        (r#"[01]"#, false),
        (r#"{"$serde_json::private::Number":"01"}"#, false),
        (r#"{"$serde_json::private::Number":42}"#, false),
        (r#"{"$serde_json::private::Number":"42","x":3}"#, false),
    ] {
        for input in [
            format!(r#"{{"extra":{fragment},"scalar":7}}"#),
            format!(r#"{{"scalar":7,"extra":{fragment}}}"#),
        ] {
            assert_eq!(pbrs::json::parse(&input).is_ok(), valid, "{input}");
            assert!(decode(&input, false).is_err(), "{input}");
            let result = decode(&input, true);
            assert_eq!(result.is_ok(), valid, "{input}");
            if let Ok(parsed) = result {
                assert_eq!(parsed.get_singular(5), Some(&Value::Int32(7)), "{input}");
            }
        }
    }
}

#[test]
fn ordinary_messages_require_objects_and_keep_arbitrary_precision() {
    for input in [
        r#"{"$serde_json::private::Number":"42"}"#,
        "null",
        "[]",
        "42",
        "18446744073709551616",
    ] {
        assert!(decode(input, true).is_err(), "{input}");
    }
    let input = r#"{"optionalUint64":18446744073709551615,"unknown":18446744073709551616,"$serde_json::private::Number":"literal"}"#;
    let pool = google_pool();
    let desc = pool
        .get_message("protobuf_test_messages.proto3.TestAllTypesProto3")
        .unwrap();
    let parsed = DynamicMessage::from_json_ignore_unknown(desc, input).unwrap();
    assert_eq!(parsed.get_singular(4), Some(&Value::Uint64(u64::MAX)));
}

#[test]
fn malformed_and_trailing_json_keep_the_public_parse_error() {
    for input in [r#"{"child":"#, r#"{"scalar":1} {}"#, r#"{"scalar":1}!"#] {
        assert_eq!(
            pbrs::json::parse(input).unwrap_err().to_string(),
            "parse error"
        );
        assert_eq!(decode(input, true).unwrap_err().to_string(), "parse error");
    }
    assert!(decode("{\"scalar\":1} \r\n", false).is_ok());
}

#[test]
fn later_keys_and_large_numbers_survive_object_parsing() {
    let input =
        r#"{"first":0,"large":18446744073709551616,"$serde_json::private::Number":"literal"}"#;
    let value = pbrs::json::parse(input).unwrap();
    assert_eq!(
        value.get("large").unwrap().to_string(),
        "18446744073709551616"
    );
    assert_eq!(
        value.get("$serde_json::private::Number").unwrap(),
        "literal"
    );
}

#[test]
fn null_value_and_required_binary_validation_are_unchanged() {
    let parsed = decode(r#"{"child":null,"jsonValue":null}"#, false).unwrap();
    assert!(!parsed.has(1));
    let json_value = message(parsed.get_singular(6).unwrap());
    assert_eq!(json_value.get_singular(1), Some(&Value::Enum(0)));
    assert_roundtrip(&parsed);
    for (json, binary_accepts) in [
        (r#"{"child":{"requiredChild":{}}}"#, false),
        (r#"{"child":{"requiredChild":{"id":17}}}"#, true),
    ] {
        // Dynamic JSON construction permits partial messages. Binary parsing
        // and generated from_json's final Parse step enforce initialization.
        let parsed = decode(json, false).unwrap();
        let pool = pool();
        assert_eq!(
            DynamicMessage::parse_with_pool(
                pool.get_message("json_nested.Parent").unwrap(),
                Some(pool),
                &parsed.serialize().unwrap(),
            )
            .is_ok(),
            binary_accepts
        );
    }
}

#[test]
fn manually_linked_descriptors_work_without_a_pool() {
    let leaf = Arc::new(
        MessageDescriptor::builder("manual.Child")
            .field(FieldDescriptor::new(
                "number",
                1,
                FieldType::Int32,
                Cardinality::Optional,
                Presence::Explicit,
            ))
            .build(),
    );
    let mut field = FieldDescriptor::new(
        "child",
        1,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    field.message = Some(leaf);
    let parent = Arc::new(
        MessageDescriptor::builder("manual.Parent")
            .field(field)
            .build(),
    );
    let parsed = DynamicMessage::from_json(parent, r#"{"child":{"number":19}}"#).unwrap();
    assert_eq!(
        message(parsed.get_singular(1).unwrap()).get_singular(1),
        Some(&Value::Int32(19))
    );
}
