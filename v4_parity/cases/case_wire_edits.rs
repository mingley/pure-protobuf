//! What a parsed message keeps, merges and writes after it changes.
use crate::target::{TARGET, Target, canonical};
use googletest::prelude::*;
use map_unittest_rust_proto::*;
use parity_rust_proto::Enums;
use protobuf::prelude::*;
use protobuf::*;
use unittest_rust_proto::test_all_types::OneofFieldCase;
use unittest_rust_proto::*;

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// A length-delimited field.
fn field(number: u64, payload: impl AsRef<[u8]>) -> Vec<u8> {
    let mut out = Vec::new();
    varint(number << 3 | 2, &mut out);
    varint(payload.as_ref().len() as u64, &mut out);
    out.extend_from_slice(payload.as_ref());
    out
}

fn number(number: u64, value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    varint(number << 3, &mut out);
    varint(value, &mut out);
    out
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|w| w == part)
}

#[gtest]
fn the_last_map_entry_wins() {
    let entry = |key: u64, value: u64| field(1, [number(1, key), number(2, value)].concat());
    let wire = [
        entry(1, 10),
        entry(2, 20),
        entry(1, 11),
        entry(3, 30),
        entry(1, 12),
    ]
    .concat();
    let mut m = TestMap::parse(&wire).unwrap();
    assert_eq!(m.map_int32_int32().len(), 3);
    assert_eq!(m.map_int32_int32().get(1), Some(12));
    m.merge_from(TestMap::parse(&entry(2, 21)).unwrap().as_view());
    assert_eq!(m.map_int32_int32().get(2), Some(21));
    let back = TestMap::parse(&m.serialize().unwrap()).unwrap();
    let mut pairs: Vec<_> = back.map_int32_int32().iter().collect();
    pairs.sort();
    assert_eq!(pairs, [(1, 12), (2, 21), (3, 30)]);

    // Within one entry too, in any order. A missing part is the default.
    let wire = [
        field(1, [number(2, 5), number(1, 7), number(2, 6)].concat()),
        field(1, number(1, 8)),
        field(1, number(2, 9)),
    ];
    let m = TestMap::parse(&wire.concat()).unwrap();
    let mut pairs: Vec<_> = m.map_int32_int32().iter().collect();
    pairs.sort();
    assert_eq!(pairs, [(0, 9), (7, 6), (8, 0)]);
}

#[gtest]
fn a_later_message_value_replaces_the_map_value() {
    let entry = |value: Vec<u8>| field(1, [number(1, 1), field(2, value)].concat());
    let wire = [entry(number(1, 5)), entry(number(2, 6))].concat();
    let m = TestMapWithMessages::parse(&wire).unwrap();
    let value = m.map_int32_all_types().get(1).unwrap();
    assert_eq!(
        (value.has_optional_int32(), value.optional_int64()),
        (false, 6)
    );
}

#[gtest]
fn long_string_keys_replace_each_other() {
    let key = "k".repeat(300);
    let entry = |key: &str, value: &str| field(14, [field(1, key), field(2, value)].concat());
    let wire = [
        entry(&key, "a"),
        entry(&key[1..], "b"),
        entry(&key, "c"),
        entry("", "d"),
    ]
    .concat();
    let mut m = TestMap::parse(&wire).unwrap();
    assert_eq!(m.map_string_string().len(), 3);
    assert_eq!(m.map_string_string().get(key.as_str()).unwrap(), "c");
    assert!(m.map_string_string_mut().remove(key.as_str()));
    assert!(!m.map_string_string_mut().remove(key.as_str()));
    assert_eq!(m.map_string_string().get("").unwrap(), "d");
    assert_eq!(m.map_string_string().get(&key[1..]).unwrap(), "b");
}

#[gtest]
fn the_last_oneof_member_wins() {
    let uint = number(111, 7);
    let message = field(112, number(1, 8));
    let text = field(113, "text");
    let cases: [(&[&[u8]], OneofFieldCase); 5] = [
        (&[&uint, &text], OneofFieldCase::OneofString),
        (&[&text, &uint], OneofFieldCase::OneofUint32),
        (&[&text, &message], OneofFieldCase::OneofNestedMessage),
        (
            &[&message, &text, &message],
            OneofFieldCase::OneofNestedMessage,
        ),
        (&[&message, &uint, &text], OneofFieldCase::OneofString),
    ];
    for (parts, case) in cases {
        let mut m = TestAllTypes::parse(&parts.concat()).unwrap();
        assert_eq!(m.oneof_field_case(), case);
        // Only the last member is written.
        assert_eq!(canonical(&m), *parts.last().unwrap());
        for _ in 0..3 {
            m.set_oneof_string("x");
            assert_eq!(m.serialize().unwrap(), field(113, "x"));
            m.set_oneof_nested_message(proto!(test_all_types::NestedMessage { bb: 4 }));
            assert_eq!(m.serialize().unwrap(), field(112, number(1, 4)));
            m.set_oneof_uint32(0);
            assert_eq!(m.serialize().unwrap(), number(111, 0));
        }
        m.clear_oneof_uint32();
        assert_eq!(m.oneof_field_case(), OneofFieldCase::not_set);
        assert!(m.serialize().unwrap().is_empty());
    }
}

