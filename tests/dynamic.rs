//! DynamicMessage and FileDescriptorSet bootstrap.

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
use pbrs::prelude::*;
use pbrs::testdata::Person;
use pbrs::{
    Cardinality, DescriptorPool, DynamicMessage, EnumDescriptor, FieldDescriptor, FieldType,
    FileDescriptor, MapKeyValue, MessageDescriptor, Presence, ProtoString, Serialize, Value,
};

fn person_desc() -> std::sync::Arc<MessageDescriptor> {
    let address = std::sync::Arc::new(
        MessageDescriptor::builder("example.Address")
            .field(FieldDescriptor::new(
                "city",
                1,
                FieldType::String,
                Cardinality::Optional,
                Presence::Implicit,
            ))
            .build(),
    );
    let mut city = FieldDescriptor::new(
        "address",
        6,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    city.message = Some(address);

    let scores_entry = MessageDescriptor::builder("example.Person.ScoresEntry")
        .map_entry(true)
        .field(FieldDescriptor::new(
            "key",
            1,
            FieldType::String,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .field(FieldDescriptor::new(
            "value",
            2,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .build();
    let scores_entry = std::sync::Arc::new(scores_entry);
    let mut scores = FieldDescriptor::new(
        "scores",
        5,
        FieldType::Message,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    scores.is_map = true;
    scores.packed = false;
    scores.message = Some(scores_entry);

    std::sync::Arc::new(
        MessageDescriptor::builder("example.Person")
            .field(FieldDescriptor::new(
                "id",
                1,
                FieldType::Int32,
                Cardinality::Optional,
                Presence::Implicit,
            ))
            .field(FieldDescriptor::new(
                "name",
                2,
                FieldType::String,
                Cardinality::Optional,
                Presence::Implicit,
            ))
            .field(FieldDescriptor::new(
                "email",
                3,
                FieldType::String,
                Cardinality::Optional,
                Presence::Explicit,
            ))
            .field(FieldDescriptor::new(
                "tags",
                4,
                FieldType::String,
                Cardinality::Repeated,
                Presence::Explicit,
            ))
            .field(scores)
            .field(city)
            .build(),
    )
}

#[test]
fn exhaustive_descriptor_literals_remain_external_source_compatible() {
    use std::collections::{BTreeMap, BTreeSet};

    let message = MessageDescriptor {
        name: "Legacy".into(),
        full_name: "example.Legacy".into(),
        fields: BTreeMap::new(),
        fields_by_name: BTreeMap::new(),
        is_map_entry: false,
        oneofs: Vec::new(),
        fields_by_json_name: BTreeMap::new(),
        extension_ranges: Vec::new(),
        reserved_names: BTreeSet::new(),
        file_name: "legacy.proto".into(),
        message_set_wire_format: false,
        options: Vec::new(),
        comments: Default::default(),
        deprecated: false,
    };
    let en = EnumDescriptor {
        name: "Kind".into(),
        full_name: "example.Kind".into(),
        file_name: "legacy.proto".into(),
        values: BTreeMap::new(),
        names: BTreeMap::new(),
        listed: Vec::new(),
        closed: false,
        options: Vec::new(),
        comments: Default::default(),
        value_comments: BTreeMap::new(),
        value_comments_by_name: BTreeMap::new(),
        deprecated: false,
        deprecated_values: BTreeSet::new(),
    };
    let file = FileDescriptor {
        name: "legacy.proto".into(),
        package: "example".into(),
        options: Vec::new(),
        source_code_info: None,
        comments: Default::default(),
        deprecated: false,
    };
    assert_eq!(message.file_name, en.file_name);
    assert_eq!(en.file_name, file.name);
}

#[test]
fn dynamic_matches_typed_wire() {
    let typed = proto!(Person {
        id: 1,
        name: "ada",
        email: "ada@ex",
    });
    let typed_bytes = typed.serialize().unwrap();

    let mut dyn_msg = DynamicMessage::new(person_desc());
    dyn_msg.set(1, Value::Int32(1));
    dyn_msg.set(2, Value::String("ada".into()));
    dyn_msg.set(3, Value::String("ada@ex".into()));
    let dyn_bytes = dyn_msg.serialize().unwrap();
    assert_eq!(dyn_bytes, typed_bytes);

    let parsed = DynamicMessage::parse_with(person_desc(), &typed_bytes).unwrap();
    assert_eq!(parsed.get_singular(1), Some(&Value::Int32(1)));
    match parsed.get_singular(2) {
        Some(Value::String(s)) => assert_eq!(s.as_view(), "ada"),
        other => panic!("bad name {other:?}"),
    }
}

#[test]
fn dynamic_merge_distinguishes_implicit_defaults_from_explicit_updates() {
    let mut current = DynamicMessage::new(person_desc());
    current.set(1, Value::Int32(150));
    current.set(2, Value::String("Ada".into()));
    current.set(3, Value::String("old".into()));
    let key = MapKeyValue::String("score".into());
    current.insert_map(5, key.clone(), Value::Int32(9));

    let mut update = DynamicMessage::new(person_desc());
    update.set(1, Value::Int32(0));
    update.set(2, Value::String("".into()));
    update.set(3, Value::String("".into())); // explicit email
    update.push(4, Value::String("".into()));
    update.insert_map(5, key.clone(), Value::Int32(0));
    update.merge_from_bytes(&[0x78, 7]).unwrap(); // unknown field 15

    let mut expected = current.clone();
    expected
        .merge_from_bytes(&update.serialize().unwrap())
        .unwrap();
    current.merge_from(update.as_view());
    assert_eq!(current.get_singular(1), Some(&Value::Int32(150)));
    assert_eq!(current.get_singular(2), Some(&Value::String("Ada".into())));
    assert_eq!(current.get_singular(3), Some(&Value::String("".into())));
    assert_eq!(
        current.get_repeated(4).unwrap(),
        &[Value::String("".into())]
    );
    assert_eq!(current.get_map(5).unwrap()[&key], Value::Int32(0));
    assert_eq!(current, expected);
    // Google protobuf 7.35.1 (Python upb), including the unknown field.
    assert_eq!(
        current.serialize().unwrap(),
        b"\x08\x96\x01\x12\x03Ada\x1a\x00\x22\x00\x2a\x09\x0a\x05score\x10\x00\x78\x07"
    );

    // An actual occurrence on the wire must still replace the old value.
    current.merge_from_bytes(&[8, 0]).unwrap();
    assert_eq!(current.get_singular(1), Some(&Value::Int32(0)));
}

#[test]
fn dynamic_merge_respects_presence_inside_a_child() {
    let desc = person_desc();
    // The address is present but its city is the implicit empty string.
    let update = DynamicMessage::parse_with(desc.clone(), &[50, 2, 10, 0]).unwrap();
    assert_eq!(update.serialize().unwrap(), [50, 0]);
    let paris = [50, 7, 10, 5, b'P', b'a', b'r', b'i', b's'];
    let mut current = DynamicMessage::parse_with(desc.clone(), &paris).unwrap();
    current.as_mut().merge_from(update.as_view());
    assert_eq!(current.serialize().unwrap(), paris);

    let mut fresh = DynamicMessage::new(desc.clone());
    fresh.merge_from(update.as_view());
    assert_eq!(
        fresh,
        DynamicMessage::parse_with(desc.clone(), &[50, 0]).unwrap()
    );

    current.merge_from_bytes(&[50, 2, 10, 0]).unwrap();
    assert_eq!(current, update);
    #[cfg(feature = "text")]
    assert_eq!(
        DynamicMessage::from_text(desc, r#"address { city: "Paris" } address { city: "" }"#)
            .unwrap(),
        update
    );
}

#[test]
fn dynamic_merge_preserves_negative_zero_and_explicit_oneof_zero() {
    let mut desc = MessageDescriptor::builder("example.Measurement");
    for (number, name) in [(1, "value"), (2, "left"), (3, "right")] {
        let mut field = FieldDescriptor::new(
            name,
            number,
            FieldType::Float,
            Cardinality::Optional,
            Presence::Implicit,
        );
        if number != 1 {
            field.presence = Presence::Explicit;
            field.oneof_index = Some(0);
        }
        desc = desc.field(field);
    }
    let mut desc = desc.build();
    desc.oneofs.push(vec![2, 3]);
    let desc = std::sync::Arc::new(desc);
    let mut current = DynamicMessage::new(desc.clone());
    current.set(2, Value::Float(1.0));
    let mut update = DynamicMessage::new(desc);
    update.set(1, Value::Float(0.0));
    update.set(3, Value::Float(0.0));
    current.merge_from(update.as_view());
    assert!(!current.has(1));
    assert!(!current.has(2));
    assert_eq!(current.get_singular(3), Some(&Value::Float(0.0)));

    update.set(1, Value::Float(-0.0));
    current.merge_from(update.as_view());
    assert_eq!(
        current.serialize().unwrap(),
        [13, 0, 0, 0, 128, 29, 0, 0, 0, 0]
    );
}

#[test]
fn dynamic_merge_applies_presence_in_appended_and_replaced_messages() {
    let person = person_desc();
    let mut people = FieldDescriptor::new(
        "people",
        1,
        FieldType::Message,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    people.message = Some(person.clone());
    let mut value = FieldDescriptor::new(
        "value",
        2,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    value.message = Some(person);
    let entry = MessageDescriptor::builder("example.Book.ByIdEntry")
        .map_entry(true)
        .field(FieldDescriptor::new(
            "key",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .field(value)
        .build();
    let mut by_id = FieldDescriptor::new(
        "by_id",
        2,
        FieldType::Message,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    by_id.is_map = true;
    by_id.message = Some(std::sync::Arc::new(entry));
    let desc = std::sync::Arc::new(
        MessageDescriptor::builder("example.Book")
            .field(people)
            .field(by_id)
            .build(),
    );

    // One person in the list and one map value with two wire occurrences.
    // The latter must apply the second id (zero) before the typed merge.
    let update = DynamicMessage::parse_with(
        desc.clone(),
        &[10, 2, 8, 0, 18, 10, 8, 1, 18, 2, 8, 7, 18, 2, 8, 0],
    )
    .unwrap();
    let bytes = update.serialize().unwrap();
    assert_eq!(bytes, [10, 0, 18, 4, 8, 1, 18, 0]);
    for initial in [&[][..], &[10, 2, 8, 9, 18, 6, 8, 1, 18, 2, 8, 7]] {
        let mut current = DynamicMessage::parse_with(desc.clone(), initial).unwrap();
        let mut expected = current.clone();
        expected.merge_from_bytes(&bytes).unwrap();
        current.merge_from(update.as_view());
        assert_eq!(current, expected);
    }
}

#[test]
fn dynamic_message_trait_parse() {
    let bytes = proto!(Person { id: 4, name: "x" }).serialize().unwrap();
    // Default DynamicMessage has an empty descriptor; parse_with is the real entry.
    let msg = DynamicMessage::parse_with(person_desc(), &bytes).unwrap();
    assert_eq!(msg.get_singular(1), Some(&Value::Int32(4)));
    let _ = msg.as_view();
}

#[test]
fn dynamic_unknown_and_repeated() {
    let mut msg = DynamicMessage::new(person_desc());
    msg.push(4, Value::String("a".into()));
    msg.push(4, Value::String("b".into()));
    let bytes = msg.serialize().unwrap();
    let parsed = DynamicMessage::parse_with(person_desc(), &bytes).unwrap();
    let tags = parsed.get_repeated(4).unwrap();
    assert_eq!(tags.len(), 2);
}

#[test]
fn dynamic_map() {
    let mut msg = DynamicMessage::new(person_desc());
    msg.insert_map(5, MapKeyValue::String("k".into()), Value::Int32(3));
    let bytes = msg.serialize().unwrap();
    let parsed = DynamicMessage::parse_with(person_desc(), &bytes).unwrap();
    let map = parsed.get_map(5).unwrap();
    assert_eq!(
        map.get(&MapKeyValue::String("k".into())),
        Some(&Value::Int32(3))
    );
}

#[test]
fn file_descriptor_set_bootstrap() {
    // Hand-rolled FileDescriptorSet for:
    //   syntax = "proto3";
    //   package example;
    //   message Mini { int32 id = 1; }
    let mut fds = Vec::new();
    let mut file = Vec::new();
    // package = "example" (field 2)
    protobuf_test_encode_string(&mut file, 2, "example");
    // syntax = "proto3" (field 12)
    protobuf_test_encode_string(&mut file, 12, "proto3");
    // message_type (field 4)
    let mut msg = Vec::new();
    protobuf_test_encode_string(&mut msg, 1, "Mini");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "id");
    protobuf_test_encode_varint(&mut field, 3, 1); // number
    protobuf_test_encode_varint(&mut field, 4, 1); // LABEL_OPTIONAL
    protobuf_test_encode_varint(&mut field, 5, 5); // TYPE_INT32
    protobuf_test_encode_len(&mut msg, 2, &field);
    protobuf_test_encode_len(&mut file, 4, &msg);
    protobuf_test_encode_len(&mut fds, 1, &file);

    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("fds");
    let desc = pool.get_message("example.Mini").expect("example.Mini");
    let mut dyn_msg = DynamicMessage::new(desc);
    dyn_msg.set(1, Value::Int32(42));
    let bytes = dyn_msg.serialize().unwrap();
    assert_eq!(bytes, vec![0x08, 42]);
    let parsed =
        DynamicMessage::parse_with(pool.get_message("example.Mini").unwrap(), &bytes).unwrap();
    assert_eq!(parsed.get_singular(1), Some(&Value::Int32(42)));
}

#[test]
fn enum_deprecation_is_independent_of_alias_options() {
    // Pinned descriptor.proto: EnumOptions.allow_alias = 2; deprecated = 3.
    for syntax in ["proto2", "proto3"] {
        for allow_alias in [None, Some(false), Some(true)] {
            for deprecated in [None, Some(false), Some(true)] {
                let mut file = Vec::new();
                protobuf_test_encode_string(&mut file, 1, "enum_options.proto");
                protobuf_test_encode_string(&mut file, 2, "example");
                protobuf_test_encode_string(&mut file, 12, syntax);
                let mut enum_ty = Vec::new();
                protobuf_test_encode_string(&mut enum_ty, 1, "Kind");
                let mut value = Vec::new();
                protobuf_test_encode_string(&mut value, 1, "ZERO");
                protobuf_test_encode_varint(&mut value, 2, 0);
                protobuf_test_encode_len(&mut enum_ty, 2, &value);
                let mut options = Vec::new();
                if let Some(enabled) = allow_alias {
                    protobuf_test_encode_varint(&mut options, 2, u64::from(enabled));
                }
                if let Some(enabled) = deprecated {
                    protobuf_test_encode_varint(&mut options, 3, u64::from(enabled));
                }
                protobuf_test_encode_len(&mut options, 50002, b"custom enum option");
                protobuf_test_encode_len(&mut enum_ty, 3, &options);
                protobuf_test_encode_len(&mut file, 5, &enum_ty);
                let mut fds = Vec::new();
                protobuf_test_encode_len(&mut fds, 1, &file);

                let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("enum options");
                let desc = pool.get_enum("example.Kind").expect("Kind");
                assert_eq!(
                    desc.is_deprecated(),
                    deprecated.unwrap_or(false),
                    "{syntax}: allow_alias={allow_alias:?}, deprecated={deprecated:?}"
                );
                assert_eq!(desc.closed, syntax == "proto2");
                assert_eq!(
                    desc.custom_option(50002),
                    Some(b"custom enum option".as_slice())
                );

                #[cfg(feature = "codegen")]
                {
                    let generated = pbrs::codegen::generate_from_file_descriptor_set(
                        &fds,
                        &["enum_options.proto".to_string()],
                    )
                    .expect("generate enum options");
                    let content = &generated
                        .iter()
                        .find(|(name, _)| name.ends_with("enum_options.rs"))
                        .expect("generated enum options file")
                        .1;
                    assert_eq!(
                        content.contains("#[deprecated]\n#[repr(transparent)]"),
                        deprecated.unwrap_or(false),
                        "generated {syntax}: allow_alias={allow_alias:?}, deprecated={deprecated:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn file_descriptor_set_keeps_custom_options() {
    // FileDescriptorProto.options is field 8 (FileOptions).
    // DescriptorProto.options is field 7 (MessageOptions).
    // FieldDescriptorProto.options is field 8 (FieldOptions).
    // EnumDescriptorProto.options is field 3 (EnumOptions).
    // MethodDescriptorProto.options is field 4 (MethodOptions).
    // Tags below are not standard option fields; they must survive
    // from_file_descriptor_set instead of being skip_field'd.
    let mut fds = Vec::new();
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "example.proto");
    protobuf_test_encode_string(&mut file, 2, "example");
    protobuf_test_encode_string(&mut file, 12, "proto3");
    let mut msg = Vec::new();
    protobuf_test_encode_string(&mut msg, 1, "Mini");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "id");
    protobuf_test_encode_varint(&mut field, 3, 1);
    protobuf_test_encode_varint(&mut field, 4, 1);
    protobuf_test_encode_varint(&mut field, 5, 5);
    let mut field_opts = Vec::new();
    protobuf_test_encode_len(&mut field_opts, 9999, b"xyz");
    protobuf_test_encode_len(&mut field, 8, &field_opts);
    protobuf_test_encode_len(&mut msg, 2, &field);
    let mut msg_opts = Vec::new();
    protobuf_test_encode_len(&mut msg_opts, 51206, b"abc");
    protobuf_test_encode_len(&mut msg, 7, &msg_opts);
    protobuf_test_encode_len(&mut file, 4, &msg);
    let mut enum_ty = Vec::new();
    protobuf_test_encode_string(&mut enum_ty, 1, "Kind");
    let mut enum_val = Vec::new();
    protobuf_test_encode_string(&mut enum_val, 1, "ZERO");
    protobuf_test_encode_varint(&mut enum_val, 2, 0);
    protobuf_test_encode_len(&mut enum_ty, 2, &enum_val);
    let mut enum_opts = Vec::new();
    protobuf_test_encode_len(&mut enum_opts, 50002, b"en");
    protobuf_test_encode_len(&mut enum_ty, 3, &enum_opts);
    protobuf_test_encode_len(&mut file, 5, &enum_ty);
    let mut method = Vec::new();
    protobuf_test_encode_string(&mut method, 1, "Ping");
    protobuf_test_encode_string(&mut method, 2, ".example.Mini");
    protobuf_test_encode_string(&mut method, 3, ".example.Mini");
    let mut method_opts = Vec::new();
    protobuf_test_encode_len(&mut method_opts, 50003, b"mn");
    protobuf_test_encode_len(&mut method, 4, &method_opts);
    let mut service = Vec::new();
    protobuf_test_encode_string(&mut service, 1, "Greeter");
    protobuf_test_encode_len(&mut service, 2, &method);
    protobuf_test_encode_len(&mut file, 6, &service);
    let mut file_opts = Vec::new();
    protobuf_test_encode_len(&mut file_opts, 50001, b"fl");
    protobuf_test_encode_len(&mut file, 8, &file_opts);
    protobuf_test_encode_len(&mut fds, 1, &file);

    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("fds");
    let desc = pool.get_message("example.Mini").expect("example.Mini");
    assert_eq!(desc.custom_option(51206), Some(b"abc".as_slice()));
    let id = desc.field(1).expect("id");
    assert_eq!(id.custom_option(9999), Some(b"xyz".as_slice()));
    let file_desc = pool.get_file("example.proto").expect("example.proto");
    assert_eq!(file_desc.custom_option(50001), Some(b"fl".as_slice()));
    let kind = pool.get_enum("example.Kind").expect("example.Kind");
    assert_eq!(kind.custom_option(50002), Some(b"en".as_slice()));
    let svc = pool
        .get_service("example.Greeter")
        .expect("example.Greeter");
    assert_eq!(svc.methods.len(), 1);
    assert_eq!(svc.methods[0].custom_option(50003), Some(b"mn".as_slice()));
}

fn protobuf_test_encode_varint(out: &mut Vec<u8>, number: u32, value: u64) {
    encode_tag_for_test(out, number, 0);
    encode_varint_for_test(out, value);
}

fn protobuf_test_encode_string(out: &mut Vec<u8>, number: u32, s: &str) {
    protobuf_test_encode_len(out, number, s.as_bytes());
}

fn protobuf_test_encode_len(out: &mut Vec<u8>, number: u32, payload: &[u8]) {
    encode_tag_for_test(out, number, 2);
    encode_varint_for_test(out, payload.len() as u64);
    out.extend_from_slice(payload);
}

fn encode_tag_for_test(out: &mut Vec<u8>, number: u32, wire: u32) {
    encode_varint_for_test(out, u64::from((number << 3) | wire));
}

fn encode_varint_for_test(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut b = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            b |= 0x80;
        }
        out.push(b);
        if value == 0 {
            break;
        }
    }
}

fn encode_location_for_test(
    out: &mut Vec<u8>,
    path: &[i32],
    span: &[i32],
    leading_comments: Option<&str>,
    trailing_comments: Option<&str>,
    leading_detached: &[&str],
) {
    let mut loc = Vec::new();
    let mut path_bytes = Vec::new();
    for &p in path {
        encode_varint_for_test(&mut path_bytes, p as u64);
    }
    protobuf_test_encode_len(&mut loc, 1, &path_bytes);

    let mut span_bytes = Vec::new();
    for &s in span {
        encode_varint_for_test(&mut span_bytes, s as u64);
    }
    protobuf_test_encode_len(&mut loc, 2, &span_bytes);

    if let Some(lc) = leading_comments {
        protobuf_test_encode_string(&mut loc, 3, lc);
    }
    if let Some(tc) = trailing_comments {
        protobuf_test_encode_string(&mut loc, 4, tc);
    }
    for &ld in leading_detached {
        protobuf_test_encode_string(&mut loc, 6, ld);
    }

    protobuf_test_encode_len(out, 1, &loc);
}

fn build_source_info_file_and_fds() -> (Vec<u8>, Vec<u8>) {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "test_source.proto");
    protobuf_test_encode_string(&mut file, 2, "pkg");
    protobuf_test_encode_string(&mut file, 12, "proto3");

    // FileOptions: field 8 (deprecated = 23, custom = 50001)
    let mut file_opts = Vec::new();
    protobuf_test_encode_varint(&mut file_opts, 23, 1);
    protobuf_test_encode_len(&mut file_opts, 50001, b"fl");
    protobuf_test_encode_len(&mut file, 8, &file_opts);

    // Message Outer: field 4 of file
    let mut outer = Vec::new();
    protobuf_test_encode_string(&mut outer, 1, "Outer");

    // MessageOptions: field 7 (deprecated = 3, custom = 51206)
    let mut msg_opts = Vec::new();
    protobuf_test_encode_varint(&mut msg_opts, 3, 1);
    protobuf_test_encode_len(&mut msg_opts, 51206, b"abc");
    protobuf_test_encode_len(&mut outer, 7, &msg_opts);

    // outer_field: field 2 of Outer (index 0)
    let mut f1 = Vec::new();
    protobuf_test_encode_string(&mut f1, 1, "outer_field");
    protobuf_test_encode_varint(&mut f1, 3, 1);
    protobuf_test_encode_varint(&mut f1, 4, 1);
    protobuf_test_encode_varint(&mut f1, 5, 9);
    let mut f1_opts = Vec::new();
    protobuf_test_encode_varint(&mut f1_opts, 3, 1);
    protobuf_test_encode_len(&mut f1_opts, 9999, b"xyz");
    protobuf_test_encode_len(&mut f1, 8, &f1_opts);
    protobuf_test_encode_len(&mut outer, 2, &f1);

    // Nested Message Inner: field 3 of Outer (index 0 in nested_type)
    let mut inner = Vec::new();
    protobuf_test_encode_string(&mut inner, 1, "Inner");
    let mut inner_f = Vec::new();
    protobuf_test_encode_string(&mut inner_f, 1, "inner_field");
    protobuf_test_encode_varint(&mut inner_f, 3, 1);
    protobuf_test_encode_varint(&mut inner_f, 4, 1);
    protobuf_test_encode_varint(&mut inner_f, 5, 5);
    protobuf_test_encode_len(&mut inner, 2, &inner_f);
    protobuf_test_encode_len(&mut outer, 3, &inner);

    // Nested Enum NestedEnum: field 4 of Outer (index 0 in enum_type)
    let mut nested_enum = Vec::new();
    protobuf_test_encode_string(&mut nested_enum, 1, "NestedEnum");
    let mut ne_val = Vec::new();
    protobuf_test_encode_string(&mut ne_val, 1, "NESTED_ZERO");
    protobuf_test_encode_varint(&mut ne_val, 2, 0);
    protobuf_test_encode_len(&mut nested_enum, 2, &ne_val);
    protobuf_test_encode_len(&mut outer, 4, &nested_enum);

    protobuf_test_encode_len(&mut file, 4, &outer);

    // TopEnum: field 5 of file (index 0 in enum_type)
    let mut top_enum = Vec::new();
    protobuf_test_encode_string(&mut top_enum, 1, "TopEnum");
    let mut enum_opts = Vec::new();
    protobuf_test_encode_varint(&mut enum_opts, 3, 1); // EnumOptions.deprecated
    protobuf_test_encode_len(&mut enum_opts, 50002, b"en");
    protobuf_test_encode_len(&mut top_enum, 3, &enum_opts);
    let mut ev0 = Vec::new();
    protobuf_test_encode_string(&mut ev0, 1, "ZERO");
    protobuf_test_encode_varint(&mut ev0, 2, 0);
    let mut ev0_opts = Vec::new();
    protobuf_test_encode_varint(&mut ev0_opts, 1, 1);
    protobuf_test_encode_len(&mut ev0, 3, &ev0_opts);
    protobuf_test_encode_len(&mut top_enum, 2, &ev0);
    let mut ev1 = Vec::new();
    protobuf_test_encode_string(&mut ev1, 1, "ONE");
    protobuf_test_encode_varint(&mut ev1, 2, 1);
    protobuf_test_encode_len(&mut top_enum, 2, &ev1);
    protobuf_test_encode_len(&mut file, 5, &top_enum);

    // Service: field 6 of file (index 0 in service)
    let mut svc = Vec::new();
    protobuf_test_encode_string(&mut svc, 1, "TestService");
    let mut svc_opts = Vec::new();
    protobuf_test_encode_varint(&mut svc_opts, 33, 1);
    protobuf_test_encode_len(&mut svc, 3, &svc_opts);
    let mut m = Vec::new();
    protobuf_test_encode_string(&mut m, 1, "DoSomething");
    protobuf_test_encode_string(&mut m, 2, ".pkg.Outer");
    protobuf_test_encode_string(&mut m, 3, ".pkg.Outer");
    let mut m_opts = Vec::new();
    protobuf_test_encode_varint(&mut m_opts, 33, 1);
    protobuf_test_encode_len(&mut m_opts, 50003, b"mn");
    protobuf_test_encode_len(&mut m, 4, &m_opts);
    protobuf_test_encode_len(&mut svc, 2, &m);
    protobuf_test_encode_len(&mut file, 6, &svc);

    // SourceCodeInfo: field 9 of file
    let mut sci = Vec::new();
    encode_location_for_test(
        &mut sci,
        &[],
        &[1, 0, 50, 0],
        Some(" File leading comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[4, 0],
        &[5, 0, 20, 1],
        Some(" Outer message comment\n"),
        Some(" Outer trailing comment"),
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[4, 0, 2, 0],
        &[7, 2, 7, 30],
        Some(" outer_field comment\n"),
        Some(" field trailing"),
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[4, 0, 3, 0],
        &[10, 2, 15, 2],
        Some(" Inner message comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[4, 0, 3, 0, 2, 0],
        &[12, 4, 12, 25],
        Some(" inner_field comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[4, 0, 4, 0],
        &[17, 2, 19, 2],
        Some(" NestedEnum comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[4, 0, 4, 0, 2, 0],
        &[18, 4, 18, 20],
        Some(" NESTED_ZERO comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[5, 0],
        &[22, 0, 26, 1],
        Some(" TopEnum comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[5, 0, 2, 0],
        &[23, 2, 23, 15],
        Some(" ZERO comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[5, 0, 2, 1],
        &[24, 2, 24, 15],
        Some(" ONE comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[6, 0],
        &[28, 0, 32, 1],
        Some(" TestService comment\n"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut sci,
        &[6, 0, 2, 0],
        &[30, 2, 30, 45],
        Some(" DoSomething comment\n"),
        Some(" method trailing"),
        &[],
    );

    protobuf_test_encode_len(&mut file, 9, &sci);

    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);
    (file, fds)
}

#[test]
fn source_code_info_and_deprecation_preserved() {
    let (_file, fds) = build_source_info_file_and_fds();
    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("fds");

    // 1. FileDescriptor
    let file = pool.get_file("test_source.proto").expect("file");
    assert!(file.is_deprecated());
    assert_eq!(file.custom_option(50001), Some(b"fl".as_slice()));
    assert_eq!(file.leading_comments(), Some(" File leading comment\n"));
    assert!(file.source_code_info().is_some());
    let sci = file.source_code_info().unwrap();
    assert!(sci.find_location(&[4, 0]).is_some());
    assert_eq!(sci.find_location(&[4, 0]).unwrap().span, vec![5, 0, 20, 1]);

    // 2. Top-level message and field
    let outer = pool.get_message("pkg.Outer").expect("pkg.Outer");
    assert!(outer.is_deprecated());
    assert_eq!(outer.custom_option(51206), Some(b"abc".as_slice()));
    assert_eq!(outer.leading_comments(), Some(" Outer message comment\n"));
    assert_eq!(outer.trailing_comments(), Some(" Outer trailing comment"));
    assert_eq!(outer.span(), &[5, 0, 20, 1]);

    let f1 = outer.field(1).expect("outer_field");
    assert!(f1.is_deprecated());
    assert_eq!(f1.custom_option(9999), Some(b"xyz".as_slice()));
    assert_eq!(f1.leading_comments(), Some(" outer_field comment\n"));
    assert_eq!(f1.trailing_comments(), Some(" field trailing"));
    assert_eq!(f1.span(), &[7, 2, 7, 30]);

    // 3. Nested message and field
    let inner = pool
        .get_message("pkg.Outer.Inner")
        .expect("pkg.Outer.Inner");
    assert!(!inner.is_deprecated());
    assert_eq!(inner.leading_comments(), Some(" Inner message comment\n"));
    assert_eq!(inner.span(), &[10, 2, 15, 2]);

    let inner_f = inner.field(1).expect("inner_field");
    assert_eq!(inner_f.leading_comments(), Some(" inner_field comment\n"));
    assert_eq!(inner_f.span(), &[12, 4, 12, 25]);

    // 4. Nested enum and value
    let ne = pool.get_enum("pkg.Outer.NestedEnum").expect("NestedEnum");
    assert_eq!(ne.leading_comments(), Some(" NestedEnum comment\n"));
    assert_eq!(ne.span(), &[17, 2, 19, 2]);
    let ne_v0 = ne.value_comments(0).expect("NESTED_ZERO comments");
    assert_eq!(ne_v0.leading(), Some(" NESTED_ZERO comment\n"));

    // 5. Top-level enum and values
    let te = pool.get_enum("pkg.TopEnum").expect("TopEnum");
    assert!(te.is_deprecated());
    assert_eq!(te.custom_option(50002), Some(b"en".as_slice()));
    assert_eq!(te.leading_comments(), Some(" TopEnum comment\n"));
    assert_eq!(te.span(), &[22, 0, 26, 1]);
    assert!(te.is_value_deprecated(0));
    assert!(!te.is_value_deprecated(1));
    let te_v0 = te.value_comments(0).expect("ZERO comments");
    assert_eq!(te_v0.leading(), Some(" ZERO comment\n"));
    let te_v1 = te.value_comments(1).expect("ONE comments");
    assert_eq!(te_v1.leading(), Some(" ONE comment\n"));

    // 6. Service and method
    let svc = pool.get_service("pkg.TestService").expect("TestService");
    assert!(svc.is_deprecated());
    assert_eq!(svc.leading_comments(), Some(" TestService comment\n"));
    assert_eq!(svc.span(), &[28, 0, 32, 1]);
    assert_eq!(svc.methods.len(), 1);

    let m = &svc.methods[0];
    assert!(m.is_deprecated());
    assert_eq!(m.custom_option(50003), Some(b"mn".as_slice()));
    assert_eq!(m.leading_comments(), Some(" DoSomething comment\n"));
    assert_eq!(m.trailing_comments(), Some(" method trailing"));
    assert_eq!(m.span(), &[30, 2, 30, 45]);
}

#[test]
fn raw_locations_survive_comment_merging_and_name_fallback() {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "locations.proto");
    let mut msg = Vec::new();
    protobuf_test_encode_string(&mut msg, 1, "Record");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "id");
    protobuf_test_encode_varint(&mut field, 3, 1); // number
    protobuf_test_encode_varint(&mut field, 4, 1); // optional
    protobuf_test_encode_varint(&mut field, 5, 5); // int32
    protobuf_test_encode_len(&mut msg, 2, &field);
    protobuf_test_encode_len(&mut file, 4, &msg);

    let mut info = Vec::new();
    let message_path = &[4, 0];
    encode_location_for_test(
        &mut info,
        message_path,
        &[0, 0, 2, 1],
        Some("first"),
        None,
        &[],
    );
    encode_location_for_test(
        &mut info,
        message_path,
        &[0, 8, 14],
        Some("second"),
        Some("end"),
        &["note"],
    );
    encode_location_for_test(&mut info, &[4, 0, 2, 0], &[1, 2, 18], None, None, &[]);
    encode_location_for_test(
        &mut info,
        &[4, 0, 2, 0, 1],
        &[1, 8, 10],
        Some("identifier"),
        None,
        &[],
    );
    protobuf_test_encode_len(&mut file, 9, &info);
    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);

    let pool = DescriptorPool::from_file_descriptor_set(&fds).unwrap();
    drop(fds);
    let file = pool.get_file("locations.proto").unwrap();
    let record = pool.get_message("Record").unwrap();
    drop(pool);

    // SourceCodeInfo retains every entry in order, even for duplicate paths.
    let raw = file.source_code_info().unwrap();
    assert_eq!(raw.locations.len(), 4);
    assert_eq!(raw.find_location(message_path), Some(&raw.locations[0]));
    assert_eq!(raw.locations[0].leading_comments.as_deref(), Some("first"));
    assert!(raw.locations[0].trailing_comments.is_none());
    assert_eq!(raw.locations[1].leading_comments.as_deref(), Some("second"));
    assert_eq!(raw.locations[1].span, [0, 8, 14]);
    assert_eq!(raw.locations[1].leading_detached_comments, ["note"]);

    // Attached comments combine entries and prefer the declaration's span.
    assert_eq!(record.span(), [0, 0, 2, 1]);
    assert_eq!(record.leading_comments(), Some("first"));
    assert_eq!(record.trailing_comments(), Some("end"));
    assert_eq!(
        record.comments.leading.as_deref(),
        record.leading_comments()
    );
    assert_eq!(
        record.comments.trailing.as_deref(),
        record.trailing_comments()
    );
    assert_eq!(record.comments.leading_detached_comments, ["note"]);
    let id = record.field(1).unwrap();
    assert_eq!(id.leading_comments(), Some("identifier"));
    assert_eq!(id.span(), [1, 2, 18]);
    assert!(raw.locations[2].leading_comments.is_none());
}

#[cfg(feature = "codegen")]
#[test]
fn source_code_info_codegen_doc_comments() {
    let (file, _fds) = build_source_info_file_and_fds();

    let mut req = Vec::new();
    protobuf_test_encode_string(&mut req, 1, "test_source.proto");
    protobuf_test_encode_len(&mut req, 15, &file);

    let files = pbrs::codegen::generate_from_code_generator_request(&req)
        .expect("generate_from_code_generator_request");
    assert!(!files.is_empty());
    let (_filename, content) = files
        .iter()
        .find(|(name, _)| name.ends_with("test_source.rs"))
        .or_else(|| files.first())
        .expect("generated file content");

    // Message Outer doc comments and deprecation
    assert!(
        content.contains("/// Outer message comment"),
        "missing Outer doc comment: {content}"
    );
    assert!(
        content.contains("/// Outer trailing comment"),
        "missing Outer trailing doc: {content}"
    );
    assert!(
        content.contains(
            "#[deprecated]\n#[derive(::core::clone::Clone, ::core::fmt::Debug)]\npub struct Outer"
        ),
        "missing Outer #[deprecated]: {content}"
    );

    // Field outer_field doc comments and deprecation
    assert!(
        content.contains("/// outer_field comment"),
        "missing outer_field doc: {content}"
    );
    assert!(
        content.contains("/// field trailing"),
        "missing outer_field trailing doc: {content}"
    );
    assert!(
        content.contains("#[deprecated]\n    pub fn outer_field"),
        "missing outer_field #[deprecated]: {content}"
    );

    // Nested message Inner
    assert!(
        content.contains("/// Inner message comment"),
        "missing Inner doc: {content}"
    );
    assert!(
        content.contains("/// inner_field comment"),
        "missing inner_field doc: {content}"
    );

    // TopEnum doc comments and deprecation
    assert!(
        content.contains("/// TopEnum comment"),
        "missing TopEnum doc: {content}"
    );
    assert!(
        content.contains("#[deprecated]\n#[repr(transparent)]"),
        "missing TopEnum #[deprecated]: {content}"
    );
    assert!(
        content.contains("pub struct TopEnum(pub i32);"),
        "missing TopEnum struct: {content}"
    );
    assert!(
        content.contains("/// ZERO comment"),
        "missing ZERO doc: {content}"
    );
    assert!(
        content.contains("#[deprecated]\n    pub const Zero"),
        "missing ZERO #[deprecated]: {content}"
    );
    assert!(
        content.contains("/// ONE comment"),
        "missing ONE doc: {content}"
    );

    // NestedEnum doc comments
    assert!(
        content.contains("/// NestedEnum comment"),
        "missing NestedEnum doc: {content}"
    );
    assert!(
        content.contains("/// NESTED_ZERO comment"),
        "missing NESTED_ZERO doc: {content}"
    );

    // Service doc comments and deprecation
    assert!(
        content.contains("/// TestService comment"),
        "missing TestService doc: {content}"
    );
    assert!(
        content.contains("/// DoSomething comment"),
        "missing DoSomething doc: {content}"
    );
}

#[cfg(feature = "codegen")]
#[test]
fn codegen_config_include_source_info() {
    let mut config = pbrs::codegen::Config::new();
    config.include_source_info(true);
    config.preserve_comments(true);
}

fn edition2024_fds(name: &str) -> DescriptorPool {
    let path = format!("tests/fixtures/edition2024/fds/{name}.fds");
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .expect("pinned Edition 2024 descriptor set");
    DescriptorPool::from_file_descriptor_set(&bytes).expect("valid Edition 2024 descriptor set")
}

fn file_feature_values(pool: &DescriptorPool, name: &str) -> (i32, u32, u32, u32) {
    (
        pool.file_edition(name).expect("file edition"),
        pool.file_json_format(name).expect("file JSON format"),
        pool.file_naming_style(name).expect("file naming style"),
        pool.file_default_symbol_visibility(name)
            .expect("file default visibility"),
    )
}

fn symbol_feature_values(pool: &DescriptorPool, name: &str) -> (u32, u32, u32, u32) {
    (
        pool.symbol_json_format(name).expect("symbol JSON format"),
        pool.symbol_naming_style(name).expect("symbol naming style"),
        pool.declared_symbol_visibility(name)
            .expect("declared visibility"),
        pool.effective_symbol_visibility(name)
            .expect("effective visibility"),
    )
}

fn edition2024_wire(name: &str) -> Vec<u8> {
    let path = format!("tests/fixtures/edition2024/bin/{name}.bin");
    std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .expect("pinned Edition 2024 wire vector")
}

#[cfg(feature = "json")]
fn edition2024_assert_field_oracle(field: &FieldDescriptor, expected: &serde_json::Value) {
    assert_eq!(field.name, expected["name"].as_str().expect("field name"));
    assert_eq!(
        u64::from(field.number),
        expected["number"],
        "{}",
        field.name
    );
    let expected_type = match expected["type"].as_str().expect("field type") {
        "TYPE_INT32" => FieldType::Int32,
        "TYPE_INT64" => FieldType::Int64,
        "TYPE_UINT32" => FieldType::Uint32,
        "TYPE_UINT64" => FieldType::Uint64,
        "TYPE_BOOL" => FieldType::Bool,
        "TYPE_STRING" => FieldType::String,
        "TYPE_BYTES" => FieldType::Bytes,
        "TYPE_MESSAGE" => FieldType::Message,
        "TYPE_ENUM" => FieldType::Enum,
        other => panic!("unhandled reference field type {other}"),
    };
    assert_eq!(field.field_type, expected_type, "{}", field.name);
    if let Some(name) = expected["type_name"].as_str() {
        assert_eq!(
            field
                .type_name
                .as_deref()
                .map(|name| name.trim_start_matches('.')),
            Some(name),
            "{}",
            field.name
        );
    }
    if let Some(cardinality) = expected["cardinality"].as_str() {
        assert_eq!(
            field.cardinality,
            match cardinality {
                "OPTIONAL" => Cardinality::Optional,
                "REQUIRED" => Cardinality::Required,
                "REPEATED" => Cardinality::Repeated,
                other => panic!("unhandled reference cardinality {other}"),
            },
            "{}",
            field.name
        );
    }
    if let Some(presence) = expected["presence"].as_str() {
        assert_eq!(
            field.presence,
            match presence {
                "EXPLICIT" => Presence::Explicit,
                "IMPLICIT" => Presence::Implicit,
                other => panic!("unhandled reference presence {other}"),
            },
            "{}",
            field.name
        );
    }
    for (actual, key) in [
        (field.packed, "packed"),
        (field.utf8_validate, "utf8_validate"),
        (field.delimited, "delimited"),
        (field.is_map, "is_map"),
    ] {
        if let Some(value) = expected.get(key) {
            assert_eq!(
                actual,
                value.as_bool().expect("boolean oracle"),
                "{}.{key}",
                field.name
            );
        }
    }
    if let Some(default) = expected["default_value"].as_str() {
        assert_eq!(field.default.as_deref(), Some(default), "{}", field.name);
    }
    if let Some(extendee) = expected["extendee"].as_str() {
        assert_eq!(
            field
                .extendee
                .as_deref()
                .map(|name| name.trim_start_matches('.')),
            Some(extendee),
            "{}",
            field.name
        );
    }
}

#[cfg(feature = "json")]
fn edition2024_assert_symbol_oracle(
    pool: &DescriptorPool,
    expected: &serde_json::Value,
    name: &str,
) {
    if let Some(visibility) = expected["visibility"]
        .as_str()
        .or_else(|| expected["effective_visibility"].as_str())
    {
        let visibility = match visibility {
            "LOCAL" => 1,
            "EXPORT" => 2,
            other => panic!("unhandled effective visibility {other}"),
        };
        assert_eq!(
            pool.effective_symbol_visibility(name),
            Some(visibility),
            "{name}"
        );
    }
    if let Some(declared) = expected["declared_visibility"].as_str() {
        let value = match declared {
            "UNSET" => 0,
            "LOCAL" => 1,
            "EXPORT" => 2,
            other => panic!("unhandled declared visibility {other}"),
        };
        assert_eq!(pool.declared_symbol_visibility(name), Some(value), "{name}");
    }
    if let Some(json_format) = expected["json_format"].as_str() {
        let value = match json_format {
            "ALLOW" => 1,
            "LEGACY_BEST_EFFORT" => 2,
            other => panic!("unhandled JSON format {other}"),
        };
        assert_eq!(pool.symbol_json_format(name), Some(value), "{name}");
    }
    assert_eq!(pool.symbol_naming_style(name), Some(1), "{name}");
}

#[cfg(feature = "json")]
fn edition2024_assert_enum_oracle(
    pool: &DescriptorPool,
    expected: &serde_json::Value,
    parent: &str,
) {
    let name = expected["full_name"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{parent}.{}", expected["name"].as_str().expect("enum name")));
    let en = pool.get_enum(&name).expect("reference enum");
    edition2024_assert_symbol_oracle(pool, expected, &name);
    if let Some(closed) = expected.get("closed") {
        assert_eq!(
            en.closed,
            closed.as_bool().expect("enum openness"),
            "{name}"
        );
    }
    if let Some(values) = expected["values"].as_array() {
        assert_eq!(en.listed.len(), values.len(), "{name}");
        for ((number, enum_name), value) in en.listed.iter().zip(values) {
            assert_eq!(i64::from(*number), value["number"], "{name}");
            assert_eq!(
                enum_name,
                value["name"].as_str().expect("enum value"),
                "{name}"
            );
        }
    }
}

#[cfg(feature = "json")]
fn edition2024_assert_message_oracle(
    pool: &DescriptorPool,
    expected: &serde_json::Value,
    parent: &str,
) {
    let name = expected["full_name"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "{parent}.{}",
                expected["name"].as_str().expect("message name")
            )
        });
    let msg = pool.get_message(&name).expect("reference message");
    edition2024_assert_symbol_oracle(pool, expected, &name);
    if let Some(fields) = expected["fields"].as_array() {
        for field in fields {
            let number = u32::try_from(field["number"].as_u64().expect("field number"))
                .expect("valid field number");
            edition2024_assert_field_oracle(msg.field(number).expect("reference field"), field);
        }
    }
    if let Some(ranges) = expected["extension_ranges"].as_array() {
        assert_eq!(msg.extension_ranges.len(), ranges.len(), "{name}");
        for ((start, end), range) in msg.extension_ranges.iter().zip(ranges) {
            assert_eq!(u64::from(*start), range[0], "{name}");
            assert_eq!(u64::from(end - 1), range[1], "{name}");
        }
    }
    if let Some(extensions) = expected["nested_extensions"].as_array() {
        for ext in extensions {
            let full_name = format!("{name}.{}", ext["name"].as_str().expect("extension name"));
            let (owner, field) = pool.get_extension(&full_name).expect("nested extension");
            assert_eq!(owner.full_name, ext["extendee"].as_str().unwrap(), "{name}");
            edition2024_assert_field_oracle(&field, ext);
        }
    }
    if let Some(nested) = expected["nested_messages"].as_array() {
        for child in nested {
            edition2024_assert_message_oracle(pool, child, &name);
        }
    }
    if let Some(nested) = expected["nested_enums"].as_array() {
        for child in nested {
            edition2024_assert_enum_oracle(pool, child, &name);
        }
    }
}

#[cfg(feature = "json")]
#[test]
fn edition2024_resolved_descriptors_match_complete_fixture_oracles() {
    for name in [
        "defaults",
        "overrides",
        "inheritance",
        "visibility",
        "extensions",
    ] {
        let path = format!("tests/fixtures/edition2024/expectations/{name}.json");
        let expected: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
                .expect("reference expectation"),
        )
        .expect("reference JSON");
        let pool = edition2024_fds(name);
        let package = expected["package"].as_str().expect("package");
        assert_eq!(
            file_feature_values(&pool, expected["file"].as_str().expect("file name")),
            (1001, 1, 1, 2),
            "{name}"
        );
        for message in expected["messages"].as_array().expect("messages") {
            edition2024_assert_message_oracle(&pool, message, package);
        }
        if let Some(enums) = expected["enums"].as_array() {
            for en in enums {
                edition2024_assert_enum_oracle(&pool, en, package);
            }
        }
        if let Some(extensions) = expected["file_extensions"].as_array() {
            for ext in extensions {
                let full_name = format!("{package}.{}", ext["name"].as_str().expect("extension"));
                let (owner, field) = pool.get_extension(&full_name).expect("reference extension");
                assert_eq!(owner.full_name, ext["extendee"].as_str().unwrap());
                edition2024_assert_field_oracle(&field, ext);
            }
        }
    }
}

#[test]
fn edition2024_field_defaults_and_wire_match_pinned_fixture() {
    let pool = std::sync::Arc::new(edition2024_fds("defaults"));
    let desc = pool
        .get_message("edition2024.defaults.DefaultMessage")
        .expect("DefaultMessage");
    assert_eq!(desc.field(1).expect("int32").presence, Presence::Explicit);
    assert_eq!(desc.field(5).expect("bool").presence, Presence::Explicit);
    assert!(desc.field(6).expect("string").utf8_validate);
    assert!(!desc.field(9).expect("submessage").delimited);
    assert!(desc.field(10).expect("repeated int32").packed);
    assert!(
        !pool
            .get_enum("edition2024.defaults.DefaultEnum")
            .expect("DefaultEnum")
            .closed
    );

    let empty = edition2024_wire("defaults_empty");
    let zero_set = edition2024_wire("defaults_zero_set");
    assert_eq!(
        DynamicMessage::parse_with(desc.clone(), &empty)
            .expect("empty")
            .serialize()
            .expect("serialize empty"),
        empty
    );
    let parsed = DynamicMessage::parse_with(desc.clone(), &zero_set).expect("explicit zero");
    assert_eq!(parsed.get_singular(1), Some(&Value::Int32(0)));
    assert_eq!(parsed.get_singular(5), Some(&Value::Bool(false)));
    assert!(parsed.has(6), "empty string still has explicit presence");
    assert_eq!(parsed.serialize().expect("serialize zero"), zero_set);
    let populated = edition2024_wire("defaults_populated");
    let parsed = DynamicMessage::parse_with_pool(desc.clone(), Some(pool), &populated)
        .expect("populated reference vector");
    assert_eq!(parsed.get_repeated(10).map(|items| items.len()), Some(3));
    assert_eq!(parsed.serialize().expect("serialize populated"), populated);
    assert!(
        DynamicMessage::parse_with(desc.clone(), &[0x6a, 0x05, 0x0a, 0x01, 0xff, 0x10, 0x01])
            .is_err(),
        "the map entry's string key must still validate UTF-8"
    );

    let unknown_enum = [0x40, 0x63];
    let parsed = DynamicMessage::parse_with(desc, &unknown_enum).expect("open enum");
    assert_eq!(parsed.get_singular(8), Some(&Value::Enum(99)));
    assert_eq!(
        parsed.serialize().expect("serialize open enum"),
        unknown_enum
    );
}

#[test]
fn edition2024_field_and_enum_overrides_match_pinned_descriptors() {
    let pool = std::sync::Arc::new(edition2024_fds("overrides"));
    let desc = pool
        .get_message("edition2024.overrides.OverridesMessage")
        .expect("OverridesMessage");
    assert_eq!(
        desc.field(1).expect("implicit").presence,
        Presence::Implicit
    );
    assert_eq!(
        desc.field(2).expect("required").cardinality,
        Cardinality::Required
    );
    assert!(!desc.field(3).expect("expanded").packed);
    assert!(!desc.field(4).expect("unverified").utf8_validate);
    assert!(desc.field(5).expect("delimited").delimited);
    assert!(
        pool.get_enum("edition2024.overrides.ClosedEnum")
            .expect("ClosedEnum")
            .closed
    );

    let mut implicit = DynamicMessage::new(desc.clone());
    implicit.set(2, Value::Int32(1));
    implicit.set(1, Value::Int32(0));
    let mut expected = edition2024_wire("overrides_implicit_zero");
    expected.extend([0x10, 0x01]);
    assert_eq!(implicit.serialize().expect("implicit zero"), expected);
    implicit.set(1, Value::Int32(42));
    let mut expected = edition2024_wire("overrides_implicit_set");
    expected.extend([0x10, 0x01]);
    assert_eq!(implicit.serialize().expect("implicit value"), expected);
    assert_eq!(
        DynamicMessage::parse_with(desc.clone(), &expected)
            .expect("implicit wire")
            .get_singular(1),
        Some(&Value::Int32(42))
    );
    assert!(
        DynamicMessage::parse_with(desc.clone(), &edition2024_wire("overrides_implicit_zero"))
            .is_err(),
        "LEGACY_REQUIRED must reject a missing field"
    );

    let mut expanded = vec![0x10, 0x01];
    expanded.extend(edition2024_wire("overrides_expanded_repeated"));
    let parsed = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &expanded)
        .expect("expanded");
    assert_eq!(parsed.get_repeated(3).map(|items| items.len()), Some(3));
    assert_eq!(parsed.serialize().expect("serialize expanded"), expanded);

    let mut delimited = vec![0x10, 0x01];
    delimited.extend(edition2024_wire("overrides_delimited_message"));
    let parsed = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &delimited)
        .expect("group");
    assert!(parsed.has(5));
    assert_reflected_output(&parsed, &delimited);

    let known = [0x10, 0x01, 0x38, 0x01];
    let parsed = DynamicMessage::parse_with(desc.clone(), &known).expect("known closed enum");
    assert_eq!(parsed.get_singular(7), Some(&Value::Enum(1)));
    let unknown = [0x10, 0x01, 0x38, 0x63];
    let parsed = DynamicMessage::parse_with(desc, &unknown).expect("unknown closed enum");
    assert!(
        !parsed.has(7),
        "unknown closed enum must not become a value"
    );
    assert_eq!(parsed.serialize().expect("preserve unknown enum"), unknown);

    let inherited = edition2024_fds("inheritance");
    let file = inherited
        .get_message("edition2024.inheritance.FileDefaultsConsumer")
        .expect("file defaults");
    assert_eq!(
        file.field(1).expect("implicit").presence,
        Presence::Implicit
    );
    assert!(!file.field(2).expect("expanded").packed);
    assert!(!file.field(3).expect("unverified").utf8_validate);
    let fields = inherited
        .get_message("edition2024.inheritance.FieldLevelOverrides")
        .expect("field overrides");
    assert_eq!(
        fields.field(1).expect("explicit").presence,
        Presence::Explicit
    );
    assert!(fields.field(2).expect("packed").packed);
    assert!(fields.field(3).expect("verified").utf8_validate);
    assert!(DynamicMessage::parse_with(file, &[0x1a, 0x01, 0xff]).is_ok());
    assert!(DynamicMessage::parse_with(fields, &[0x1a, 0x01, 0xff]).is_err());

    for (name, closed) in [
        ("TopLevelEnumDefault", false),
        ("TopLevelEnumClosed", true),
        ("MessageWithNestedEnums.NestedDefaultEnum", false),
        ("MessageWithNestedEnums.NestedClosedEnum", true),
    ] {
        let name = format!("edition2024.inheritance.{name}");
        assert_eq!(inherited.get_enum(&name).expect(&name).closed, closed);
    }
    assert!(
        edition2024_fds("extensions")
            .get_enum("edition2024.extensions.ExtensionClosedEnum")
            .expect("extension enum")
            .closed
    );
    assert!(
        edition2024_fds("visibility")
            .get_message("edition2024.visibility.DefaultTopLevelMessage.ExportedNestedMessage")
            .is_some()
    );
}

fn assert_reflected_output(message: &DynamicMessage, expected: &[u8]) {
    use bytes::BufMut;

    assert_eq!(message.serialize().unwrap(), expected);
    let mut appended = vec![0xff];
    message.encode(&mut appended).unwrap();
    assert_eq!(appended[0], 0xff);
    assert_eq!(&appended[1..], expected);
    assert_eq!(message.serialized_len(), expected.len());
    for split in 0..=expected.len() {
        let mut bytes = vec![0xff; expected.len()];
        let (first, second) = bytes.split_at_mut(split);
        let mut sink = first.chain_mut(second);
        message.encode(&mut sink).unwrap();
        assert_eq!(sink.remaining_mut(), 0);
        assert_eq!(bytes, expected, "split {split}");
    }
}

#[test]
fn reflected_child_size_crosses_a_length_prefix_boundary() {
    for size in [125u8, 126] {
        let mut wire = if size == 125 {
            vec![50, 127]
        } else {
            vec![50, 128, 1]
        };
        wire.extend([10, size]);
        wire.extend(std::iter::repeat_n(b'x', usize::from(size)));
        let person = DynamicMessage::parse_with(person_desc(), &wire).unwrap();
        assert_reflected_output(&person, &wire);
    }
}

#[test]
fn reflected_scalar_siblings_use_separate_prefixes_and_multibyte_tags() {
    use std::sync::Arc;

    let field = |name, number, kind| {
        let mut field = FieldDescriptor::new(
            name,
            number,
            FieldType::Message,
            Cardinality::Optional,
            Presence::Explicit,
        );
        field.message = Some(Arc::new(
            MessageDescriptor::builder(name)
                .field(FieldDescriptor::new(
                    "data",
                    20,
                    kind,
                    Cardinality::Optional,
                    Presence::Explicit,
                ))
                .build(),
        ));
        field
    };
    let parent = MessageDescriptor::builder("nested.Wrappers")
        .field(field("Blob", 16, FieldType::Bytes))
        .field(field("Label", 17, FieldType::String))
        .build();

    // The child tag takes two bytes and the data length takes one.
    // The outer length changes width between the two siblings.
    let mut wire = vec![0x82, 1, 127, 0xa2, 1, 124];
    wire.extend([0xff; 124]);
    wire.extend([0x8a, 1, 128, 1, 0xa2, 1, 125]);
    wire.extend([b'x'; 125]);
    let message = DynamicMessage::parse_with(Arc::new(parent), &wire).unwrap();
    assert_reflected_output(&message, &wire);
}

#[test]
fn reflected_scalar_child_respects_presence_and_unknowns() {
    use std::sync::Arc;

    let mut item = FieldDescriptor::new(
        "item",
        1,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    item.message = Some(person_desc());
    let mut parent = DynamicMessage::new(Arc::new(
        MessageDescriptor::builder("nested.Envelope")
            .field(item)
            .build(),
    ));

    // An implicit zero disappears but the child remains present.
    let mut child = DynamicMessage::new(person_desc());
    child.set(1, Value::Int32(0));
    parent.set(1, Value::Message(child));
    assert_reflected_output(&parent, &[10, 0]);

    // Explicit empty string, negative int32, and a scalar with unknowns.
    let mut negative = vec![8];
    negative.extend([0xff; 9]);
    negative.push(1);
    for payload in [vec![26, 0], negative, vec![8, 42, 80, 1]] {
        let child = DynamicMessage::parse_with(person_desc(), &payload).unwrap();
        parent.set(1, Value::Message(child));
        let mut expected = vec![10, u8::try_from(payload.len()).unwrap()];
        expected.extend(payload);
        assert_reflected_output(&parent, &expected);
    }
}

fn packed_envelope() -> std::sync::Arc<MessageDescriptor> {
    use std::sync::Arc;

    let values = Arc::new(
        MessageDescriptor::builder("nested.Values")
            .field(FieldDescriptor::new(
                "readings",
                20,
                FieldType::Double,
                Cardinality::Repeated,
                Presence::Implicit,
            ))
            .field(FieldDescriptor::new(
                "ids",
                21,
                FieldType::Uint32,
                Cardinality::Repeated,
                Presence::Implicit,
            ))
            .build(),
    );
    let child = |name, number| {
        let mut field = FieldDescriptor::new(
            name,
            number,
            FieldType::Message,
            Cardinality::Optional,
            Presence::Explicit,
        );
        field.message = Some(values.clone());
        field
    };
    Arc::new(
        MessageDescriptor::builder("nested.Pair")
            .field(child("first", 16))
            .field(child("second", 17))
            .build(),
    )
}

#[test]
fn reflected_packed_child_uses_only_matching_values_in_both_lengths() {
    let desc = packed_envelope();
    let values = desc.field(16).unwrap().message.clone().unwrap();
    let mut parent = DynamicMessage::new(desc);
    let mut first = DynamicMessage::new(values.clone());
    first.push(20, Value::Uint64(1));
    parent.set(16, Value::Message(first));
    // The first packed field disappears. Its parent remains present.
    assert_reflected_output(&parent, &[0x82, 1, 0]);

    let mut second = DynamicMessage::new(values);
    let mut expected = vec![0x82, 1, 0, 0x8a, 1, 75, 0xa2, 1, 72];
    for value in [
        0.0,
        -0.0,
        1.0,
        -2.5,
        3.25,
        4.0,
        f64::INFINITY,
        f64::from_bits(0x7ff8_0000_0000_0123),
    ] {
        second.push(20, Value::Double(value));
        expected.extend(value.to_le_bytes());
    }
    // After a full group, skip a mismatched value and encode the tail.
    second.push(20, Value::Float(1.0));
    second.push(20, Value::Double(-1.0));
    expected.extend((-1.0_f64).to_le_bytes());
    parent.set(17, Value::Message(second));
    assert_reflected_output(&parent, &expected);
}

#[test]
fn reflected_packed_tail_can_change_the_child_length_prefix() {
    let desc = packed_envelope();
    let values = desc.field(16).unwrap().message.clone().unwrap();
    // With this 53-byte unknown field, a ninth double grows the child
    // from 120 to 128 bytes. A uint64 of the same width must be skipped.
    let mut unknown = vec![10, 51];
    unknown.extend([0xa5; 51]);
    for (last, mut expected) in [
        (Value::Uint64(1), vec![0x82, 1, 120, 0xa2, 1, 64]),
        (Value::Double(-0.0), vec![0x82, 1, 128, 1, 0xa2, 1, 72]),
    ] {
        let mut child = DynamicMessage::parse_with(values.clone(), &unknown).unwrap();
        for value in 0..8 {
            let value = f64::from(value);
            child.push(20, Value::Double(value));
            expected.extend(value.to_le_bytes());
        }
        if let Value::Double(value) = last {
            expected.extend(value.to_le_bytes());
        }
        child.push(20, last);
        expected.extend(&unknown);
        let mut parent = DynamicMessage::new(desc.clone());
        parent.set(16, Value::Message(child));
        assert_reflected_output(&parent, &expected);
    }
}

#[test]
fn single_packed_field_skips_a_wrong_variant_in_the_second_group() {
    let envelope = packed_envelope();
    let desc = envelope.field(16).unwrap().message.clone().unwrap();
    let unknown = [8, 150, 1];
    let mut message = DynamicMessage::parse_with(desc, &unknown).unwrap();

    // A uint64 among the doubles takes up a slot but contributes no bytes.
    // Later doubles still count, even when the length needs a second byte.
    let mut payload = Vec::new();
    for i in 0..16 {
        if i == 11 {
            message.push(20, Value::Uint64(1));
        }
        let value = f64::from(i);
        message.push(20, Value::Double(value));
        payload.extend(value.to_le_bytes());
        if i >= 14 {
            let mut expected = vec![0xa2, 1];
            if i == 14 {
                expected.push(120);
            } else {
                expected.extend([128, 1]);
            }
            expected.extend_from_slice(&payload);
            expected.extend(unknown);
            assert_reflected_output(&message, &expected);
        }
    }
}

#[test]
fn reflected_packed_siblings_cross_each_length_boundary_independently() {
    // Both the parent and the packed field have two-byte tags.
    for (header, first, next, second) in [
        (
            vec![0x82, 1, 127, 0xaa, 1, 124],
            124,
            vec![0x8a, 1, 128, 1, 0xaa, 1, 125],
            125,
        ),
        (
            vec![0x82, 1, 130, 1, 0xaa, 1, 127],
            127,
            vec![0x8a, 1, 132, 1, 0xaa, 1, 128, 1],
            128,
        ),
    ] {
        let mut wire = header;
        wire.extend(std::iter::repeat_n(42, first));
        wire.extend(next);
        wire.extend(std::iter::repeat_n(7, second));
        let message = DynamicMessage::parse_with(packed_envelope(), &wire).unwrap();
        assert_reflected_output(&message, &wire);
    }

    // An empty child followed by a packed field and unknown child field 1.
    let wire = [0x82, 1, 0, 0x8a, 1, 6, 0xaa, 1, 1, 7, 8, 1];
    let message = DynamicMessage::parse_with(packed_envelope(), &wire).unwrap();
    assert_reflected_output(&message, &wire);
}

#[test]
fn reflected_packed_preflight_counts_only_matching_values_before_unknowns() {
    let desc = std::sync::Arc::new(
        MessageDescriptor::builder("packed.Samples")
            .field(FieldDescriptor::new(
                "deltas",
                801,
                FieldType::Sint64,
                Cardinality::Repeated,
                Presence::Explicit,
            ))
            .build(),
    );
    let unknown = [0x08, 0x7f];
    let mut message = DynamicMessage::parse_with(desc, &unknown).unwrap();
    message.push(801, Value::Bool(true));
    assert_reflected_output(&message, &unknown);

    // ZigZag maps 64 to 128 and -1 to 1. The payload grows from 127
    // to 128 bytes while the mismatched values stay out of both lengths.
    for _ in 0..63 {
        message.push(801, Value::Int64(64));
    }
    message.push(801, Value::Bool(false));
    for (header, extra) in [(vec![0x8a, 0x32, 127], 1), (vec![0x8a, 0x32, 128, 1], 2)] {
        message.push(801, Value::Int64(-1));
        let mut expected = header;
        expected.extend([0x80, 1].repeat(63));
        expected.extend(std::iter::repeat_n(1, extra));
        expected.extend(unknown);
        assert_reflected_output(&message, &expected);
    }
}

#[test]
fn reflected_preflight_keeps_child_lengths_with_their_values() {
    use std::sync::Arc;

    let child = person_desc();
    let field = |name, number, kind, cardinality| {
        let mut field = FieldDescriptor::new(name, number, kind, cardinality, Presence::Explicit);
        field.message = Some(child.clone());
        field
    };
    let parent = MessageDescriptor::builder("nested.Siblings")
        .field(field("first", 1, FieldType::Message, Cardinality::Optional))
        .field(field("items", 2, FieldType::Message, Cardinality::Repeated))
        .field(field("last", 3, FieldType::Message, Cardinality::Optional))
        .field(field("group", 4, FieldType::Group, Cardinality::Optional))
        .build();

    // The repeated children, group and unknown records need their own
    // framing, even when they follow the last length-delimited child.
    let prefix = [10, 2, 8, 1, 18, 0, 18, 3, 8, 150, 1];
    // The last child contains a map entry and unknown field 10.
    let last = [26, 12, 8, 2, 42, 5, 10, 1, b'a', 16, 7, 80, 150, 1];
    let suffix = [35, 8, 3, 36, 48, 7];
    let parent = Arc::new(parent);
    let group = DynamicMessage::parse_with(parent.clone(), &suffix).unwrap();
    assert_reflected_output(&group, &suffix);

    let wire = [&prefix[..], &last, &suffix].concat();
    let mut message = DynamicMessage::parse_with(parent, &wire).unwrap();
    assert_reflected_output(&message, &wire);

    message.clear_field(3);
    assert_reflected_output(&message, &[&prefix[..], &suffix].concat());
    message.set(3, Value::Message(DynamicMessage::new(child)));
    message.set(5, Value::Int32(42)); // untyped
    let wire = [&prefix[..], &[26, 0, 35, 8, 3, 36, 40, 42, 48, 7]].concat();
    assert_reflected_output(&message, &wire);
}

#[test]
fn reflected_preflight_rejects_oversized_child_before_writing() {
    // Clones share a single buffer. The wire size exceeds the limit without
    // allocating a multi-gigabyte input or output.
    use std::sync::Arc;
    let desc = Arc::new(
        MessageDescriptor::builder("nested.Chunks")
            .field(FieldDescriptor::new(
                "data",
                7,
                FieldType::Bytes,
                Cardinality::Repeated,
                Presence::Explicit,
            ))
            .build(),
    );
    let mut child = DynamicMessage::new(desc.clone());
    let chunk = Value::Bytes(vec![0; 512 * 1024].into());
    for _ in 0..4096 {
        child.push(7, chunk.clone());
    }
    let mut out = [0xaa; 2];
    assert!(child.encode(&mut &mut out[..]).is_err());
    assert_eq!(out, [0xaa; 2]);

    let mut field = FieldDescriptor::new(
        "child",
        6,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    field.message = Some(desc);
    let mut parent = DynamicMessage::new(Arc::new(
        MessageDescriptor::builder("nested.Envelope")
            .field(field)
            .build(),
    ));
    parent.set(1, Value::Int32(42));
    parent.set(6, Value::Message(child));
    assert!(parent.encode(&mut &mut out[..]).is_err());
    assert_eq!(out, [0xaa; 2]);
}

#[test]
fn reflected_child_size_includes_message_set_framing() {
    use std::sync::Arc;

    let value = MessageDescriptor::builder("nested.Payload")
        .field(FieldDescriptor::new(
            "id",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Explicit,
        ))
        .build();
    let mut extension = FieldDescriptor::new(
        "payload",
        100,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    extension.message = Some(Arc::new(value));
    let mut set = MessageDescriptor::builder("nested.Set")
        .field(extension)
        .build();
    set.message_set_wire_format = true;
    let set = Arc::new(set);
    let mut child = FieldDescriptor::new(
        "items",
        1,
        FieldType::Message,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    child.message = Some(set.clone());
    let mut single = FieldDescriptor::new(
        "single",
        2,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    single.message = Some(set.clone());
    let parent = Arc::new(
        MessageDescriptor::builder("nested.Parent")
            .field(child)
            .field(single)
            .build(),
    );

    // One empty set and one with type ID 100 and a two-byte payload.
    let wire = [10, 0, 10, 8, 11, 16, 100, 26, 2, 8, 42, 12];
    let message = DynamicMessage::parse_with(parent.clone(), &wire).unwrap();
    assert_reflected_output(&message, &wire);

    // The singular child can use its preflighted MessageSet length directly.
    let single = [18, 8, 11, 16, 100, 26, 2, 8, 42, 12];
    let message = DynamicMessage::parse_with(parent, &single).unwrap();
    assert_reflected_output(&message, &single);

    // The MessageSet writer retains unknown items but skips non-message values.
    let unknown = [11, 16, 101, 26, 2, 8, 9, 12];
    let mut unregistered = DynamicMessage::parse_with(set, &unknown).unwrap();
    unregistered.set(100, Value::Int32(42));
    assert_reflected_output(&unregistered, &unknown);
}

#[test]
fn reflected_child_size_matches_map_entry_fallbacks() {
    use std::sync::Arc;

    let mut field = FieldDescriptor::new(
        "items",
        1,
        FieldType::Message,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    field.is_map = true;
    // Hand-built descriptors may omit all or part of the entry schema.
    let mut value = FieldDescriptor::new(
        "value",
        2,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    value.delimited = true;
    let partial = MessageDescriptor::builder("nested.Entry")
        .map_entry(true)
        .field(value.clone())
        .build();
    let complete = MessageDescriptor::builder("nested.Entry")
        .map_entry(true)
        .field(FieldDescriptor::new(
            "key",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Explicit,
        ))
        .field(value)
        .build();
    // Map values always use a length prefix, even with delimited encoding
    // on the descriptor. At 128 bytes its size differs from an end tag.
    let mut expected = vec![10, 133, 1, 8, 7, 18, 128, 1, 10, 126];
    expected.extend([b'x'; 126]);
    for desc in [None, Some(Arc::new(partial)), Some(Arc::new(complete))] {
        field.message = desc;
        let host = MessageDescriptor::builder("nested.Host")
            .field(field.clone())
            .build();
        let mut message = DynamicMessage::new(Arc::new(host));
        let mut payload =
            DynamicMessage::new(Arc::new(MessageDescriptor::builder("nested.Child").build()));
        payload.set(1, Value::String("x".repeat(126).into()));
        message.insert_map(1, MapKeyValue::I32(7), Value::Message(payload));
        assert_reflected_output(&message, &expected);
    }
}

#[test]
fn pk18_untyped_occurrences_keep_explicit_defaults_and_individual_tags() {
    let desc = std::sync::Arc::new(MessageDescriptor::builder("pk18.Untyped").build());
    let mut child = DynamicMessage::new(desc.clone());
    child.set(1, Value::Int32(7));
    assert_reflected_output(&child, &[8, 7]);
    let mut message = DynamicMessage::new(desc);
    message.set(1, Value::Bool(false));
    message.push(2, Value::Int32(0));
    message.push(2, Value::String("ok".into()));
    message.push(2, Value::Message(child));
    let expected = [8, 0, 16, 0, 18, 2, b'o', b'k', 18, 2, 8, 7];
    assert_eq!(message.serialized_len(), expected.len());
    assert_eq!(message.serialize().unwrap(), expected);
    let mut out = Vec::with_capacity(expected.len());
    message.encode(&mut out).unwrap();
    assert_eq!(out, expected);
}

#[test]
fn pk18_packed_size_matches_written_values() {
    // push is untyped. A nonmatching value contributes no bytes to a packed
    // record, even when the descriptor specifies a fixed width.
    for (kind, valid, width) in [
        (FieldType::Fixed32, Value::Uint32(1), 4),
        (FieldType::Sfixed32, Value::Int32(1), 4),
        (FieldType::Float, Value::Float(f32::from_bits(1)), 4),
        (FieldType::Fixed64, Value::Uint64(1), 8),
        (FieldType::Sfixed64, Value::Int64(1), 8),
        (FieldType::Double, Value::Double(f64::from_bits(1)), 8),
    ] {
        let desc = MessageDescriptor::builder("pk18.Packed")
            .field(FieldDescriptor::new(
                "values",
                1,
                kind,
                Cardinality::Repeated,
                Presence::Explicit,
            ))
            .field(FieldDescriptor::new(
                "flag",
                2,
                FieldType::Bool,
                Cardinality::Optional,
                Presence::Explicit,
            ))
            .build();
        let desc = std::sync::Arc::new(desc);
        let mut message = DynamicMessage::new(desc.clone());
        message.push(1, Value::Bool(false));
        assert!(message.serialize().unwrap().is_empty());
        assert_eq!(message.serialized_len(), 0, "{kind:?}");

        message.push(1, valid.clone());
        message.push(1, Value::Bool(true));
        message.push(1, valid.clone());
        let mut expected = vec![0x0a, 2 * width];
        for _ in 0..2 {
            expected.extend_from_slice(&1_u64.to_le_bytes()[..usize::from(width)]);
        }
        assert_eq!(message.serialize().unwrap(), expected);
        assert_eq!(message.serialized_len(), expected.len(), "{kind:?}");
        let mut bytes = vec![0; expected.len()];
        let mut output = bytes.as_mut_slice();
        message.encode(&mut output).unwrap();
        assert!(output.is_empty());
        assert_eq!(bytes, expected);

        // Replace a value in every position, including the tail. Equal wire
        // widths do not make different Value variants interchangeable.
        let wrong = match kind {
            FieldType::Fixed32 => Value::Int32(1),
            FieldType::Fixed64 => Value::Int64(1),
            _ if width == 4 => Value::Uint32(1),
            _ => Value::Uint64(1),
        };
        let mut omitted = DynamicMessage::new(desc.clone());
        for _ in 0..17 {
            omitted.push(1, wrong.clone());
        }
        assert_reflected_output(&omitted, &[]);

        let width = usize::from(width);
        for n in (8..16).chain([128 / width, 128 / width + 1]) {
            // When bad == n every value matches, including the whole tail.
            for bad in 0..=n {
                let count = if bad == n { n } else { n - 1 };
                let mut expected = vec![0x0a];
                encode_varint_for_test(&mut expected, (count * width) as u64);
                expected.extend(1u64.to_le_bytes()[..width].repeat(count));
                let mut message = DynamicMessage::new(desc.clone());
                for i in 0..n {
                    let value = if i == bad { &wrong } else { &valid };
                    message.push(1, value.clone());
                }
                assert_reflected_output(&message, &expected);
                if bad == 8 {
                    // Also size the mixed list during multi-field preflight.
                    message.set(2, Value::Bool(true));
                    let mut with_flag = expected.clone();
                    with_flag.extend([0x10, 1]);
                    assert_reflected_output(&message, &with_flag);
                }
            }
        }
    }
}

#[test]
fn packed_bool_size_counts_false_and_skips_other_variants() {
    let desc = MessageDescriptor::builder("example.Flags")
        .field(FieldDescriptor::new(
            "flags",
            1,
            FieldType::Bool,
            Cardinality::Repeated,
            Presence::Explicit,
        ))
        .build();
    let desc = std::sync::Arc::new(desc);
    let mut wrong = DynamicMessage::new(desc.clone());
    assert_reflected_output(&wrong, &[]);
    for _ in 0..16 {
        wrong.push(1, Value::Int32(1));
    }
    assert_reflected_output(&wrong, &[]);

    for flag in [false, true] {
        let mut message = DynamicMessage::new(desc.clone());
        for n in 1..=17 {
            message.push(1, Value::Bool(flag));
            let mut expected = vec![0x0a, n];
            expected.extend(std::iter::repeat_n(u8::from(flag), usize::from(n)));
            assert_reflected_output(&message, &expected);
        }
    }

    // Move the only true flag through two full groups and the tail.
    // Alternating flags alone cannot detect swaps between even positions.
    for position in 0..17 {
        let mut message = DynamicMessage::new(desc.clone());
        for i in 0..17 {
            message.push(1, Value::Bool(i == position));
        }
        let mut expected = [0; 19];
        expected[..2].copy_from_slice(&[0x0a, 17]);
        expected[2 + position] = 1;
        assert_reflected_output(&message, &expected);
    }

    // A non-bool inside the second group must not move the payload
    // across the 127-byte prefix boundary. Preserve the unknown suffix.
    let suffix = [0x10, 0x07];
    let mut message = DynamicMessage::parse_with(desc, &suffix).unwrap();
    for i in 0..127 {
        if i == 11 {
            message.push(1, Value::Int32(1));
        }
        message.push(1, Value::Bool(i % 2 == 0));
    }
    let mut expected = vec![0x0a, 127];
    expected.extend((0..127).map(|i| u8::from(i % 2 == 0)));
    expected.extend(suffix);
    assert_reflected_output(&message, &expected);

    message.push(1, Value::Bool(false));
    let mut expected = vec![0x0a, 0x80, 1];
    expected.extend((0..128).map(|i| u8::from(i % 2 == 0)));
    expected.extend(suffix);
    assert_reflected_output(&message, &expected);
}

#[test]
fn packed_merge_retains_only_complete_values_across_runs() {
    let desc = MessageDescriptor::builder("study.Sample")
        .field(FieldDescriptor::new(
            "ids",
            1,
            FieldType::Int32,
            Cardinality::Repeated,
            Presence::Implicit,
        ))
        .build();
    let mut msg = DynamicMessage::new(std::sync::Arc::new(desc));
    msg.merge_from_bytes(&[10, 0]).unwrap();
    assert!(!msg.has(1));
    // A following tag must never complete a varint in the packed payload.
    assert!(msg.merge_from_bytes(&[10, 1, 0x80, 8, 1]).is_err());
    assert!(!msg.has(1));

    msg.merge_from_bytes(&[8, 1, 10, 2, 2, 3, 10, 0, 10, 2, 4, 5])
        .unwrap();
    assert!(msg.merge_from_bytes(&[10, 3, 6, 7, 0x80, 8, 9]).is_err());
    msg.merge_from_bytes(&[8, 8]).unwrap();
    assert_eq!(
        msg.get_repeated(1).unwrap(),
        [1, 2, 3, 4, 5, 6, 7, 8].map(Value::Int32)
    );
    assert_eq!(msg.serialize().unwrap(), [10, 8, 1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn packed_fixed_width_merge_stops_at_the_payload_boundary() {
    for (kind, width) in [(FieldType::Fixed32, 4), (FieldType::Double, 8)] {
        let desc = MessageDescriptor::builder("study.Sample")
            .field(FieldDescriptor::new(
                "samples",
                1,
                kind,
                Cardinality::Repeated,
                Presence::Implicit,
            ))
            .build();
        let mut msg = DynamicMessage::new(std::sync::Arc::new(desc));
        // Neither an oversized length nor an incomplete first value creates a field.
        assert!(msg.merge_from_bytes(&[10, 127, 0]).is_err());
        assert!(msg.merge_from_bytes(&[10, 1, 0]).is_err());
        assert!(!msg.has(1));

        let mut first = vec![10, width];
        first.extend(0..width);
        msg.merge_from_bytes(&first).unwrap();
        let mut run = vec![10, 10 * width - 1];
        run.extend(width..11 * width - 1);
        // The next field's tag cannot supply the missing byte of the tenth value.
        run.extend([16, 1]);
        assert!(msg.merge_from_bytes(&run).is_err());
        assert_eq!(msg.get_repeated(1).unwrap().len(), 10);
        msg.merge_from_bytes(&first).unwrap();
        let mut expected = vec![10, 11 * width];
        expected.extend(0..10 * width);
        expected.extend(0..width);
        assert_eq!(msg.serialize().unwrap(), expected);
    }
}

#[test]
fn unpacked_fixed32_keeps_each_tag_after_parsing_a_packed_group() {
    let mut field = FieldDescriptor::new(
        "words",
        16,
        FieldType::Fixed32,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    field.packed = false;
    let desc = MessageDescriptor::builder("expanded.Words")
        .field(field)
        .build();

    // The parser accepts both encodings. The descriptor selects the output
    // format for the full group of eight and the remaining value.
    let mut packed = vec![0x82, 0x01, 9 * 4];
    let mut expanded = Vec::new();
    for n in 0..9u32 {
        let word = (0x80ff_0000 | n).to_le_bytes();
        packed.extend(word);
        expanded.extend([0x85, 0x01]);
        expanded.extend(word);
    }
    let message = DynamicMessage::parse_with(std::sync::Arc::new(desc), &packed).unwrap();
    assert_reflected_output(&message, &expanded);
}

#[test]
fn pk18_fixed_width_packed_output_matches_a_segmented_sink() {
    #[derive(Default)]
    struct Segments(Vec<Vec<u8>>);

    impl pbrs::WireOut for Segments {
        fn put_u8(&mut self, byte: u8) {
            self.0.push(vec![byte]);
        }
        fn put_slice(&mut self, bytes: &[u8]) {
            self.0.push(bytes.to_vec());
        }
    }

    let fields = [
        (
            FieldType::Double,
            Value::Double(f64::from_bits(0x7ff8_0000_0000_00ad)),
            0x7ff8_0000_0000_00ad_u64,
            8,
        ),
        (FieldType::Float, Value::Float(-0.0), 0x8000_0000, 4),
        (
            FieldType::Fixed32,
            Value::Uint32(0x80ff_0134),
            0x80ff_0134,
            4,
        ),
        (
            FieldType::Fixed64,
            Value::Uint64(0x0102_0304_0506_0708),
            0x0102_0304_0506_0708,
            8,
        ),
        (FieldType::Sfixed32, Value::Int32(-2), 0xffff_fffe, 4),
        (FieldType::Sfixed64, Value::Int64(i64::MIN), 1 << 63, 8),
    ];
    let mut schema = MessageDescriptor::builder("pk18.Fixed");
    for (i, (kind, ..)) in fields.iter().enumerate() {
        schema = schema.field(FieldDescriptor::new(
            format!("v{i}"),
            16 + i as u32,
            *kind,
            Cardinality::Repeated,
            Presence::Explicit,
        ));
    }
    let desc = std::sync::Arc::new(schema.build());
    let unknown = [0x08, 0x7f];
    let original = DynamicMessage::parse_with(desc, &unknown).unwrap();
    let mut sink = Segments::default();
    original.encode(&mut sink).unwrap();
    assert_eq!(sink.0.concat(), unknown);

    // The payload length crosses 127 bytes at 16 doubles or 32 floats.
    for n in [1, 15, 16, 17, 31, 32, 33, 256] {
        let mut message = original.clone();
        let mut expected = Vec::new();
        for (i, (_, value, bits, width)) in fields.iter().enumerate() {
            let number = 16 + i as u32;
            encode_tag_for_test(&mut expected, number, 2);
            encode_varint_for_test(&mut expected, (n * width) as u64);
            message.push(number, Value::Bool(true));
            for _ in 0..n {
                message.push(number, value.clone());
                message.push(number, Value::Bool(false));
                expected.extend_from_slice(&bits.to_le_bytes()[..*width]);
            }
        }
        expected.extend_from_slice(&unknown);
        assert_eq!(message.serialized_len(), expected.len());
        assert_eq!(message.serialize().unwrap(), expected);
        let mut out = Segments::default();
        message.encode(&mut out).unwrap();
        assert_eq!(out.0.concat(), expected);
    }
}

#[test]
fn packed_fixed_width_groups_preserve_bits_order_and_mixed_tails() {
    use bytes::BufMut;

    type FromBits = fn(u64) -> Value;
    let fields: [(FieldType, usize, FromBits); 6] = [
        (FieldType::Fixed32, 4, |v| Value::Uint32(v as u32)),
        (FieldType::Sfixed32, 4, |v| Value::Int32(v as i32)),
        (FieldType::Float, 4, |v| {
            Value::Float(f32::from_bits(v as u32))
        }),
        (FieldType::Fixed64, 8, Value::Uint64),
        (FieldType::Sfixed64, 8, |v| Value::Int64(v as i64)),
        (FieldType::Double, 8, |v| Value::Double(f64::from_bits(v))),
    ];
    for (kind, width, from_bits) in fields {
        let desc = MessageDescriptor::builder("pk18.Samples")
            .field(FieldDescriptor::new(
                "values",
                1,
                kind,
                Cardinality::Repeated,
                Presence::Explicit,
            ))
            .build();
        let desc = std::sync::Arc::new(desc);
        for (n, mismatch) in [
            (7, None),
            (8, None),
            (9, None),
            (16, None),
            (17, None),
            (17, Some(7)),
            (17, Some(11)),
        ] {
            let mut message = DynamicMessage::new(desc.clone());
            let mut expected = vec![0x0a];
            encode_varint_for_test(&mut expected, (n * width) as u64);
            for i in 0..n {
                if Some(i) == mismatch {
                    message.push(1, Value::Bool(false));
                }
                // Include a signed zero and a NaN payload in the first group.
                let bits = match i {
                    0 => 1u64 << (width * 8 - 1),
                    1 if width == 4 => 0x7fc0_0123,
                    1 => 0x7ff8_0000_0000_0123,
                    _ => i as u64 * 0x0102_0304_0506_0708,
                };
                message.push(1, from_bits(bits));
                expected.extend_from_slice(&bits.to_le_bytes()[..width]);
            }
            assert_eq!(message.serialized_len(), expected.len());
            assert_eq!(message.serialize().unwrap(), expected);
            // Preserve the sign of zero and the NaN payload across a read.
            let parsed = DynamicMessage::parse_with(desc.clone(), &expected).unwrap();
            assert_eq!(parsed.serialize().unwrap(), expected);
            let mut actual = vec![0; expected.len()];
            for split in 0..=expected.len() {
                actual.fill(0xff);
                let (head, tail) = actual.split_at_mut(split);
                let mut sink = head.chain_mut(tail);
                message.encode(&mut sink).unwrap();
                assert_eq!(sink.remaining_mut(), 0);
                assert_eq!(actual, expected, "{kind:?} {n} {mismatch:?} {split}");
            }
        }
    }
}

#[test]
fn pk18_packed_headers_follow_the_wire_length() {
    for (kind, value, byte) in [
        (FieldType::Int32, Value::Int32(1), 1),
        (FieldType::Int64, Value::Int64(1), 1),
        (FieldType::Uint32, Value::Uint32(1), 1),
        (FieldType::Uint64, Value::Uint64(1), 1),
        (FieldType::Sint32, Value::Int32(-1), 1),
        (FieldType::Sint64, Value::Int64(-1), 1),
        (FieldType::Bool, Value::Bool(false), 0),
        (FieldType::Enum, Value::Enum(1), 1),
    ] {
        let desc = MessageDescriptor::builder("pk18.Values")
            .field(FieldDescriptor::new(
                "items",
                801,
                kind,
                Cardinality::Repeated,
                Presence::Explicit,
            ))
            .build();
        let desc = std::sync::Arc::new(desc);
        if kind == FieldType::Int32 {
            // A singleton can still need ten bytes. The sint32 case below
            // encodes the same negative value in just one byte.
            let mut negative = DynamicMessage::new(desc.clone());
            negative.push(801, Value::Int32(-1));
            let mut expected = vec![0x8a, 0x32, 10];
            expected.extend([0xff; 9]);
            expected.push(1);
            assert_reflected_output(&negative, &expected);
        }

        let mut message = DynamicMessage::new(desc.clone());
        message.push(801, value.clone());
        assert_reflected_output(&message, &[0x8a, 0x32, 1, byte]);
        for _ in 1..127 {
            message.push(801, value.clone());
        }
        for len in [127, 128] {
            let mut expected = vec![0x8a, 0x32];
            encode_varint_for_test(&mut expected, len);
            expected.extend(std::iter::repeat_n(byte, len as usize));
            assert_eq!(message.serialized_len(), expected.len());
            assert_eq!(message.serialize().unwrap(), expected, "{kind:?}");
            let parsed = DynamicMessage::parse_with(desc.clone(), &expected).unwrap();
            assert_eq!(parsed.get_repeated(801), message.get_repeated(801));
            let mut out = vec![0x08, 1];
            message.encode(&mut out).unwrap();
            assert_eq!(out[..2], [0x08, 1]);
            assert_eq!(out[2..], expected);
            message.push(801, value.clone());
        }
    }
}

#[test]
fn pk18_mixed_packed_extension_preserves_order_and_unknowns() {
    let pool = std::sync::Arc::new(edition2024_fds("extensions"));
    let desc = pool
        .get_message("edition2024.extensions.ExtendableMessage")
        .unwrap();
    // Expanded 1, packed 2 and 3, an empty run, expanded 4, then a
    // same-number fixed32 that is unrelated to the int32 extension.
    let mut wire = vec![0xb8, 6, 1, 0xba, 6, 2, 2, 3, 0xba, 6, 0, 0xb8, 6, 4];
    let unrelated = [0xbd, 6, 1, 2, 3, 4];
    wire.extend_from_slice(&unrelated);
    let mut message = DynamicMessage::parse_with_pool(desc, Some(pool), &wire).unwrap();
    assert_eq!(
        message.get_repeated(103).unwrap(),
        [1, 2, 3, 4].map(Value::Int32)
    );
    let mut expected = vec![0xba, 6, 4, 1, 2, 3, 4];
    expected.extend_from_slice(&unrelated);
    assert_eq!(message.serialized_len(), expected.len());
    assert_eq!(message.serialize().unwrap(), expected);
    message.clear_extension(103);
    assert_eq!(message.serialize().unwrap(), unrelated);
}

#[test]
fn edition2024_extensions_match_pinned_wire_and_closed_enum() {
    let pool = std::sync::Arc::new(edition2024_fds("extensions"));
    let desc = pool
        .get_message("edition2024.extensions.ExtendableMessage")
        .expect("extension host");
    let bytes = edition2024_wire("extensions_populated");
    let parsed = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &bytes)
        .expect("reference extension vector");
    assert_eq!(parsed.get_singular(1), Some(&Value::Int32(1)));
    assert_eq!(parsed.get_extension(101), Some(&Value::Int32(101)));
    match parsed.get_extension(102) {
        Some(Value::String(value)) => assert_eq!(value.as_view(), "ext"),
        other => panic!("missing string extension: {other:?}"),
    }
    assert_eq!(
        parsed.get_repeated(103),
        Some(&[Value::Int32(7), Value::Int32(8)][..])
    );
    match parsed.get_extension(104) {
        Some(Value::Message(value)) => match value.get_singular(1) {
            Some(Value::String(detail)) => assert_eq!(detail.as_view(), "ext_sub"),
            other => panic!("missing submessage extension detail: {other:?}"),
        },
        other => panic!("missing submessage extension: {other:?}"),
    }
    assert_eq!(parsed.get_extension(105), Some(&Value::Enum(1)));
    assert_eq!(parsed.get_extension(106), Some(&Value::Int32(99)));
    assert_eq!(parsed.serialize().expect("serialize extensions"), bytes);

    let unknown_enum = [0x08, 0x01, 0xc8, 0x06, 0x63];
    let parsed = DynamicMessage::parse_with_pool(desc, Some(pool), &unknown_enum)
        .expect("closed extension enum");
    assert!(!parsed.has_extension(105));
    assert_eq!(
        parsed.serialize().expect("preserve unknown extension enum"),
        unknown_enum
    );
}

#[test]
fn edition2024_metadata_matches_pinned_feature_inheritance() {
    let defaults = edition2024_fds("defaults");
    assert_eq!(
        file_feature_values(&defaults, "defaults.proto"),
        (1001, 1, 1, 2)
    );
    assert_eq!(defaults.file_json_format("proto/defaults.proto"), Some(1));
    assert_eq!(
        defaults.file_default_symbol_visibility("proto/defaults.proto"),
        Some(2)
    );
    let message = defaults
        .get_message("edition2024.defaults.DefaultMessage")
        .expect("default message");
    assert_eq!(
        symbol_feature_values(&defaults, &message.full_name),
        (1, 1, 0, 2)
    );

    let overrides = edition2024_fds("overrides");
    assert_eq!(
        symbol_feature_values(&overrides, "edition2024.overrides.SubJsonBestEffort"),
        (2, 1, 0, 2)
    );
    assert_eq!(
        symbol_feature_values(&overrides, "edition2024.overrides.OverridesMessage"),
        (1, 1, 0, 2)
    );
    let inherited = edition2024_fds("inheritance");
    assert_eq!(
        symbol_feature_values(&inherited, "edition2024.inheritance.MessageJsonConsumer"),
        (2, 1, 0, 2)
    );
    assert_eq!(
        symbol_feature_values(
            &inherited,
            "edition2024.inheritance.MessageJsonConsumer.NestedMessageJsonOverride"
        ),
        (1, 1, 0, 1)
    );

    let legacy = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential/differential.fds"
    ))
    .expect("legacy reference FDS");
    let legacy = DescriptorPool::from_file_descriptor_set(&legacy).expect("legacy pool");
    assert_eq!(
        file_feature_values(&legacy, "differential_proto2.proto"),
        (0, 2, 2, 1)
    );
    assert_eq!(
        file_feature_values(&legacy, "differential_proto3.proto"),
        (0, 1, 2, 1)
    );
}

#[test]
fn edition2024_visibility_matches_pinned_descriptor_oracle() {
    let pool = edition2024_fds("visibility");
    assert_eq!(
        file_feature_values(&pool, "visibility.proto"),
        (1001, 1, 1, 2)
    );
    for (name, declared, effective) in [
        ("ExportedTopLevelMessage", 2, 2),
        ("LocalTopLevelMessage", 1, 1),
        ("DefaultTopLevelMessage", 0, 2),
        ("DefaultTopLevelMessage.DefaultNestedLocalMessage", 0, 1),
        ("DefaultTopLevelMessage.ExportedNestedMessage", 2, 2),
        ("DefaultTopLevelMessage.ExplicitLocalNestedMessage", 1, 1),
    ] {
        let full = format!("edition2024.visibility.{name}");
        assert!(pool.get_message(&full).is_some(), "missing {full}");
        assert_eq!(
            symbol_feature_values(&pool, &full),
            (1, 1, declared, effective),
            "{full}"
        );
    }
    for (name, declared, effective) in [
        ("ExportedTopLevelEnum", 2, 2),
        ("LocalTopLevelEnum", 1, 1),
        ("DefaultTopLevelEnum", 0, 2),
    ] {
        let full = format!("edition2024.visibility.{name}");
        assert!(pool.get_enum(&full).is_some(), "missing {full}");
        assert_eq!(
            symbol_feature_values(&pool, &full),
            (1, 1, declared, effective),
            "{full}"
        );
    }
    let inherited = edition2024_fds("inheritance");
    assert_eq!(
        symbol_feature_values(
            &inherited,
            "edition2024.inheritance.MessageWithNestedEnums.NestedDefaultEnum"
        ),
        (1, 1, 0, 1)
    );
}

#[test]
fn manual_registration_does_not_inherit_stale_descriptor_metadata() {
    let mut pool = edition2024_fds("visibility");
    let message = "edition2024.visibility.LocalTopLevelMessage";
    let en = "edition2024.visibility.LocalTopLevelEnum";
    assert_eq!(pool.effective_symbol_visibility(message), Some(1));
    assert_eq!(pool.effective_symbol_visibility(en), Some(1));

    drop(pool.register_message(MessageDescriptor::builder(message).build()));
    drop(pool.register_enum(EnumDescriptor {
        full_name: en.into(),
        ..EnumDescriptor::default()
    }));
    assert_eq!(pool.effective_symbol_visibility(message), None);
    assert_eq!(pool.effective_symbol_visibility(en), None);
}

#[test]
fn edition2024_file_metadata_overrides_reach_nested_symbols() {
    let mut features = Vec::new();
    protobuf_test_encode_varint(&mut features, 6, 2);
    protobuf_test_encode_varint(&mut features, 7, 2);
    let fds = edition_feature_fds_with_features("file", &features, 1001);
    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("file features");
    assert_eq!(
        file_feature_values(&pool, "edition_feature.proto"),
        (1001, 2, 2, 2)
    );
    assert_eq!(
        symbol_feature_values(&pool, "features.Message"),
        (2, 2, 0, 2)
    );

    let mut message_features = Vec::new();
    protobuf_test_encode_varint(&mut message_features, 6, 2);
    protobuf_test_encode_varint(&mut message_features, 7, 2);
    let fds = edition_feature_fds_with_features("message", &message_features, 1001);
    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("message features");
    assert_eq!(
        symbol_feature_values(&pool, "features.Message"),
        (2, 2, 0, 2)
    );

    let mut enum_features = Vec::new();
    protobuf_test_encode_varint(&mut enum_features, 6, 2);
    protobuf_test_encode_varint(&mut enum_features, 7, 2);
    let fds = edition_feature_fds_with_features("enum", &enum_features, 1001);
    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("enum features");
    assert_eq!(symbol_feature_values(&pool, "features.Kind"), (2, 2, 0, 2));

    for (default_visibility, top, nested) in [(1, 2, 2), (2, 2, 1), (3, 1, 1), (4, 1, 1)] {
        let mut file = Vec::new();
        protobuf_test_encode_string(&mut file, 1, "scoped.proto");
        protobuf_test_encode_string(&mut file, 2, "scoped");
        protobuf_test_encode_string(&mut file, 12, "editions");
        protobuf_test_encode_varint(&mut file, 14, 1001);
        let mut features = Vec::new();
        protobuf_test_encode_varint(&mut features, 8, default_visibility);
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 50, &features);
        protobuf_test_encode_len(&mut file, 8, &options);
        let mut outer = Vec::new();
        protobuf_test_encode_string(&mut outer, 1, "Outer");
        let mut inner = Vec::new();
        protobuf_test_encode_string(&mut inner, 1, "Inner");
        protobuf_test_encode_len(&mut outer, 3, &inner);
        protobuf_test_encode_len(&mut file, 4, &outer);
        let mut en = Vec::new();
        protobuf_test_encode_string(&mut en, 1, "Kind");
        protobuf_test_encode_len(&mut file, 5, &en);
        let mut fds = Vec::new();
        protobuf_test_encode_len(&mut fds, 1, &file);
        let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("visibility override");
        assert_eq!(
            file_feature_values(&pool, "scoped.proto"),
            (1001, 1, 1, default_visibility as u32)
        );
        assert_eq!(symbol_feature_values(&pool, "scoped.Outer"), (1, 1, 0, top));
        assert_eq!(
            symbol_feature_values(&pool, "scoped.Outer.Inner"),
            (1, 1, 0, nested)
        );
        assert_eq!(symbol_feature_values(&pool, "scoped.Kind"), (1, 1, 0, top));
    }
}

fn edition2024_visibility_consumer(
    type_name: &str,
    field_type: u64,
    dependency: Option<&str>,
) -> Vec<u8> {
    let mut fds = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/edition2024/fds/visibility.fds"
    ))
    .expect("pinned visibility FDS");
    add_visibility_consumer(&mut fds, type_name, field_type, dependency);
    fds
}

fn add_visibility_consumer(
    fds: &mut Vec<u8>,
    type_name: &str,
    field_type: u64,
    dependency: Option<&str>,
) {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "consumer.proto");
    protobuf_test_encode_string(&mut file, 2, "edition2024.consumer");
    if let Some(dependency) = dependency {
        protobuf_test_encode_string(&mut file, 3, dependency);
    }
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, 1001);
    let mut message = Vec::new();
    protobuf_test_encode_string(&mut message, 1, "UsesType");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "value");
    protobuf_test_encode_varint(&mut field, 3, 1);
    protobuf_test_encode_varint(&mut field, 4, 1);
    protobuf_test_encode_varint(&mut field, 5, field_type);
    protobuf_test_encode_string(&mut field, 6, type_name);
    protobuf_test_encode_len(&mut message, 2, &field);
    protobuf_test_encode_len(&mut file, 4, &message);
    protobuf_test_encode_len(fds, 1, &file);
}

fn edition2024_visibility_service_consumer(input_type: &str) -> Vec<u8> {
    let mut fds = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/edition2024/fds/visibility.fds"
    ))
    .expect("pinned visibility FDS");
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "service_consumer.proto");
    protobuf_test_encode_string(&mut file, 2, "edition2024.consumer");
    protobuf_test_encode_string(&mut file, 3, "visibility.proto");
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, 1001);
    let mut service = Vec::new();
    protobuf_test_encode_string(&mut service, 1, "CallService");
    let mut method = Vec::new();
    protobuf_test_encode_string(&mut method, 1, "Call");
    protobuf_test_encode_string(&mut method, 2, input_type);
    protobuf_test_encode_string(
        &mut method,
        3,
        ".edition2024.visibility.ExportedTopLevelMessage",
    );
    protobuf_test_encode_len(&mut service, 2, &method);
    protobuf_test_encode_len(&mut file, 6, &service);
    protobuf_test_encode_len(&mut fds, 1, &file);
    fds
}

fn edition2024_visibility_extension_consumer(type_name: &str, extendee: &str) -> Vec<u8> {
    let mut defs = Vec::new();
    protobuf_test_encode_string(&mut defs, 1, "defs.proto");
    protobuf_test_encode_string(&mut defs, 2, "scoped");
    protobuf_test_encode_string(&mut defs, 12, "editions");
    protobuf_test_encode_varint(&mut defs, 14, 1001);
    let mut target = Vec::new();
    protobuf_test_encode_string(&mut target, 1, "Target");
    let mut range = Vec::new();
    protobuf_test_encode_varint(&mut range, 1, 100);
    protobuf_test_encode_varint(&mut range, 2, 1000);
    protobuf_test_encode_len(&mut target, 5, &range);
    protobuf_test_encode_len(&mut defs, 4, &target);
    let mut extension_type = Vec::new();
    protobuf_test_encode_string(&mut extension_type, 1, "ExtensionType");
    protobuf_test_encode_varint(&mut extension_type, 11, 1);
    protobuf_test_encode_len(&mut defs, 4, &extension_type);

    let mut consumer = Vec::new();
    protobuf_test_encode_string(&mut consumer, 1, "extension_consumer.proto");
    protobuf_test_encode_string(&mut consumer, 2, "scoped");
    protobuf_test_encode_string(&mut consumer, 3, "defs.proto");
    protobuf_test_encode_string(&mut consumer, 12, "editions");
    protobuf_test_encode_varint(&mut consumer, 14, 1001);
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "external");
    protobuf_test_encode_string(&mut field, 2, extendee);
    protobuf_test_encode_varint(&mut field, 3, 101);
    protobuf_test_encode_varint(&mut field, 4, 1);
    protobuf_test_encode_varint(&mut field, 5, 11);
    protobuf_test_encode_string(&mut field, 6, type_name);
    protobuf_test_encode_len(&mut consumer, 7, &field);

    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &defs);
    protobuf_test_encode_len(&mut fds, 1, &consumer);
    fds
}

#[test]
fn edition2024_cross_file_local_symbols_are_rejected() {
    for (name, field_type) in [
        (".edition2024.visibility.ExportedTopLevelMessage", 11),
        (
            ".edition2024.visibility.DefaultTopLevelMessage.ExportedNestedMessage",
            11,
        ),
        (".edition2024.visibility.ExportedTopLevelEnum", 14),
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_visibility_consumer(
                name,
                field_type,
                Some("visibility.proto"),
            ))
            .is_ok(),
            "cross-file exported symbol {name} must remain accessible"
        );
    }
    for (name, field_type) in [
        (".edition2024.visibility.LocalTopLevelMessage", 11),
        (
            ".edition2024.visibility.DefaultTopLevelMessage.DefaultNestedLocalMessage",
            11,
        ),
        (".edition2024.visibility.LocalTopLevelEnum", 14),
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_visibility_consumer(
                name,
                field_type,
                Some("visibility.proto"),
            ))
            .is_err(),
            "cross-file local symbol {name} must be rejected"
        );
    }
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_visibility_service_consumer(
            ".edition2024.visibility.ExportedTopLevelMessage"
        ))
        .is_ok(),
        "service may reference an exported request type"
    );
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_visibility_service_consumer(
            ".edition2024.visibility.LocalTopLevelMessage"
        ))
        .is_err(),
        "service must not reference a cross-file local request type"
    );
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_visibility_extension_consumer(
            ".scoped.Target",
            ".scoped.Target",
        ))
        .is_ok(),
        "extension may reference an exported cross-file type"
    );
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_visibility_extension_consumer(
            ".scoped.ExtensionType",
            ".scoped.Target",
        ))
        .is_err(),
        "extension must not reference a cross-file local type"
    );
    for (type_name, extendee) in [
        (".scoped.MissingType", ".scoped.Target"),
        (".scoped.Target", ".scoped.MissingTarget"),
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_visibility_extension_consumer(
                type_name, extendee
            ))
            .is_err(),
            "unresolved extension reference {type_name} / {extendee}"
        );
    }

    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "same_file.proto");
    protobuf_test_encode_string(&mut file, 2, "scoped");
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, 1001);
    let mut local = Vec::new();
    protobuf_test_encode_string(&mut local, 1, "Hidden");
    protobuf_test_encode_varint(&mut local, 11, 1);
    protobuf_test_encode_len(&mut file, 4, &local);
    let mut owner = Vec::new();
    protobuf_test_encode_string(&mut owner, 1, "Owner");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "hidden");
    protobuf_test_encode_varint(&mut field, 3, 1);
    protobuf_test_encode_varint(&mut field, 4, 1);
    protobuf_test_encode_varint(&mut field, 5, 11);
    protobuf_test_encode_string(&mut field, 6, ".scoped.Hidden");
    protobuf_test_encode_len(&mut owner, 2, &field);
    protobuf_test_encode_len(&mut file, 4, &owner);
    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);
    assert!(
        DescriptorPool::from_file_descriptor_set(&fds).is_ok(),
        "same-file references to local types remain valid"
    );

    for (type_name, field_type, dependency) in [
        (
            ".edition2024.visibility.UnknownMessage",
            11,
            Some("visibility.proto"),
        ),
        (
            ".edition2024.visibility.ExportedTopLevelEnum",
            11,
            Some("visibility.proto"),
        ),
        (".edition2024.visibility.ExportedTopLevelMessage", 11, None),
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_visibility_consumer(
                type_name, field_type, dependency
            ))
            .is_err(),
            "unresolved or unimported 2024 type {type_name} must be rejected"
        );
    }
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_visibility_service_consumer(
            ".edition2024.visibility.MissingRequest"
        ))
        .is_err(),
        "unresolved service request type must not be accepted"
    );
}

