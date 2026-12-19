//! JSON/text round-trip on the shipped API.

#![allow(
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests are sync; generated fixtures live in the test crate"
)]
use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, FieldType, MessageDescriptor,
    Presence, Serialize, Value,
};
use std::sync::Arc;

fn person_desc() -> Arc<MessageDescriptor> {
    Arc::new(
        MessageDescriptor::builder("example.Person")
            .field(FieldDescriptor::new(
                "id",
                1,
                FieldType::Int32,
                Cardinality::Optional,
                Presence::Implicit,
            ))
            .field({
                let mut f = FieldDescriptor::new(
                    "name",
                    2,
                    FieldType::String,
                    Cardinality::Optional,
                    Presence::Implicit,
                );
                f.json_name = "name".into();
                f
            })
            .field({
                let mut f = FieldDescriptor::new(
                    "email",
                    3,
                    FieldType::String,
                    Cardinality::Optional,
                    Presence::Explicit,
                );
                f.json_name = "email".into();
                f
            })
            .build(),
    )
}

fn ext_host_desc() -> Arc<MessageDescriptor> {
    let mut d = MessageDescriptor::builder("example.Host")
        .field(FieldDescriptor::new(
            "id",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .build();
    d.extension_ranges.push((100, 200));
    Arc::new(d)
}

#[test]
fn json_roundtrip_shipped_api() {
    let mut msg = DynamicMessage::new(person_desc());
    msg.set(1, Value::Int32(7));
    msg.set(2, Value::String("ada".into()));
    msg.set(3, Value::String("a@b".into()));
    let json = msg.to_json().expect("json encode");
    assert!(json.contains("\"id\":7"), "{json}");
    assert!(json.contains("\"name\":\"ada\""), "{json}");
    let parsed = DynamicMessage::from_json(person_desc(), &json).expect("json decode");
    assert_eq!(parsed.get_singular(1), Some(&Value::Int32(7)));
    match parsed.get_singular(2) {
        Some(Value::String(s)) => assert_eq!(s.as_view(), "ada"),
        other => panic!("{other:?}"),
    }
    assert_eq!(parsed.serialize().unwrap(), msg.serialize().unwrap());
}

#[test]
fn text_roundtrip_shipped_api() {
    let mut msg = DynamicMessage::new(person_desc());
    msg.set(1, Value::Int32(3));
    msg.set(2, Value::String("x".into()));
    let text = msg.to_text().expect("text encode");
    assert!(text.contains("id: 3"), "{text}");
    assert!(text.contains("name:"), "{text}");
    let parsed = DynamicMessage::from_text(person_desc(), &text).expect("text decode");
    assert_eq!(parsed.get_singular(1), Some(&Value::Int32(3)));
    assert_eq!(parsed.serialize().unwrap(), msg.serialize().unwrap());
}

#[test]
fn extension_get_set_roundtrip() {
    let mut msg = DynamicMessage::new(ext_host_desc());
    msg.set(1, Value::Int32(1));
    assert!(!msg.has_extension(101));
    msg.set_extension(101, Value::Int32(99));
    assert!(msg.has_extension(101));
    assert_eq!(msg.get_extension(101), Some(&Value::Int32(99)));
    let bytes = msg.serialize().unwrap();
    let parsed = DynamicMessage::parse_with(ext_host_desc(), &bytes).unwrap();
    // unregistered extension number 101 is preserved as unknown and re-encoded
    assert_eq!(parsed.serialize().unwrap(), bytes);
    msg.clear_extension(101);
    assert!(!msg.has_extension(101));
}

fn extension_pool() -> Arc<DescriptorPool> {
    Arc::new(
        DescriptorPool::from_file_descriptor_set(include_bytes!(
            "../vendor/google/conformance_fds.bin"
        ))
        .unwrap(),
    )
}

#[test]
fn text_extension_must_belong_to_the_current_message() {
    let pool = extension_pool();
    let host = pool
        .get_message("protobuf_test_messages.editions.TestAllTypesEdition2023")
        .unwrap();
    let foreign = r#"[protobuf_test_messages.proto2.extension_string]: "wrong host""#;
    // Both schemas use tag 133 and the same short name.
    for registry in [Some(pool.clone()), None] {
        let parse =
            |s: &str| DynamicMessage::from_text_with_pool(host.clone(), registry.clone(), s);
        assert!(parse(foreign).is_err());
        assert!(parse(r#"[extension_string]: "no package""#).is_err());
        assert!(parse(r#"extension_string: "no brackets""#).is_err());
        assert!(parse(r#"protobuf_test_messages.editions.extension_string: "bare""#).is_err());
        let valid =
            parse("[protobuf_test_messages.edit # split\nions.extension_string]: 'ok'").unwrap();
        assert_eq!(valid.serialize().unwrap(), b"\xaa\x08\x02ok");
        assert_eq!(parse(&valid.to_text().unwrap()).unwrap(), valid);
    }
    let child = pool
        .get_message("protobuf_test_messages.editions.ForeignMessageEdition2023")
        .unwrap();
    assert!(DynamicMessage::from_text_with_pool(child, Some(pool), foreign).is_err());
}

#[test]
fn json_extension_requires_exact_name_and_host_even_in_nested_messages() {
    let pool = extension_pool();
    let host = pool
        .get_message("protobuf_test_messages.editions.TestAllTypesEdition2023")
        .unwrap();
    let parse = |s: &str, ignore| {
        DynamicMessage::from_json_with_pool(host.clone(), Some(pool.clone()), s, ignore)
    };
    let valid = parse(
        r#"{"[protobuf_test_messages.editions.extension_string]":"ok"}"#,
        false,
    )
    .unwrap();
    assert_eq!(valid.serialize().unwrap(), b"\xaa\x08\x02ok");
    assert_eq!(parse(&valid.to_json().unwrap(), false).unwrap(), valid);
    let nested = parse(
        r#"{"recursiveMessage":{"[protobuf_test_messages.editions.extension_string]":"ok"}}"#,
        true,
    )
    .unwrap();
    assert_eq!(nested.get_singular(27), Some(&Value::Message(valid)));
    for name in [
        "other.extension_string",
        "extension_string",
        "other.optional_string",
        "optional_string",
        ".protobuf_test_messages.editions.extension_string",
    ] {
        let input = format!(r#"{{"[{name}]":"not a match"}}"#);
        assert!(parse(&input, false).is_err(), "{name}");
        assert!(
            parse(&input, true).unwrap().serialize().unwrap().is_empty(),
            "{name}"
        );
    }
    let foreign = r#"{"[protobuf_test_messages.proto2.extension_string]":"wrong host"}"#;
    for ignore in [false, true] {
        assert!(parse(foreign, ignore).is_err());
        assert!(parse(&format!(r#"{{"recursiveMessage":{foreign}}}"#), ignore).is_err());
    }
    for input in [
        r#"{"protobuf_test_messages.editions.extension_string":"bare"}"#,
        r#"{"protobuf_test_messages.proto2.extension_string":"wrong host"}"#,
        r#"{"extension_string":"no package"}"#,
    ] {
        assert!(parse(input, false).is_err());
        assert!(parse(input, true).unwrap().serialize().unwrap().is_empty());
    }
}

#[test]
fn formats_reject_an_invented_package_but_preserve_explicit_json_names() {
    let mut field = FieldDescriptor::new(
        "dotted",
        1,
        FieldType::String,
        Cardinality::Optional,
        Presence::Explicit,
    );
    field.json_name = "other.dotted".into();
    let mut bracket = field.clone();
    bracket.number = 2;
    bracket.name = "suffix".into();
    bracket.json_name = "[suffix".into();
    let mut custom = field.clone();
    custom.number = 3;
    custom.name = "custom".into();
    custom.json_name = "other[custom]".into();
    let desc = Arc::new(
        MessageDescriptor::builder("alias.Host")
            .field(field)
            .field(bracket)
            .field(custom)
            .build(),
    );
    let aliases = r#"{"other.dotted":"ok","[suffix":"ok","other[custom]":"ok"}"#;
    let parsed = DynamicMessage::from_json(desc.clone(), aliases).unwrap();
    assert_eq!(
        parsed.serialize().unwrap(),
        b"\x0a\x02ok\x12\x02ok\x1a\x02ok"
    );
    assert_eq!(
        DynamicMessage::from_json(desc.clone(), &parsed.to_json().unwrap()).unwrap(),
        parsed
    );
    assert!(DynamicMessage::from_text(desc.clone(), "wrong.dotted: 'x'").is_err());
    assert!(DynamicMessage::from_text(desc.clone(), "other.dotted: 'x'").is_err());
    let wrong = r#"{"wrong.dotted":"x"}"#;
    assert!(DynamicMessage::from_json(desc.clone(), wrong).is_err());
    assert!(
        !DynamicMessage::from_json_ignore_unknown(desc, wrong)
            .unwrap()
            .has(1)
    );
}

#[test]
fn editions_explicit_presence_zero() {
    // editions 2023 default: explicit presence. 0 is serialized.
    let mut f = FieldDescriptor::new(
        "count",
        1,
        FieldType::Int32,
        Cardinality::Optional,
        Presence::Explicit,
    );
    f.json_name = "count".into();
    let desc = Arc::new(MessageDescriptor::builder("ed.Msg").field(f).build());
    let mut msg = DynamicMessage::new(desc.clone());
    msg.set(1, Value::Int32(0));
    assert_eq!(msg.serialize().unwrap(), vec![0x08, 0x00]);
    let json = msg.to_json().unwrap();
    assert!(json.contains("\"count\":0"), "{json}");
}

#[test]
fn json_float_double_shipped_helpers_pure_rust() {
    // Verify float/double encoding
    assert_eq!(
        pbrs::json::float(f32::NAN),
        pbrs::json::Json::String("NaN".into())
    );
    assert_eq!(
        pbrs::json::float(f32::INFINITY),
        pbrs::json::Json::String("Infinity".into())
    );
    assert_eq!(
        pbrs::json::float(f32::NEG_INFINITY),
        pbrs::json::Json::String("-Infinity".into())
    );
    assert_eq!(
        pbrs::json::double(f64::NAN),
        pbrs::json::Json::String("NaN".into())
    );
    assert_eq!(
        pbrs::json::double(f64::INFINITY),
        pbrs::json::Json::String("Infinity".into())
    );
    assert_eq!(
        pbrs::json::double(f64::NEG_INFINITY),
        pbrs::json::Json::String("-Infinity".into())
    );

    // Verify signed zero
    let neg_zero_json = pbrs::json::parse("-0.0").unwrap();
    let val_f64 = pbrs::json::as_f64(&neg_zero_json).unwrap();
    assert!(val_f64.is_sign_negative());
    assert_eq!(val_f64.to_bits(), (-0.0f64).to_bits());

    let val_f32 = pbrs::json::as_f32(&neg_zero_json).unwrap();
    assert!(val_f32.is_sign_negative());
    assert_eq!(val_f32.to_bits(), (-0.0f32).to_bits());

    let neg_zero_str = pbrs::json::parse(r#""-0.0""#).unwrap();
    assert!(
        pbrs::json::as_f64(&neg_zero_str)
            .unwrap()
            .is_sign_negative()
    );
    assert!(
        pbrs::json::as_f32(&neg_zero_str)
            .unwrap()
            .is_sign_negative()
    );

    // Valid special values
    let nan_val = pbrs::json::as_f64(&pbrs::json::parse(r#""NaN""#).unwrap()).unwrap();
    assert!(nan_val.is_nan());
    let inf_val = pbrs::json::as_f64(&pbrs::json::parse(r#""Infinity""#).unwrap()).unwrap();
    assert_eq!(inf_val, f64::INFINITY);
    let neg_inf_val = pbrs::json::as_f64(&pbrs::json::parse(r#""-Infinity""#).unwrap()).unwrap();
    assert_eq!(neg_inf_val, f64::NEG_INFINITY);

    // Invalid NaN / Infinity spellings must be rejected
    for invalid in [
        "nan",
        "NAN",
        "Nan",
        "+NaN",
        "-NaN",
        "inf",
        "INF",
        "-inf",
        "+inf",
        "+Infinity",
        "infinity",
        "-infinity",
    ] {
        let v = pbrs::json::parse(&format!(r#""{invalid}""#)).unwrap();
        assert!(
            pbrs::json::as_f64(&v).is_err(),
            "should reject double {invalid}"
        );
        assert!(
            pbrs::json::as_f32(&v).is_err(),
            "should reject float {invalid}"
        );
    }

    // Trailing/invalid data rejection
    for invalid in [
        "1.5foo",
        "12abc",
        "12 34",
        "12,34",
        "12谷歌34",
        "0x1.0",
        "0x10",
        "",
    ] {
        let v = pbrs::json::parse(&format!(r#""{invalid}""#)).unwrap();
        assert!(
            pbrs::json::as_f64(&v).is_err(),
            "should reject double {invalid:?}"
        );
        assert!(
            pbrs::json::as_f32(&v).is_err(),
            "should reject float {invalid:?}"
        );
    }

    // Subnormals
    let subnormal_f64 = pbrs::json::parse("4.9406564584124654e-324").unwrap();
    assert_eq!(pbrs::json::as_f64(&subnormal_f64).unwrap().to_bits(), 1);

    let subnormal_f32 = pbrs::json::parse("1.40129846e-45").unwrap();
    assert_eq!(pbrs::json::as_f32(&subnormal_f32).unwrap().to_bits(), 1);

    // Range checks
    let float_too_large = pbrs::json::parse("3.502823e+38").unwrap();
    assert!(pbrs::json::as_f32(&float_too_large).is_err());
    let float_too_small = pbrs::json::parse("-3.502823e+38").unwrap();
    assert!(pbrs::json::as_f32(&float_too_small).is_err());

    let double_too_large = pbrs::json::parse("1.89769e+308").unwrap();
    assert!(pbrs::json::as_f64(&double_too_large).is_err());
    let double_str_overflow = pbrs::json::parse(r#""1e999""#).unwrap();
    assert!(pbrs::json::as_f64(&double_str_overflow).is_err());
}

#[test]
fn dynamic_message_float_double_json_roundtrip() {
    let desc = Arc::new(
        MessageDescriptor::builder("example.FloatDouble")
            .field(FieldDescriptor::new(
                "flt",
                1,
                FieldType::Float,
                Cardinality::Optional,
                Presence::Explicit,
            ))
            .field(FieldDescriptor::new(
                "dbl",
                2,
                FieldType::Double,
                Cardinality::Optional,
                Presence::Explicit,
            ))
            .build(),
    );

    let mut msg = DynamicMessage::new(desc.clone());
    msg.set(1, Value::Float(-0.0));
    msg.set(2, Value::Double(-0.0));
    let json = msg.to_json().unwrap();
    let parsed = DynamicMessage::from_json(desc.clone(), &json).unwrap();
    match parsed.get_singular(1) {
        Some(Value::Float(f)) => {
            assert!(f.is_sign_negative());
            assert_eq!(f.to_bits(), (-0.0f32).to_bits());
        }
        other => panic!("expected float, got {other:?}"),
    }
    match parsed.get_singular(2) {
        Some(Value::Double(d)) => {
            assert!(d.is_sign_negative());
            assert_eq!(d.to_bits(), (-0.0f64).to_bits());
        }
        other => panic!("expected double, got {other:?}"),
    }

    // Special floats roundtrip
    let mut msg_spec = DynamicMessage::new(desc.clone());
    msg_spec.set(1, Value::Float(f32::NAN));
    msg_spec.set(2, Value::Double(f64::INFINITY));
    let json_spec = msg_spec.to_json().unwrap();
    assert!(json_spec.contains(r#""flt":"NaN""#));
    assert!(json_spec.contains(r#""dbl":"Infinity""#));
    let parsed_spec = DynamicMessage::from_json(desc.clone(), &json_spec).unwrap();
    match parsed_spec.get_singular(1) {
        Some(Value::Float(f)) => assert!(f.is_nan()),
        other => panic!("expected NaN float, got {other:?}"),
    }
    match parsed_spec.get_singular(2) {
        Some(Value::Double(d)) => assert_eq!(*d, f64::INFINITY),
        other => panic!("expected Infinity double, got {other:?}"),
    }
}

#[test]
fn text_map_entry_missing_value_defaults_by_type_and_reparses() {
    // Fuzzer round-trip crash: a map<string,string> entry without `value`
    // used to default to Int32(0), which `to_text` emitted as `value: 0`
    // (unparseable as a string). Missing values must take the entry's typed
    // default so emitted text always reparses.
    let pool = pbrs::gencode::conformance_pool();
    let desc = pool
        .get_message("protobuf_test_messages.proto3.TestAllTypesProto3")
        .expect("proto3 test message");
    let msg = DynamicMessage::from_text(desc.clone(), "map_string_string { key: \"k\" }")
        .expect("entry without value parses");
    let out = msg.to_text().expect("to_text");
    assert!(
        out.contains("value: \"\""),
        "string default must emit as quoted empty string, got: {out:?}"
    );
    DynamicMessage::from_text(desc.clone(), &out).expect("emitted text reparses");
    // Missing key on an int-keyed map defaults to 0, not an empty string.
    let msg2 = DynamicMessage::from_text(desc.clone(), "map_int32_int32 { value: 7 }")
        .expect("entry without key parses");
    let out2 = msg2.to_text().expect("to_text");
    assert!(
        out2.contains("key: 0"),
        "int32 key default must emit as 0, got: {out2:?}"
    );
    DynamicMessage::from_text(desc, &out2).expect("emitted text reparses");
}