#[gtest]
fn a_mutable_accessor_selects_the_member() {
    if TARGET == Target::Google {
        // A failed assertion in C ends the process.
        return;
    }
    let mut m = TestAllTypes::new();
    m.set_oneof_string("s");
    m.oneof_nested_message_mut().set_bb(4);
    assert_eq!(m.oneof_field_case(), OneofFieldCase::OneofNestedMessage);
    assert_eq!(m.serialize().unwrap(), field(112, number(1, 4)));
}

#[gtest]
fn a_oneof_message_merges_only_with_itself() {
    let one = field(8, field(6, "a"));
    let two = field(8, field(9, [1]));
    let m = Enums::parse(&[&one[..], &two].concat()).unwrap();
    assert_eq!(
        (m.child().text().as_bytes(), m.child().open().len()),
        (&b"a"[..], 1)
    );
    // Another member in between drops the first half.
    let m = Enums::parse(&[&one[..], &field(6, "b"), &two].concat()).unwrap();
    assert_eq!((m.child().has_text(), m.child().open().len()), (false, 1));

    // The same when the first half is in the message already.
    let mut m = Enums::parse(&one).unwrap();
    v4_parity::merge_bytes(&mut m, &two);
    assert_eq!((m.child().has_text(), m.child().open().len()), (true, 1));
    v4_parity::merge_bytes(&mut m, &[field(6, "b"), two].concat());
    assert_eq!((m.child().has_text(), m.child().open().len()), (false, 1));
}

#[gtest]
fn parts_of_one_child_merge() {
    let parts = [
        field(1, field(2, number(1, 1))),
        field(2, field(44, "a")),
        field(1, field(2, number(2, 2))),
        field(2, field(44, "b")),
        field(1, field(1, field(2, number(1, 3)))),
        field(2, number(31, 5)),
    ];
    let whole = NestedTestAllTypes::parse(&parts.concat()).unwrap();
    let mut merged = NestedTestAllTypes::new();
    for part in &parts {
        merged.merge_from(NestedTestAllTypes::parse(part).unwrap().as_view());
    }
    assert_eq!(canonical(&merged), canonical(&whole));
    for mut m in [whole.clone(), whole, merged] {
        assert_eq!(m.child().payload().optional_int32(), 1);
        assert_eq!(m.child().payload().optional_int64(), 2);
        assert_eq!(m.child().child().payload().optional_int32(), 3);
        assert!(m.payload().repeated_string().iter().eq(["a", "b"]));
        m.child_mut().payload_mut().clear_optional_int32();
        let back = NestedTestAllTypes::parse(&m.serialize().unwrap()).unwrap();
        assert_eq!(back.child().payload().has_optional_int32(), false);
        assert_eq!(back.child().payload().optional_int64(), 2);
        assert_eq!(back.payload().repeated_int32().get(0), Some(5));
    }
}

#[gtest]
fn numbers_parse_packed_and_expanded() {
    // Field 90 is packed and 31 is not. Each accepts both and mixes them.
    let mixed = |n: u64| [number(n, 1), field(n, [2, 3]), number(n, 4), field(n, [])].concat();
    let m = TestPackedTypes::parse(&mixed(90)).unwrap();
    assert!(m.packed_int32().iter().eq([1, 2, 3, 4]));
    assert_eq!(
        TestPackedTypes::parse(&m.serialize().unwrap())
            .unwrap()
            .packed_int32()
            .len(),
        4
    );
    let mut m = TestAllTypes::parse(&mixed(31)).unwrap();
    m.repeated_int32_mut().push(5);
    assert_eq!(
        m.serialize().unwrap(),
        (1..6).flat_map(|v| number(31, v)).collect::<Vec<_>>()
    );
}

#[gtest]
fn unknown_fields_outlive_edits() {
    let extra = [
        field(9999, "unknown"),
        number(9998, 3),
        vec![0xe3, 0xf0, 4, 8, 1, 0xe4, 0xf0, 4],
    ]
    .concat();
    let wire = [
        field(2, [&extra[..], &number(1, 1)].concat()),
        extra.clone(),
        field(3, [&number(1000, 1)[..], &extra].concat()),
    ]
    .concat();
    let mut m = NestedTestAllTypes::parse(&wire).unwrap();
    let all = |m: &NestedTestAllTypes| {
        let bytes = m.serialize().unwrap();
        bytes.windows(extra.len()).filter(|w| *w == extra).count()
    };
    assert_eq!(all(&m), 3);
    m.payload_mut().set_optional_int32(9);
    m.child_mut().payload_mut().set_optional_string("new");
    m.repeated_child_mut().push(NestedTestAllTypes::new());
    assert_eq!(all(&m), 3);
    let mut copy = m.clone();
    let mut other = NestedTestAllTypes::new();
    other.set_child(m.as_view());
    other.merge_from(m.as_view());
    assert_eq!(all(&other), 6);
    // Fields go with the message that holds them.
    copy.repeated_child_mut().clear();
    assert_eq!(all(&copy), 2);
    copy.payload_mut().clear_optional_int32();
    assert_eq!(all(&copy), 2);
    copy.clear_payload();
    assert_eq!(all(&copy), 1);
    copy.clear();
    assert!(copy.serialize().unwrap().is_empty());
    assert_eq!(all(&m), 3);
}