#[test]
fn edition2024_visibility_allows_transitive_public_imports_only() {
    for public in [false, true] {
        let mut fds = edition2024_visibility_consumer(
            ".edition2024.visibility.ExportedTopLevelMessage",
            11,
            Some("facade.proto"),
        );
        let mut facade = Vec::new();
        protobuf_test_encode_string(&mut facade, 1, "facade.proto");
        protobuf_test_encode_string(&mut facade, 3, "visibility.proto");
        protobuf_test_encode_string(&mut facade, 12, "editions");
        protobuf_test_encode_varint(&mut facade, 14, 1001);
        if public {
            protobuf_test_encode_varint(&mut facade, 10, 0);
        }
        protobuf_test_encode_len(&mut fds, 1, &facade);
        assert_eq!(
            DescriptorPool::from_file_descriptor_set(&fds).is_ok(),
            public,
            "only a public transitive import exposes the type"
        );
    }
}

#[test]
fn edition2024_strict_visibility_checks_exports_and_enum_namespaces() {
    fn definitions(namespace: &[u8]) -> Vec<u8> {
        let mut file = Vec::new();
        protobuf_test_encode_string(&mut file, 1, "strict.proto");
        protobuf_test_encode_string(&mut file, 2, "strict");
        protobuf_test_encode_string(&mut file, 12, "editions");
        protobuf_test_encode_varint(&mut file, 14, 1001);
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 50, &[8 << 3, 4]); // default_symbol_visibility = STRICT
        protobuf_test_encode_len(&mut file, 8, &options);
        let mut visible = Vec::new();
        protobuf_test_encode_string(&mut visible, 1, "Visible");
        protobuf_test_encode_varint(&mut visible, 11, 2);
        protobuf_test_encode_len(&mut file, 4, &visible);
        protobuf_test_encode_len(&mut file, 4, namespace);
        let mut fds = Vec::new();
        protobuf_test_encode_len(&mut fds, 1, &file);
        fds
    }

    let mut value = Vec::new();
    protobuf_test_encode_string(&mut value, 1, "UNKNOWN");
    protobuf_test_encode_varint(&mut value, 2, 0);
    let mut kind = Vec::new();
    protobuf_test_encode_string(&mut kind, 1, "Kind");
    protobuf_test_encode_len(&mut kind, 2, &value);
    protobuf_test_encode_varint(&mut kind, 6, 2); // export enum
    let mut namespace = Vec::new();
    protobuf_test_encode_string(&mut namespace, 1, "Space");
    protobuf_test_encode_len(&mut namespace, 4, &kind);
    let mut range = Vec::new();
    protobuf_test_encode_varint(&mut range, 1, 1);
    protobuf_test_encode_varint(&mut range, 2, 1 << 29); // 1 to max, exclusive end
    let mut reserved = namespace.clone();
    protobuf_test_encode_len(&mut reserved, 9, &range);

    for (target, ty, allowed) in [
        (".strict.Visible", 11, true),
        (".strict.Space", 11, false),
        (".strict.Space.Kind", 14, true),
    ] {
        let mut fds = definitions(&reserved);
        add_visibility_consumer(&mut fds, target, ty, Some("strict.proto"));
        assert_eq!(
            DescriptorPool::from_file_descriptor_set(&fds).is_ok(),
            allowed,
            "{target}"
        );
        #[cfg(feature = "codegen")]
        assert_eq!(
            pbrs::codegen::generate_from_file_descriptor_set(&fds, &["consumer.proto".into()])
                .is_ok(),
            allowed,
            "{target}"
        );
    }
    let mut local = reserved.clone();
    protobuf_test_encode_varint(&mut local, 11, 1);
    assert!(DescriptorPool::from_file_descriptor_set(&definitions(&local)).is_ok());

    let mut exported = reserved.clone();
    protobuf_test_encode_varint(&mut exported, 11, 2);
    let mut partial = namespace.clone();
    let mut limited = Vec::new();
    protobuf_test_encode_varint(&mut limited, 1, 1);
    protobuf_test_encode_varint(&mut limited, 2, (1 << 29) - 1);
    protobuf_test_encode_len(&mut partial, 9, &limited);
    let mut duplicate = reserved.clone();
    protobuf_test_encode_len(&mut duplicate, 9, &range);
    let mut nested = Vec::new();
    protobuf_test_encode_string(&mut nested, 1, "Outer");
    protobuf_test_encode_len(&mut nested, 3, &reserved);
    let mut child = Vec::new();
    protobuf_test_encode_string(&mut child, 1, "Child");
    protobuf_test_encode_varint(&mut child, 11, 2);
    protobuf_test_encode_len(&mut reserved, 3, &child);
    for (case, invalid) in [
        ("no range", namespace),
        ("exported parent", exported),
        ("partial range", partial),
        ("multiple ranges", duplicate),
        ("nested parent", nested),
        ("nested message", reserved),
    ] {
        let fds = definitions(&invalid);
        assert!(
            DescriptorPool::from_file_descriptor_set(&fds).is_err(),
            "{case}"
        );
        #[cfg(feature = "codegen")]
        assert!(
            pbrs::codegen::generate_from_file_descriptor_set(&fds, &["strict.proto".into()])
                .is_err(),
            "{case}"
        );
    }
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds("file", 8, 4, 1000)).is_err()
    );
}

