//! pbrs regressions using the same generated types as the upstream tests.

use crate::map_unittest_rust_proto::TestMap;
use crate::unittest_rust_proto::{TestAllTypes, TestRecursiveMessage, TestRequired};
use pbrs::{message_eq, AsView, Parse, Serialize};

#[test]
fn maps_compare_by_key_without_reordering_storage() {
    let mut a = TestMap::new();
    let mut b = TestMap::new();
    for k in -32..32 {
        a.map_int32_int32_mut().insert(k, k + 1);
        b.map_int32_int32_mut().insert(-k - 1, -k);
    }
    let before = b.serialize().unwrap();
    assert!(message_eq(&a, &b));
    assert!(message_eq(&b.as_view(), &a.as_view()));
    assert_eq!(b.serialize().unwrap(), before);
    b.map_int32_int32_mut().insert(0, 42);
    assert!(!message_eq(&a, &b));
    b.map_int32_int32_mut().remove(0);
    assert!(!message_eq(&a, &b));
    b.map_int32_int32_mut().insert(100, 1);
    assert!(!message_eq(&a, &b));
    b.map_int32_int32_mut().clear();
    assert!(message_eq(&b, &TestMap::new()));
}

#[test]
fn nested_maps_match_values_and_preserve_message_presence() {
    let mut a = TestMap::new();
    let mut b = TestMap::new();
    let mut value = TestAllTypes::new();
    value.set_optional_int32(0);
    a.map_int32_all_types_mut().insert(1, value.clone());
    a.map_int32_all_types_mut().insert(2, TestAllTypes::new());
    b.map_int32_all_types_mut().insert(2, TestAllTypes::new());
    b.map_int32_all_types_mut().insert(1, value);
    assert!(message_eq(&a, &a));
    assert!(message_eq(&a, &b));
    assert!(message_eq(
        &a,
        &TestMap::parse(&b.serialize().unwrap()).unwrap()
    ));
    b.map_int32_all_types_mut().insert(1, TestAllTypes::new());
    assert!(!message_eq(&a, &b));

    let x = TestAllTypes::new();
    let mut y = TestAllTypes::new();
    let _ = y.optional_nested_message_mut();
    assert!(!message_eq(&x, &y));
    assert!(message_eq(
        &x.optional_nested_message(),
        &y.optional_nested_message()
    ));
}

#[test]
fn parsed_runs_edits_and_repeated_order() {
    let mut a = TestAllTypes::new();
    for i in 0..64 {
        let name = if i % 2 == 0 { "aa" } else { "bb" };
        a.repeated_bytes_mut().push(name.as_bytes());
        a.repeated_string_mut().push(name);
        a.repeated_nested_message_mut().push_default().set_bb(i);
    }
    let mut b = TestAllTypes::parse(&a.serialize().unwrap()).unwrap();
    assert!(message_eq(&a, &b));
    b.repeated_string_mut().set(0, "aa");
    b.repeated_bytes_mut().set(1, b"bb".as_slice());
    assert!(message_eq(&a, &b));
    assert!(message_eq(&b, &b));
    b.repeated_string_mut().set(0, "bb");
    b.repeated_string_mut().set(1, "aa");
    assert!(!message_eq(&a, &b));
}

#[test]
fn fixed_values_compare_by_bits() {
    let mut a = TestMap::new();
    a.map_sfixed32_sfixed32_mut().insert(-1, i32::MIN);
    a.map_sfixed64_sfixed64_mut().insert(-1, i64::MIN);
    a.map_int32_float_mut()
        .insert(1, f32::from_bits(0x7fc0_0001));
    a.map_int32_double_mut().insert(2, -0.0);
    let mut b = TestMap::parse(&a.serialize().unwrap()).unwrap();
    assert!(message_eq(&a, &b));
    b.map_int32_double_mut().insert(2, 0.0);
    assert!(!message_eq(&a, &b));
    b.map_int32_double_mut().insert(2, -0.0);
    b.map_int32_float_mut()
        .insert(1, f32::from_bits(0x7fc0_0002));
    assert!(!message_eq(&a, &b));
}

#[test]
fn unknown_fields_still_compare_in_retained_order() {
    let a = TestRecursiveMessage::parse(&[0x50, 1, 0x58, 2]).unwrap();
    let b = TestRecursiveMessage::parse(&[0x58, 2, 0x50, 1]).unwrap();
    assert!(message_eq(&a, &a.clone()));
    assert!(!message_eq(&a, &b));
    assert!(!message_eq(&a, &TestRecursiveMessage::new()));
}

#[test]
fn equality_keeps_the_serializers_depth_and_initialization_rules() {
    let required = TestRequired::new();
    assert_eq!(
        message_eq(&required, &required),
        required.serialize().is_ok()
    );
    let mut chain = TestRecursiveMessage::new();
    // The kernel with fixed offsets writes what it reads, one level more.
    let fixed = cfg!(feature = "fixed-kernel");
    for _ in 1..pbrs::RECURSION_LIMIT + u32::from(fixed) {
        let mut parent = TestRecursiveMessage::new();
        parent.set_a(chain);
        chain = parent;
    }
    assert!(chain.serialize().is_ok());
    assert!(message_eq(&chain, &chain));
    let mut parent = TestRecursiveMessage::new();
    parent.set_a(chain);
    assert!(parent.serialize().is_err());
    // It also sees that two references are one message.
    assert_eq!(message_eq(&parent, &parent), fixed);
    assert!(!message_eq(&parent, &parent.as_view().to_owned()));
}

#[test]
fn singular_strings_and_bytes_copy_only_the_live_values() {
    for len in [0, 1, 10, 11, 14, 15, 127, 128, 4096] {
        let mut original = TestAllTypes::new();
        let bytes = (0..len).map(|i| i as u8).collect::<Vec<_>>();
        let text = "λ".repeat(len);
        original.set_optional_string("replaced string payload");
        original.set_optional_bytes(b"replaced binary payload".as_slice());
        original.set_optional_string(text.as_str());
        original.set_optional_bytes(bytes.as_slice());
        let encoded = original.serialize().unwrap();
        let parsed = TestAllTypes::parse(&encoded).unwrap();
        assert!(message_eq(&original, &parsed));
        let copy = original.clone();
        original.set_optional_string("other");
        assert!(!message_eq(&original, &copy));
        drop(original);
        assert_eq!(copy.optional_string().as_bytes(), text.as_bytes());
        assert_eq!(copy.optional_bytes(), bytes.as_slice());
        assert!(message_eq(&copy, &parsed));
        assert_eq!(copy.serialize().unwrap(), encoded);
    }
}

#[test]
fn matcher_ignores_unknowns_through_map_repeated_and_singular_children() {
    use crate::unittest_rust_proto::test_all_types::NestedMessage;
    use pbrs::__internal::MatcherEq;

    fn example(known: u8, unknown: u8) -> TestMap {
        let child = NestedMessage::parse(&[0x08, known, 0x50, unknown]).unwrap();
        let mut value = TestAllTypes::new();
        value.set_optional_nested_message(child.clone());
        value.repeated_nested_message_mut().push(child);
        let mut map = TestMap::new();
        map.map_int32_all_types_mut().insert(1, value);
        map
    }

    let left = example(7, 1);
    let right = example(7, 2);
    assert!(left.matches(&right));
    assert!(!message_eq(&left, &right));
    assert!(!left.matches(&example(8, 1)));
}