#[gtest]
fn required_fields_are_checked_at_every_level() {
    let full = [number(1, 1), number(3, 2), number(33, 3)].concat();
    let part = number(1, 1);
    let good = [field(1, &full), field(2, &full)].concat();
    assert!(TestRequiredForeign::parse(&good).is_ok());
    assert!(TestRequiredForeign::parse(&[]).is_ok());
    // One value of the list, the child, or a message that a map holds.
    let bad = [
        field(1, &part),
        [good.clone(), field(2, &part)].concat(),
        field(2, []),
    ];
    for wire in &bad {
        assert!(TestRequiredForeign::parse(wire).is_err());
        let m = TestRequiredForeign::parse_dont_enforce_required(wire).unwrap();
        assert_eq!(m.serialize().unwrap(), *wire);
    }
    // Google's parser wants each half of a split child to be whole.
    let halves = [field(1, &part), field(1, &full[2..])].concat();
    assert_eq!(
        TestRequiredForeign::parse(&halves).is_ok(),
        TARGET != Target::Google
    );
    let entry = |value: &[u8]| field(1, [number(1, 1), field(2, value)].concat());
    assert!(TestRequiredMessageMap::parse(&entry(&full)).is_ok());
    assert!(TestRequiredMessageMap::parse(&entry(&part)).is_err());
    assert!(TestRequiredMessage::parse(&good).is_err());
    assert!(TestRequiredMessage::parse(&[&good[..], &field(3, &full)].concat()).is_ok());

    // Edits can remove a required field. A failed parse can be followed by a good one.
    let mut m = TestRequiredForeign::parse(&good).unwrap();
    m.optional_message_mut().clear_b();
    assert!(TestRequiredForeign::parse(&m.serialize().unwrap()).is_err());
    assert!(m.clear_and_parse(&bad[0]).is_err());
    assert!(m.clear_and_parse(&good).is_ok());
    assert_eq!(m.serialize().unwrap(), good);
}

/// `edges` messages inside each other, with `leaf` in the last.
fn nested(tag: u64, edges: usize, leaf: Vec<u8>) -> Vec<u8> {
    (0..edges).fold(leaf, |inner, _| field(tag, inner))
}

#[gtest]
fn nesting_stops_at_one_hundred() {
    for leaf in [vec![], number(2, 7)] {
        for depth in [99, 100] {
            let wire = nested(1, depth, leaf.clone());
            let m = TestRecursiveMessage::parse(&wire).unwrap();
            // Google's kernel and ours can read one level more than they write.
            let one_less = matches!(TARGET, Target::Google | Target::RustOut);
            let written = (depth == 99 || !one_less).then_some(wire);
            assert_eq!(m.serialize().ok(), written);
            assert_eq!(m.clone().serialize().ok(), written);
        }
        assert!(TestRecursiveMessage::parse(&nested(1, 101, leaf)).is_err());
    }
    let map = |edges| (0..edges).fold(vec![], |inner: Vec<u8>, _| field(1, field(2, inner)));
    assert!(TestRecursiveMapMessage::parse(&map(50)).is_ok());
    assert!(TestRecursiveMapMessage::parse(&map(51)).is_err());
    // Deeper input must not use more stack. A debug build needs about 400 KiB.
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || {
            assert!(TestRecursiveMessage::parse(&nested(1, 20_000, vec![])).is_err());
            assert!(TestRecursiveMapMessage::parse(&map(20_000)).is_err());
            assert!(TestEmptyMessage::parse(&[0x0b].repeat(1_000_000)).is_err());
            assert!(TestAllTypes::parse(&[0x0b].repeat(1_000_000)).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

#[gtest]
fn cut_inputs_are_errors() {
    let mut m = NestedTestAllTypes::new();
    m.payload_mut().set_optional_string("text");
    m.payload_mut().set_optional_fixed64(7);
    m.payload_mut().set_repeated_double([1.0, 2.0].into_iter());
    m.payload_mut().optionalgroup_mut().set_a(300);
    m.child_mut()
        .payload_mut()
        .set_repeated_string(["a", "b"].into_iter());
    let inner = m.serialize().unwrap();
    let wire = field(1, &inner);
    assert!(NestedTestAllTypes::parse(&wire).is_ok());
    let mut reused = NestedTestAllTypes::new();
    for cut in 1..wire.len() {
        assert!(NestedTestAllTypes::parse(&wire[..cut]).is_err(), "{cut}");
        assert!(reused.clear_and_parse(&wire[..cut]).is_err(), "{cut}");
        reused.payload_mut().set_optional_int32(1);
    }
    reused.clear_and_parse(&wire).unwrap();
    assert_eq!(reused.child().serialize().unwrap(), inner);
}