#[test]
fn edition2024_visibility_rejects_unknown_declarations() {
    for (kind, number, value) in [("message", 11, 3), ("enum", 6, 3), ("message", 11, 99)] {
        let mut file = Vec::new();
        protobuf_test_encode_string(&mut file, 1, "bad_visibility.proto");
        protobuf_test_encode_string(&mut file, 12, "editions");
        protobuf_test_encode_varint(&mut file, 14, 1001);
        let mut desc = Vec::new();
        protobuf_test_encode_string(&mut desc, 1, "Kind");
        protobuf_test_encode_varint(&mut desc, number, value);
        protobuf_test_encode_len(&mut file, if kind == "message" { 4 } else { 5 }, &desc);
        let mut fds = Vec::new();
        protobuf_test_encode_len(&mut fds, 1, &file);
        assert!(
            DescriptorPool::from_file_descriptor_set(&fds).is_err(),
            "accepted {kind} visibility {value}"
        );
    }
}

#[test]
fn edition2024_packed_closed_enum_retains_unknown_numbers() {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "packed_closed.proto");
    protobuf_test_encode_string(&mut file, 2, "features");
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, 1001);
    let mut message = Vec::new();
    protobuf_test_encode_string(&mut message, 1, "Collection");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "values");
    protobuf_test_encode_varint(&mut field, 3, 1);
    protobuf_test_encode_varint(&mut field, 4, 3);
    protobuf_test_encode_varint(&mut field, 5, 14);
    protobuf_test_encode_string(&mut field, 6, ".features.Kind");
    protobuf_test_encode_len(&mut message, 2, &field);
    protobuf_test_encode_len(&mut file, 4, &message);
    let mut en = Vec::new();
    protobuf_test_encode_string(&mut en, 1, "Kind");
    for (number, name) in [(0, "KIND_ZERO"), (1, "KIND_ONE")] {
        let mut value = Vec::new();
        protobuf_test_encode_string(&mut value, 1, name);
        protobuf_test_encode_varint(&mut value, 2, number);
        protobuf_test_encode_len(&mut en, 2, &value);
    }
    let mut features = Vec::new();
    protobuf_test_encode_varint(&mut features, 2, 2);
    let mut options = Vec::new();
    protobuf_test_encode_len(&mut options, 7, &features);
    protobuf_test_encode_len(&mut en, 3, &options);
    protobuf_test_encode_len(&mut file, 5, &en);
    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);

    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("closed enum FDS");
    let desc = pool.get_message("features.Collection").expect("collection");
    assert!(desc.field(1).expect("values").packed);
    let mut parsed = DynamicMessage::parse_with(desc, &[10, 1, 99]).expect("only unknown");
    assert!(!parsed.has(1));
    parsed
        .merge_from_bytes(&[10, 5, 1, 100, 0, 101, 1])
        .unwrap();
    assert_eq!(parsed.get_repeated(1).unwrap(), [1, 0, 1].map(Value::Enum));
    assert_eq!(parsed.unknown_fields().fields.iter().count(), 3);
    assert_eq!(
        parsed.serialize().unwrap(),
        [10, 3, 1, 0, 1, 8, 99, 8, 100, 8, 101]
    );
}

fn check_closed_enum_map(with_pool: bool) {
    use pbrs::rt::UnknownField;

    let fds = include_bytes!("fixtures/edition2024/fds/closed_enum.fds");
    let pool = std::sync::Arc::new(DescriptorPool::from_file_descriptor_set(fds).unwrap());
    let desc = pool.get_message("cg14.reference.Cases").unwrap();
    let parse = |wire: &[u8]| {
        if with_pool {
            DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), wire)
        } else {
            DynamicMessage::parse_with(desc.clone(), wire)
        }
    };
    let key = MapKeyValue::I32(1);
    let mut message = parse(&[0x1a, 4, 8, 1, 16, 1]).unwrap();

    // Inputs map_mixed and map_highbit64 from the C++/upb reference.
    let two = [8, 1, 16, 2];
    let mut negative = vec![8, 1, 16];
    pbrs::rt::encode_varint(&mut negative, u64::MAX);
    let wide = [8, 1, 16, 0x82, 0x80, 0x80, 0x80, 0x10];
    let mut mixed = Vec::new();
    for entry in [&two[..], &[8, 3, 16, 1], &negative] {
        protobuf_test_encode_len(&mut mixed, 3, entry);
    }
    message.merge_from_bytes(&mixed).unwrap();
    let map = message.get_map(3).unwrap();
    assert_eq!(map.len(), 2);
    assert_eq!(map.get(&key), Some(&Value::Enum(1)));
    assert_eq!(map.get(&MapKeyValue::I32(3)), Some(&Value::Enum(1)));

    let mut wide_wire = Vec::new();
    protobuf_test_encode_len(&mut wide_wire, 3, &wide);
    let only_unknown = parse(&wide_wire).unwrap();
    assert!(only_unknown.get_map(3).is_none());
    message.merge_from(only_unknown.as_view());
    message.insert_map(3, key.clone(), Value::Enum(0));
    let expected = [&two[..], &negative, &wide].map(|payload| UnknownField::LengthDelimited {
        number: 3,
        value: payload.to_vec(),
    });
    assert_eq!(message.unknown_fields().fields.as_slice(), &expected);
    let wire = message.serialize().unwrap();
    assert_eq!(message.serialized_len(), wire.len());
    assert_eq!(parse(&wire).unwrap(), message);

    // Read the same field as an OPEN enum. The final retained entry for key
    // 1 carries 0x100000002, whose enum number is 2.
    let mut open = desc.as_ref().clone();
    let entry =
        std::sync::Arc::make_mut(open.fields.get_mut(&3).unwrap().message.as_mut().unwrap());
    let en = entry.fields.get_mut(&2).unwrap().enum_ty.as_mut().unwrap();
    std::sync::Arc::make_mut(en).closed = false;
    let open = std::sync::Arc::new(open);
    let opened = DynamicMessage::parse_with(open.clone(), &wire).unwrap();
    assert_eq!(opened.get_map(3).unwrap().get(&key), Some(&Value::Enum(2)));
    assert!(opened.unknown_fields().fields.is_empty());

    // Both pinned upb releases reject either order and can reorder fields
    // when rebuilding the entry. C++ 36.1 accepts an unknown followed by a
    // known value. pbrs forwards the original key and value order.
    for (first, last) in [(2, 1), (1, 2)] {
        let payload = [8, 9, 8, 1, 16, first, 16, last];
        let mut input = Vec::new();
        protobuf_test_encode_len(&mut input, 3, &payload);
        let closed = parse(&input).unwrap();
        assert!(closed.get_map(3).is_none());
        let forwarded = closed.serialize().unwrap();
        assert_eq!(forwarded, input);
        let opened = DynamicMessage::parse_with(open.clone(), &forwarded).unwrap();
        assert_eq!(
            opened.get_map(3).unwrap().get(&key),
            Some(&Value::Enum(i32::from(last)))
        );
    }
    let valid = parse(&[0x1a, 6, 8, 1, 16, 0, 16, 1, 0x1a, 2, 8, 2]).unwrap();
    let map = valid.get_map(3).unwrap();
    assert_eq!(map.get(&key), Some(&Value::Enum(1)));
    assert_eq!(map.get(&MapKeyValue::I32(2)), Some(&Value::Enum(0)));
    assert!(valid.unknown_fields().fields.is_empty());
    // An unknown followed by an incomplete value still fails wire validation.
    assert!(parse(&[0x1a, 5, 8, 1, 16, 2, 16]).is_err());
}

#[test]
fn edition2024_closed_enum_map_with_pool() {
    check_closed_enum_map(true);
}

#[test]
fn edition2024_closed_enum_map_without_pool() {
    check_closed_enum_map(false);
}

fn edition_feature_fds(target: &str, tag: u32, value: u64, edition: u64) -> Vec<u8> {
    let mut features = Vec::new();
    protobuf_test_encode_varint(&mut features, tag, value);
    edition_feature_fds_with_features(target, &features, edition)
}

fn edition_feature_fds_with_features(target: &str, features: &[u8], edition: u64) -> Vec<u8> {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "edition_feature.proto");
    protobuf_test_encode_string(&mut file, 2, "features");
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, edition);
    if target == "file" {
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 50, features);
        protobuf_test_encode_len(&mut file, 8, &options);
    }
    let mut message = Vec::new();
    protobuf_test_encode_string(&mut message, 1, "Message");
    if target == "message" {
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 12, features);
        protobuf_test_encode_len(&mut message, 7, &options);
    }
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "value");
    protobuf_test_encode_varint(&mut field, 3, 1);
    protobuf_test_encode_varint(&mut field, 4, 1);
    protobuf_test_encode_varint(&mut field, 5, 5);
    if target == "oneof" {
        protobuf_test_encode_varint(&mut field, 9, 0);
    }
    if target == "field" {
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 21, features);
        protobuf_test_encode_len(&mut field, 8, &options);
    }
    protobuf_test_encode_len(&mut message, 2, &field);
    if target == "oneof" {
        let mut oneof = Vec::new();
        protobuf_test_encode_string(&mut oneof, 1, "choice");
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 1, features);
        protobuf_test_encode_len(&mut oneof, 2, &options);
        protobuf_test_encode_len(&mut message, 8, &oneof);
    }
    if target == "extension_range" {
        let mut range = Vec::new();
        protobuf_test_encode_varint(&mut range, 1, 100);
        protobuf_test_encode_varint(&mut range, 2, 101);
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 50, features);
        protobuf_test_encode_len(&mut range, 3, &options);
        protobuf_test_encode_len(&mut message, 5, &range);
    }
    protobuf_test_encode_len(&mut file, 4, &message);
    let mut en = Vec::new();
    protobuf_test_encode_string(&mut en, 1, "Kind");
    let mut zero = Vec::new();
    protobuf_test_encode_string(&mut zero, 1, "KIND_ZERO");
    protobuf_test_encode_varint(&mut zero, 2, 0);
    if target == "enum_value" {
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 2, features);
        protobuf_test_encode_len(&mut zero, 3, &options);
    }
    protobuf_test_encode_len(&mut en, 2, &zero);
    if target == "enum" {
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 7, features);
        protobuf_test_encode_len(&mut en, 3, &options);
    }
    protobuf_test_encode_len(&mut file, 5, &en);
    if matches!(target, "method" | "service") {
        let mut service = Vec::new();
        protobuf_test_encode_string(&mut service, 1, "Service");
        let mut method = Vec::new();
        protobuf_test_encode_string(
            &mut method,
            1,
            if target == "method" { "call" } else { "Call" },
        );
        protobuf_test_encode_string(&mut method, 2, ".features.Message");
        protobuf_test_encode_string(&mut method, 3, ".features.Message");
        let mut options = Vec::new();
        protobuf_test_encode_len(&mut options, 35, features);
        protobuf_test_encode_len(&mut method, 4, &options);
        protobuf_test_encode_len(&mut service, 2, &method);
        if target == "service" {
            let mut options = Vec::new();
            protobuf_test_encode_len(&mut options, 34, features);
            protobuf_test_encode_len(&mut service, 3, &options);
        }
        protobuf_test_encode_len(&mut file, 6, &service);
    }
    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);
    fds
}

fn edition2024_naming_override(desc: &mut Vec<u8>, options_tag: u32, features_tag: u32) {
    let mut features = Vec::new();
    protobuf_test_encode_varint(&mut features, 7, 2);
    let mut options = Vec::new();
    protobuf_test_encode_len(&mut options, features_tag, &features);
    protobuf_test_encode_len(desc, options_tag, &options);
}

fn edition2024_naming_fds(target: &str, override_at: Option<&str>, edition: u64) -> Vec<u8> {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "naming.proto");
    protobuf_test_encode_string(&mut file, 2, "features");
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, edition);
    if override_at == Some("file") {
        edition2024_naming_override(&mut file, 8, 50);
    }

    let mut message = Vec::new();
    protobuf_test_encode_string(
        &mut message,
        1,
        if target == "message" {
            "badName"
        } else {
            "Message"
        },
    );
    let mut field = Vec::new();
    protobuf_test_encode_string(
        &mut field,
        1,
        if target == "field" {
            "badField"
        } else {
            "value"
        },
    );
    protobuf_test_encode_varint(&mut field, 3, 1);
    protobuf_test_encode_varint(&mut field, 4, 1);
    protobuf_test_encode_varint(&mut field, 5, 5);
    if target == "oneof" {
        protobuf_test_encode_varint(&mut field, 9, 0);
    }
    if override_at == Some("field") {
        edition2024_naming_override(&mut field, 8, 21);
    }
    protobuf_test_encode_len(&mut message, 2, &field);
    if target == "oneof" {
        let mut oneof = Vec::new();
        protobuf_test_encode_string(&mut oneof, 1, "badName");
        if override_at == Some("oneof") {
            edition2024_naming_override(&mut oneof, 2, 1);
        }
        protobuf_test_encode_len(&mut message, 8, &oneof);
    }
    if target == "nested_message" {
        let mut nested = Vec::new();
        protobuf_test_encode_string(&mut nested, 1, "badNested");
        if override_at == Some("nested_message") {
            edition2024_naming_override(&mut nested, 7, 12);
        }
        protobuf_test_encode_len(&mut message, 3, &nested);
    }
    if target == "extension" {
        let mut range = Vec::new();
        protobuf_test_encode_varint(&mut range, 1, 100);
        protobuf_test_encode_varint(&mut range, 2, 101);
        protobuf_test_encode_len(&mut message, 5, &range);
    }
    if override_at == Some("message") {
        edition2024_naming_override(&mut message, 7, 12);
    }
    protobuf_test_encode_len(&mut file, 4, &message);
    if target == "extension" {
        let mut ext = Vec::new();
        protobuf_test_encode_string(&mut ext, 1, "badField");
        protobuf_test_encode_string(&mut ext, 2, ".features.Message");
        protobuf_test_encode_varint(&mut ext, 3, 100);
        protobuf_test_encode_varint(&mut ext, 4, 1);
        protobuf_test_encode_varint(&mut ext, 5, 5);
        if override_at == Some("extension") {
            edition2024_naming_override(&mut ext, 8, 21);
        }
        protobuf_test_encode_len(&mut file, 7, &ext);
    }

    let mut en = Vec::new();
    protobuf_test_encode_string(
        &mut en,
        1,
        if target == "enum" { "badName" } else { "Kind" },
    );
    let mut value = Vec::new();
    protobuf_test_encode_string(
        &mut value,
        1,
        if target == "enum_value" {
            "badValue"
        } else {
            "KIND_ZERO"
        },
    );
    protobuf_test_encode_varint(&mut value, 2, 0);
    if override_at == Some("enum_value") {
        edition2024_naming_override(&mut value, 3, 2);
    }
    protobuf_test_encode_len(&mut en, 2, &value);
    if override_at == Some("enum") {
        edition2024_naming_override(&mut en, 3, 7);
    }
    protobuf_test_encode_len(&mut file, 5, &en);

    let mut service = Vec::new();
    protobuf_test_encode_string(
        &mut service,
        1,
        if target == "service" {
            "badName"
        } else {
            "Service"
        },
    );
    let mut method = Vec::new();
    protobuf_test_encode_string(
        &mut method,
        1,
        if target == "method" {
            "badName"
        } else {
            "Call"
        },
    );
    let message_type = if target == "message" {
        ".features.badName"
    } else {
        ".features.Message"
    };
    protobuf_test_encode_string(&mut method, 2, message_type);
    protobuf_test_encode_string(&mut method, 3, message_type);
    if override_at == Some("method") {
        edition2024_naming_override(&mut method, 4, 35);
    }
    protobuf_test_encode_len(&mut service, 2, &method);
    if override_at == Some("service") {
        edition2024_naming_override(&mut service, 3, 34);
    }
    protobuf_test_encode_len(&mut file, 6, &service);

    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);
    fds
}

#[test]
fn edition2024_naming_rejects_invalid_names_and_honors_inheritance() {
    for target in [
        "message",
        "nested_message",
        "field",
        "enum",
        "enum_value",
        "oneof",
        "service",
        "method",
        "extension",
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_naming_fds(target, None, 1001))
                .is_err(),
            "Edition 2024 accepted invalid {target} name"
        );
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_naming_fds(
                target,
                Some(target),
                1001
            ))
            .is_ok(),
            "{target} STYLE_LEGACY override should opt out"
        );
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_naming_fds(target, None, 1000))
                .is_ok(),
            "Edition 2023 must preserve legacy {target} names"
        );
    }
    for (target, override_at) in [
        ("field", "file"),
        ("enum_value", "file"),
        ("field", "message"),
        ("nested_message", "message"),
        ("method", "service"),
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_naming_fds(
                target,
                Some(override_at),
                1001
            ))
            .is_ok(),
            "{override_at} STYLE_LEGACY must reach {target}"
        );
    }
}

fn edition2024_single_field_fds(
    number: u64,
    label: u64,
    field_type: u64,
    option: Option<(u32, u64)>,
    proto3_optional: bool,
    edition: u64,
    syntax: &str,
) -> Vec<u8> {
    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "field.proto");
    protobuf_test_encode_string(&mut file, 12, syntax);
    protobuf_test_encode_varint(&mut file, 14, edition);
    let mut message = Vec::new();
    protobuf_test_encode_string(&mut message, 1, "Message");
    let mut field = Vec::new();
    protobuf_test_encode_string(&mut field, 1, "value");
    protobuf_test_encode_varint(&mut field, 3, number);
    protobuf_test_encode_varint(&mut field, 4, label);
    protobuf_test_encode_varint(&mut field, 5, field_type);
    if let Some((number, value)) = option {
        let mut options = Vec::new();
        protobuf_test_encode_varint(&mut options, number, value);
        protobuf_test_encode_len(&mut field, 8, &options);
    }
    if proto3_optional {
        protobuf_test_encode_varint(&mut field, 17, 1);
    }
    protobuf_test_encode_len(&mut message, 2, &field);
    protobuf_test_encode_len(&mut file, 4, &message);
    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);
    fds
}

#[test]
fn edition2024_rejects_removed_field_constructs_and_unknown_types() {
    for (number, label, field_type, option, proto3_optional) in [
        (1, 0, 5, None, false),
        (1, 2, 5, None, false),
        (1, u64::from(u32::MAX) + 2, 5, None, false),
        (0, 1, 5, None, false),
        (19_000, 1, 5, None, false),
        (536_870_912, 1, 5, None, false),
        (u64::from(u32::MAX) + 2, 1, 5, None, false),
        (1, 1, 0, None, false),
        (1, 1, 10, None, false),
        (1, 1, 19, None, false),
        (1, 1, u64::from(u32::MAX) + 5, None, false),
        (1, 3, 5, Some((2, 0)), false),
        (1, 1, 9, Some((1, 1)), false),
        (1, 1, 5, None, true),
    ] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition2024_single_field_fds(
                number,
                label,
                field_type,
                option,
                proto3_optional,
                1001,
                "editions"
            ))
            .is_err(),
            "accepted Edition 2024 number={number} label={label} type={field_type} option={option:?}"
        );
    }
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_single_field_fds(
            1, 1, 5, None, false, 1001, "proto3"
        ))
        .is_err(),
        "Edition 2024 cannot inherit proto3 defaults"
    );
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_single_field_fds(
            1,
            3,
            5,
            Some((2, 0)),
            false,
            1000,
            "editions"
        ))
        .is_ok(),
        "existing Edition 2023 descriptor handling must stay unchanged"
    );
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition2024_single_field_fds(
            1, 2, 5, None, false, 998, "proto2"
        ))
        .is_ok(),
        "proto2 required fields must still load"
    );

    for (file_option, weak_dependency) in [(Some((10, 0)), false), (None, true)] {
        let mut file = Vec::new();
        protobuf_test_encode_string(&mut file, 1, "legacy_option.proto");
        protobuf_test_encode_string(&mut file, 12, "editions");
        protobuf_test_encode_varint(&mut file, 14, 1001);
        if let Some((number, value)) = file_option {
            let mut options = Vec::new();
            protobuf_test_encode_varint(&mut options, number, value);
            protobuf_test_encode_len(&mut file, 8, &options);
        }
        if weak_dependency {
            protobuf_test_encode_string(&mut file, 3, "missing.proto");
            protobuf_test_encode_varint(&mut file, 11, 0);
        }
        let mut fds = Vec::new();
        protobuf_test_encode_len(&mut fds, 1, &file);
        assert!(
            DescriptorPool::from_file_descriptor_set(&fds).is_err(),
            "removed 2024 file option or weak import must be rejected"
        );
    }
}

#[test]
fn edition2024_rejects_unresolved_features_and_invalid_targets() {
    for (target, tag, value) in [
        ("file", 1, 0),
        ("file", 2, 99),
        ("file", 4, 1),
        ("file", 6, 99),
        ("file", 7, 3),
        ("file", 8, 5),
        ("file", 9, 1),
        ("file", 1, u64::from(u32::MAX) + 2),
        ("message", 1, 1),
        ("message", 8, 2),
        ("field", 2, 2),
        ("field", 6, 2),
        ("enum", 1, 1),
        ("enum", 8, 2),
        ("method", 1, 1),
        ("method", 9, 1),
        ("service", 1, 1),
        ("service", 9, 1),
        ("oneof", 1, 1),
        ("oneof", 9, 1),
        ("enum_value", 2, 2),
        ("enum_value", 9, 1),
        ("extension_range", 1, 1),
        ("extension_range", 9, 1),
    ] {
        let bytes = edition_feature_fds(target, tag, value, 1001);
        assert!(
            DescriptorPool::from_file_descriptor_set(&bytes).is_err(),
            "{target} accepted feature {tag}={value}"
        );
    }
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds("method", 7, 2, 1001))
            .is_ok(),
        "method-level legacy naming style is a supported target"
    );
    for target in ["service", "oneof", "enum_value", "extension_range"] {
        assert!(
            DescriptorPool::from_file_descriptor_set(&edition_feature_fds(target, 7, 2, 1001))
                .is_ok(),
            "{target} must accept its supported naming feature"
        );
    }
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds("file", 1, 1, 1002)).is_err(),
        "unknown edition must not inherit Edition 2023 semantics"
    );
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds("file", 1, 1, 0)).is_err(),
        "an unnumbered editions file has no resolved defaults"
    );
    let mut wrong_wire = Vec::new();
    protobuf_test_encode_len(&mut wrong_wire, 1, b"\x01");
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds_with_features(
            "file",
            &wrong_wire,
            1001,
        ))
        .is_err(),
        "a known feature with the wrong wire type must fail"
    );
    let mut unknown_wire = Vec::new();
    protobuf_test_encode_len(&mut unknown_wire, 9, b"\x01");
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds_with_features(
            "file",
            &unknown_wire,
            1001,
        ))
        .is_err(),
        "an unknown length-delimited feature must fail"
    );
    let mut cpp_feature = Vec::new();
    protobuf_test_encode_len(&mut cpp_feature, 1000, b"\x08\x01");
    assert!(
        DescriptorPool::from_file_descriptor_set(&edition_feature_fds_with_features(
            "file",
            &cpp_feature,
            1001,
        ))
        .is_ok(),
        "language-specific feature extensions remain valid"
    );

    let mut file = Vec::new();
    protobuf_test_encode_string(&mut file, 1, "bad_feature_wire.proto");
    protobuf_test_encode_string(&mut file, 12, "editions");
    protobuf_test_encode_varint(&mut file, 14, 1001);
    let mut options = Vec::new();
    protobuf_test_encode_varint(&mut options, 50, 1);
    protobuf_test_encode_len(&mut file, 8, &options);
    let mut fds = Vec::new();
    protobuf_test_encode_len(&mut fds, 1, &file);
    assert!(
        DescriptorPool::from_file_descriptor_set(&fds).is_err(),
        "a malformed FileOptions.features field must not become a custom option"
    );
}

#[test]
fn edition2023_and_proto_defaults_remain_unchanged() {
    let earlier = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential/differential.fds"
    ))
    .expect("PB-03 differential FDS");
    let pool = DescriptorPool::from_file_descriptor_set(&earlier).expect("PB-03 FDS");
    assert_eq!(
        pool.get_message("differential.Proto2Presence")
            .expect("proto2")
            .field(1)
            .expect("optional int32")
            .presence,
        Presence::Explicit
    );
    assert_eq!(
        pool.get_message("differential.Proto3Presence")
            .expect("proto3")
            .field(1)
            .expect("implicit int32")
            .presence,
        Presence::Implicit
    );
    assert!(
        pool.get_message("differential.Proto3Presence")
            .expect("proto3")
            .field(1)
            .expect("implicit int32")
            .utf8_validate,
        "pre-2024 descriptors must retain inherited UTF-8 flags"
    );
    assert!(
        pool.get_enum("differential.ClosedEnum")
            .expect("closed")
            .closed
    );
    assert!(!pool.get_enum("differential.OpenEnum").expect("open").closed);

    let fds = edition_feature_fds("file", 1, 1, 1000);
    let pool = DescriptorPool::from_file_descriptor_set(&fds).expect("Edition 2023 FDS");
    assert_eq!(
        pool.get_message("features.Message")
            .expect("Edition 2023")
            .field(1)
            .expect("value")
            .presence,
        Presence::Explicit
    );
    assert!(
        pool.get_message("features.Message")
            .expect("Edition 2023")
            .field(1)
            .expect("value")
            .utf8_validate
    );
}

#[test]
fn bundled_reference_pool_preserves_supported_editions() {
    let fds = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/vendor/google/conformance_fds.bin"
    ));
    let pool = DescriptorPool::from_file_descriptor_set(fds).expect("bundled reference FDS");
    for (file, features) in [
        ("google/protobuf/test_messages_proto2.proto", (0, 2, 2, 1)),
        ("google/protobuf/test_messages_proto3.proto", (0, 1, 2, 1)),
        (
            "conformance/test_protos/test_messages_edition2023.proto",
            (1000, 1, 2, 1),
        ),
    ] {
        assert!(pool.get_file(file).is_some(), "missing {file}");
        assert_eq!(file_feature_values(&pool, file), features, "{file}");
    }
}

// --- PK-18: compiled dynamic-parse tables ------------------------------------

fn pk18_pool() -> DescriptorPool {
    let fds = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/vendor/google/conformance_fds.bin"
    ));
    DescriptorPool::from_file_descriptor_set(fds).expect("bundled reference FDS")
}

#[test]
fn replacing_an_extendee_drops_only_invalidated_extension_names() {
    let mut pool = pk18_pool();
    let shared = pool.clone();
    let key = "protobuf_test_messages.editions.extension_string";
    let (host, extension) = pool.get_extension(key).unwrap();
    let name = &host.full_name;

    // Replacing a descriptor with the same schema keeps its declarations.
    let same = pool.register_message((*host).clone());
    assert!(std::sync::Arc::ptr_eq(
        &pool.get_extension(key).unwrap().0,
        &same
    ));

    // Reusing the tag for a regular field must not resurrect the old extension.
    let plain = MessageDescriptor::builder(name)
        .field(FieldDescriptor::new(
            "replacement",
            extension.number,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Explicit,
        ))
        .build();
    pool.register_message(plain);
    assert!(pool.get_extension(key).is_none());
    assert!(pool.extension_numbers_of(name).is_empty());
    assert!(pool.file_for_extension(name, extension.number).is_none());
    assert!(
        pool.get_extension("protobuf_test_messages.proto2.extension_string")
            .is_some()
    );
    assert_eq!(
        shared.get_extension(key).unwrap().1.number,
        extension.number
    );
    pool.register_message((*host).clone());
    assert_eq!(
        pool.extension_numbers_of(name),
        shared.extension_numbers_of(name)
    );
    assert_eq!(
        pool.file_for_extension(name, extension.number),
        Some(host.file_name.as_str())
    );
}

#[test]
fn field_by_name_keeps_alias_precedence_and_tracks_mutations() {
    let mut desc = MessageDescriptor::builder("example.Alias").build();
    for (number, name) in [(1, "word"), (2, "other"), (3, "third")] {
        desc.fields.insert(
            number,
            FieldDescriptor::new(
                name,
                number,
                FieldType::String,
                Cardinality::Optional,
                Presence::Explicit,
            ),
        );
    }
    for (name, number) in [
        ("word", 1),
        ("Word", 2),
        ("pkg.word", 3),
        ("écho", 2),
        ("", 3),
    ] {
        desc.fields_by_name.insert(name.into(), number);
    }
    desc.fields_by_json_name.insert("Word".into(), 3);
    desc.fields_by_json_name.insert("WORD".into(), 2);
    desc.fields_by_json_name.insert("jsonOnly".into(), 1);
    for (key, expected) in [
        ("Word", Some(2)), // Exact protobuf name beats JSON.
        ("WORD", Some(2)), // JSON beats ASCII folding.
        ("WoRD", Some(1)),
        ("[PKG.Word]", Some(3)), // Fold the full name before trying a suffix.
        ("unknown.Word", Some(2)), // Exact suffix beats folded suffix.
        ("unknown.WORD", Some(1)), // A suffix only probes protobuf names.
        ("unknown.jsonOnly", None),
        ("[unknown.éCHO]", Some(2)),
        ("ÉCHO", None),
        ("[]", Some(3)),
        ("pkg.", Some(3)),
        ("[[word]]", None),
        ("unresolved", None),
    ] {
        assert_eq!(desc.field_by_name(key).map(|f| f.number), expected, "{key}");
    }
    // A stale alias still shadows fallback names until the alias itself is removed.
    desc.fields.remove(&2);
    assert!(desc.field_by_name("Word").is_none());
    assert!(desc.field_by_name("unknown.Word").is_none());
    desc.fields_by_name.remove("Word");
    assert_eq!(desc.field_by_name("Word").unwrap().number, 3);
    assert_eq!(desc.field_by_name("unknown.Word").unwrap().number, 1);
}

#[test]
fn field_by_name_resolves_qualified_extensions_and_group_aliases() {
    let pool = pk18_pool();
    let ty = "protobuf_test_messages.proto2.TestAllTypesProto2";
    let message = pool.get_message(ty).unwrap();
    assert_eq!(
        message.field_by_name("MultiWordGroupField").unwrap().number,
        204
    );
    let set = pool
        .get_message(&format!("{ty}.MessageSetCorrect"))
        .unwrap();
    for (owner, number) in [(1, 1_547_769), (2, 4_135_312)] {
        let key = format!("{ty}.MessageSetCorrectExtension{owner}.message_set_extension");
        let (parent, field) = pool.get_extension(&key).unwrap();
        assert!(std::sync::Arc::ptr_eq(&set, &parent));
        assert_eq!(field.number, number);
        assert_eq!(
            set.field_by_name(&format!("[{key}]")).unwrap().number,
            number
        );
    }
    let desc = edition2024_fds("overrides")
        .get_message("edition2024.overrides.OverridesMessage")
        .unwrap();
    for name in [
        "delimited_message",
        "delimitedMessage",
        "SubDelimited",
        "subdelimited",
    ] {
        assert_eq!(desc.field_by_name(name).unwrap().number, 5, "{name}");
    }
    assert!(desc.field_by_name("SubJsonBestEffort").is_none());
}

fn pk18_tat(pool: &DescriptorPool) -> std::sync::Arc<MessageDescriptor> {
    let names = pool.collect_names();
    let name = names
        .iter()
        .find(|n| *n == "protobuf_test_messages.proto3.TestAllTypesProto3")
        .or_else(|| names.iter().find(|n| n.ends_with("TestAllTypesProto3")))
        .expect("TestAllTypesProto3 in pool");
    pool.get_message(name).expect("tat descriptor")
}

/// Pool-cached tables give byte-identical results on every parse, including
/// nested and repeated message fields.
#[test]
fn pk18_pool_tables_give_identical_results_across_parses() {
    let pool = std::sync::Arc::new(pk18_pool());
    let desc = pk18_tat(&pool);
    let nested_field = desc
        .fields
        .values()
        .find(|f| {
            f.field_type == FieldType::Message
                && !f.is_map
                && f.cardinality != Cardinality::Repeated
        })
        .expect("singular nested field");
    let nested_desc = nested_field.message.clone().expect("linked nested type");
    let repeated_field = desc
        .fields
        .values()
        .find(|f| {
            f.field_type == FieldType::Message
                && !f.is_map
                && f.cardinality == Cardinality::Repeated
        })
        .expect("repeated nested field");

    let mut inner = DynamicMessage::new(nested_desc);
    let scalar_field = inner
        .descriptor()
        .fields
        .values()
        .find(|f| f.field_type == FieldType::Int32)
        .map(|f| f.number);
    if let Some(number) = scalar_field {
        inner.set(number, Value::Int32(7));
    }
    let mut msg = DynamicMessage::new(desc.clone());
    msg.set(nested_field.number, Value::Message(inner.clone()));
    for _ in 0..3 {
        msg.push(repeated_field.number, Value::Message(inner.clone()));
    }
    let payload = msg.serialize().expect("serialize");

    let first =
        DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &payload).expect("parse");
    let second =
        DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &payload).expect("parse");
    assert_eq!(first, second);
    assert_eq!(
        first.serialize().expect("reserialize"),
        second.serialize().expect("reserialize")
    );
    assert_eq!(first, msg);
}

/// Pool-less descriptors compile fresh per parse, so hand-built descriptor
/// mutation stays visible exactly as before.
#[test]
fn pk18_hand_built_descriptor_mutation_visible_between_parses() {
    let desc = MessageDescriptor::builder("pk18.Mutable")
        .field(FieldDescriptor::new(
            "id",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .build();
    let mut desc = std::sync::Arc::new(desc);
    let bytes = [0x08, 0x2A, 0x10, 0x2B];
    let first = DynamicMessage::parse_with(desc.clone(), &bytes).expect("parse");
    assert_eq!(first.get_singular(1), Some(&Value::Int32(42)));
    assert!(first.get_singular(2).is_none());
    assert_eq!(first.unknown_fields().fields.as_slice().len(), 1);
    drop(first);

    let live = std::sync::Arc::get_mut(&mut desc).expect("unique owner");
    live.fields.insert(
        2,
        FieldDescriptor::new(
            "extra",
            2,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ),
    );
    let second = DynamicMessage::parse_with(desc.clone(), &bytes).expect("parse");
    assert_eq!(second.get_singular(2), Some(&Value::Int32(43)));
    assert!(second.unknown_fields().fields.as_slice().is_empty());
}

/// Nested-type resolution stays pool-first: a foreign descriptor whose
/// `type_name` names a pool message parses with the pool's shape even when
/// its linked descriptor disagrees.
#[test]
fn pk18_pool_resolution_wins_over_descriptor_link() {
    let pool = pk18_pool();
    let pool_msg = pk18_tat(&pool);
    assert!(pool_msg.field(1).is_some());
    let mut f = FieldDescriptor::new(
        "sub",
        1,
        FieldType::Message,
        Cardinality::Optional,
        Presence::Explicit,
    );
    f.type_name = Some(format!(".{}", pool_msg.full_name));
    f.message = Some(std::sync::Arc::new(
        MessageDescriptor::builder("pk18.Decoy")
            .field(FieldDescriptor::new(
                "decoy",
                9,
                FieldType::Int32,
                Cardinality::Optional,
                Presence::Implicit,
            ))
            .build(),
    ));
    let outer = std::sync::Arc::new(MessageDescriptor::builder("pk18.Outer").field(f).build());
    let bytes = [0x0A, 0x02, 0x08, 0x05];
    let msg = DynamicMessage::parse_with_pool(outer, Some(std::sync::Arc::new(pool)), &bytes)
        .expect("parse");
    let Value::Message(inner) = msg.get_singular(1).expect("sub") else {
        panic!("sub is not a message");
    };
    assert_eq!(inner.descriptor().full_name, pool_msg.full_name);
    assert!(inner.get_singular(1).is_some());
}

/// Messages registered after the pool table cache was built compile fresh
/// and parse normally.
#[test]
fn pk18_registered_message_parses_after_cache_built() {
    let mut pool = pk18_pool();
    let desc = pk18_tat(&pool);
    let _ = DynamicMessage::parse_with_pool(
        desc,
        Some(std::sync::Arc::new(pool.clone())),
        &[0x08, 0x01],
    )
    .expect("first parse builds the pool cache");
    let extra = MessageDescriptor::builder("pk18.Extra")
        .field(FieldDescriptor::new(
            "id",
            1,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .build();
    let extra = pool.register_message(extra);
    let msg =
        DynamicMessage::parse_with_pool(extra, Some(std::sync::Arc::new(pool)), &[0x08, 0x01])
            .expect("parse");
    assert_eq!(msg.get_singular(1), Some(&Value::Int32(1)));
}

/// The table entry point keeps its split-unknown contract against the unified
/// engine: message bytes plus unknown bytes equal the inline serialization.
#[test]
fn pk18_table_split_matches_inline_bytes() {
    let pool = std::sync::Arc::new(pk18_pool());
    let desc = pk18_tat(&pool);
    let payload = [0x08, 0x01, 0x80, 0x80, 0x01, 0x09];
    let inline =
        DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &payload).expect("parse");
    let tabled = pbrs::table::parse_dynamic_table_with(desc, Some(pool), &payload, 0, true)
        .expect("table parse");
    let mut combined = tabled.msg.serialize().expect("table serialize");
    tabled.unknown.encode(&mut combined);
    assert_eq!(combined, inline.serialize().expect("inline serialize"));
    assert_eq!(tabled.unknown, *inline.unknown_fields());
}

/// Replacing a registered message keeps both generations parsing with their
/// original fields, including when a caller uses the old descriptor with
/// the updated pool.
#[test]
fn pk18_replaced_message_parses_with_fresh_table() {
    fn shape(fields: &[(u32, &str)]) -> MessageDescriptor {
        let mut b = MessageDescriptor::builder("pk18.Swap");
        for (number, name) in fields {
            b = b.field(FieldDescriptor::new(
                name.to_string(),
                *number,
                FieldType::Int32,
                Cardinality::Optional,
                Presence::Implicit,
            ));
        }
        b.build()
    }
    let mut pool = pk18_pool();
    let v1 = pool.register_message(shape(&[(1, "a")]));
    let mut pool = std::sync::Arc::new(pool);
    let first = DynamicMessage::parse_with_pool(v1.clone(), Some(pool.clone()), &[0x08, 0x2A])
        .expect("parse v1");
    assert_eq!(first.get_singular(1), Some(&Value::Int32(42)));
    drop(first);

    let live = std::sync::Arc::get_mut(&mut pool).expect("unique pool");
    let v2 = live.register_message(shape(&[(2, "b")]));
    assert_eq!(v1.full_name, v2.full_name);
    assert!(!std::sync::Arc::ptr_eq(&v1, &v2));

    let with_v2 =
        DynamicMessage::parse_with_pool(v2, Some(pool.clone()), &[0x10, 0x2B]).expect("parse v2");
    assert_eq!(with_v2.get_singular(2), Some(&Value::Int32(43)));
    assert!(with_v2.unknown_fields().fields.as_slice().is_empty());
    let with_v1 =
        DynamicMessage::parse_with_pool(v1, Some(pool.clone()), &[0x08, 0x2A]).expect("parse v1");
    assert_eq!(with_v1.get_singular(1), Some(&Value::Int32(42)));
    assert!(with_v1.unknown_fields().fields.as_slice().is_empty());
}

#[test]
fn replacing_a_registered_message_releases_its_warmed_table() {
    use std::sync::Arc;

    let mut pool = Arc::new(DescriptorPool::new());
    let mut retired = Vec::new();
    for _ in 0..16 {
        let descriptor = Arc::get_mut(&mut pool)
            .unwrap()
            .register_message(MessageDescriptor::builder("replace.Empty").build());
        retired.push(Arc::downgrade(&descriptor));
        // A nonempty wire forces table lookup even when the descriptor has no fields.
        let message =
            DynamicMessage::parse_with_pool(descriptor, Some(pool.clone()), &[8, 1]).unwrap();
        assert_eq!(message.unknown_fields().fields.as_slice().len(), 1);
    }
    let current = retired.pop().unwrap();
    assert!(current.upgrade().is_some());
    assert!(
        retired
            .iter()
            .all(|descriptor| descriptor.upgrade().is_none())
    );

    let snapshot = pool.as_ref().clone();
    drop(
        Arc::get_mut(&mut pool)
            .unwrap()
            .register_message(MessageDescriptor::builder("replace.Empty").build()),
    );
    assert!(
        current.upgrade().is_some(),
        "the old pool still owns its registration"
    );
    drop(snapshot);
    assert!(current.upgrade().is_none());
}

/// A foreign descriptor parsed with a pool is never cached: the pool must not
/// pin it, and later `Arc::get_mut` mutation stays visible on the next parse.
#[test]
fn pk18_foreign_descriptor_mutation_visible_with_pool() {
    let pool = std::sync::Arc::new(pk18_pool());
    let mut desc = std::sync::Arc::new(
        MessageDescriptor::builder("pk18.Foreign")
            .field(FieldDescriptor::new(
                "id",
                1,
                FieldType::Int32,
                Cardinality::Optional,
                Presence::Implicit,
            ))
            .build(),
    );
    let bytes = [0x08, 0x2A, 0x10, 0x2B];
    let first =
        DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &bytes).expect("parse");
    assert_eq!(first.get_singular(1), Some(&Value::Int32(42)));
    assert!(first.get_singular(2).is_none());
    drop(first);

    let live = std::sync::Arc::get_mut(&mut desc).expect("pool cache must not pin foreign desc");
    live.fields.insert(
        2,
        FieldDescriptor::new(
            "extra",
            2,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ),
    );
    let second =
        DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &bytes).expect("parse");
    assert_eq!(second.get_singular(2), Some(&Value::Int32(43)));
    assert!(second.unknown_fields().fields.as_slice().is_empty());
}

/// Map entries decode with last-wins keys and historical defaults for absent
/// sides, through the direct entry decoder.
#[test]
fn pk18_map_entries_last_wins_with_defaults() {
    let entry = MessageDescriptor::builder("pk18.ScoresEntry")
        .field(FieldDescriptor::new(
            "key",
            1,
            FieldType::String,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .field(FieldDescriptor::new(
            "value",
            2,
            FieldType::Int32,
            Cardinality::Optional,
            Presence::Implicit,
        ))
        .build();
    let mut scores = FieldDescriptor::new(
        "scores",
        5,
        FieldType::Message,
        Cardinality::Repeated,
        Presence::Explicit,
    );
    scores.is_map = true;
    scores.message = Some(std::sync::Arc::new(entry));
    let desc = std::sync::Arc::new(
        MessageDescriptor::builder("pk18.Holder")
            .field(scores)
            .build(),
    );
    let payload = [
        0x2A, 0x05, 0x0A, 0x01, b'a', 0x10, 0x01, // {"a": 1}
        0x2A, 0x05, 0x0A, 0x01, b'a', 0x10, 0x02, // {"a": 2} wins
        0x2A, 0x02, 0x10, 0x03, // missing key -> ""
        0x2A, 0x03, 0x0A, 0x01, b'b', // missing value -> 0
    ];
    let msg = DynamicMessage::parse_with(desc.clone(), &payload).expect("parse");
    let map = msg.get_map(5).expect("scores map");
    assert_eq!(map.len(), 3);
    let key = |s: &[u8]| MapKeyValue::String(ProtoString::from_bytes(s));
    assert_eq!(map.get(&key(b"a")), Some(&Value::Int32(2)));
    assert_eq!(map.get(&key(b"")), Some(&Value::Int32(3)));
    assert_eq!(map.get(&key(b"b")), Some(&Value::Int32(0)));
    let round =
        DynamicMessage::parse_with(desc, &msg.serialize().expect("serialize")).expect("reparse");
    assert_eq!(round, msg);
}
