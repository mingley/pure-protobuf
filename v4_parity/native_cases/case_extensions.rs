//! Extension identifiers. Google's crate has the type, but protoc 36.2 emits
//! no identifiers for Rust, so these cases run on the native crate only.

use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;

use crate::protos::extensions_rust_proto as ext;
use crate::protos::parity_extensions_rust_proto as local;
use crate::protos::unittest_rust_proto as fields;
use ext::{SimpleSubmessage, TestExtensions, test_extensions};
use local::{Closed, Host, Part, part};

macro_rules! scalar_cases {
    ($message:ty: $($id:path => $absent:expr, $value:expr;)*) => {$({
        let mut message = <$message>::new();
        assert_that!($id.has(&message), eq(false));
        assert_that!($id.get(&message), eq($absent));
        $id.set(&mut message, $value);
        assert_that!($id.has(&message), eq(true));
        assert_that!($id.get(&message), eq($value));
        let mut parsed = <$message>::parse(&message.serialize().unwrap()).unwrap();
        assert_that!($id.has(parsed.as_view()), eq(true));
        assert_that!($id.get(parsed.as_view()), eq($value));
        // The default value is stored once it is set.
        $id.set(parsed.as_mut(), $absent);
        assert_that!($id.has(&parsed), eq(true));
        $id.clear(&mut parsed);
        assert_that!($id.has(&parsed), eq(false));
        assert_that!(parsed.serialize().unwrap().is_empty(), eq(true));
    })*};
}

#[gtest]
fn singular_values_of_every_type() {
    scalar_cases! { TestExtensions:
        ext::I32_EXTENSION => 0, i32::MIN;
        ext::I32_EXTENSION_WITH_DEFAULT => 100, -1;
        ext::I64_EXTENSION => 0, i64::MIN;
        ext::U32_EXTENSION => 0, u32::MAX;
        ext::U64_EXTENSION => 0, u64::MAX;
        ext::F32_EXTENSION => 0.0, 1.5;
        ext::F64_EXTENSION => 0.0, -2.5;
        ext::BOOL_EXTENSION => false, true;
        ext::STR_EXTENSION => "", "héllo";
        ext::ENUM_EXTENSION => ext::TestEnum::Foo, ext::TestEnum::Bar;
        ext::CLOSED_ENUM_EXTENSION => ext::ClosedEnum::ClosedZero, ext::ClosedEnum::ClosedOne;
        ext::I32_EXTENSION_SEPARATE_FILE => 0, 7;
        test_extensions::NESTED_EXTENSION => 0, 9;
    }
    scalar_cases! { Host:
        local::ZIG32 => 0, i32::MIN;
        local::ZIG64 => 0, i64::MIN;
        local::FIX32 => 0, u32::MAX;
        local::FIX64 => 0, u64::MAX;
        local::SFIX32 => 0, -3;
        local::SFIX64 => 0, -4;
        local::RAW => b"a\x01b".as_slice(), b"\xff\0".as_slice();
        local::LABEL => "none", "set";
        local::CLOSED => Closed::Second, Closed::First;
        local::RATIO => f32::NEG_INFINITY, 0.25;
        local::SMALL => 1e-300, 4.0;
        local::SHARED_NAME => 0, 1;
        part::SHARED_NAME => 0, 2;
        local::TAKEN_ => 0, 3;
        local::TYPE => 0, 4;
    }
    assert_that!(ext::I32_EXTENSION.number(), eq(1));
    assert_that!(part::PART.full_name(), eq("parity.ext.Part.part"));
}

#[gtest]
fn message_extensions() {
    let id = ext::SUBMESSAGE_EXTENSION;
    let mut m = TestExtensions::new();
    assert_that!(id.has(&m), eq(false));
    assert_that!(id.get(&m).i32_field(), eq(123));

    id.get_mut(&mut m).set_i32_field(5);
    assert_that!(id.has(&m), eq(true));
    id.get_mut(m.as_mut()).set_i32_field(6);
    assert_that!(id.get(&m).i32_field(), eq(6));

    let mut parsed = TestExtensions::parse(&m.serialize().unwrap()).unwrap();
    assert_that!(id.get(&parsed).i32_field(), eq(6));
    // The view outlives the borrow of a temporary message view.
    let view = id.get(parsed.as_view());
    assert_that!(view.has_i32_field(), eq(true));

    let mut other = SimpleSubmessage::new();
    other.set_i32_field(8);
    id.set(&mut parsed, other.as_view());
    assert_that!(id.get(&parsed).i32_field(), eq(8));
    id.clear(&mut parsed);
    assert_that!(id.has(&parsed), eq(false));
    assert_that!(id.get(&parsed).i32_field(), eq(123));
}

#[gtest]
fn edits_show_in_the_encoded_size() {
    let mut m = Host::new();
    m.set_id(1);
    part::PART.get_mut(&mut m).set_number(1);
    let small = m.serialized_len();
    assert_that!(m.serialize().unwrap().len(), eq(small));
    part::PART.get_mut(&mut m).labels_mut().push("a longer label");
    assert_that!(m.serialized_len(), gt(small));
    assert_that!(m.serialize().unwrap().len(), eq(m.serialized_len()));
    let back = Host::parse(&m.serialize().unwrap()).unwrap();
    assert_that!(part::PART.get(&back).labels().get(0).unwrap(), eq("a longer label"));
}

#[gtest]
fn repeated_records_of_a_message_merge() {
    let mut first = Host::new();
    let mut edit = part::PART.get_mut(&mut first);
    edit.set_number(1);
    edit.labels_mut().push("a");
    let mut second = Host::new();
    part::PART.get_mut(&mut second).labels_mut().push("b");

    let mut wire = first.serialize().unwrap();
    wire.extend(second.serialize().unwrap());
    let parsed = Host::parse(&wire).unwrap();
    // The same data arrives by parsing onto, or merging into, an edited value.
    let mut onto = first.clone();
    onto.merge_from_bytes(&second.serialize().unwrap()).unwrap();
    let mut merged = first.clone();
    merged.merge_from(second.as_view());
    for m in [parsed, onto, merged] {
        let part = part::PART.get(&m);
        assert_that!(part.number(), eq(1));
        assert_that!(part.labels().iter().map(|s| s.to_string()).collect::<Vec<_>>(), eq(&vec!["a".to_string(), "b".to_string()]));
    }
}

#[gtest]
fn delimited_messages_use_group_tags() {
    let mut m = Host::new();
    local::DELIMITED.get_mut(&mut m).set_number(3);
    let bytes = m.serialize().unwrap();
    // Tag 121 with wire types 3 and 4 around the field.
    assert_that!(bytes, eq(&vec![0xcb, 0x07, 8, 3, 0xcc, 0x07]));
    let mut back = Host::parse(&bytes).unwrap();
    assert_that!(local::DELIMITED.get(&back).number(), eq(3));
    local::DELIMITEDS.get_mut(&mut back).push(Part::new());
    local::DELIMITEDS.get_mut(&mut back).push(local::DELIMITED.get(&m));
    let back = Host::parse(&back.serialize().unwrap()).unwrap();
    assert_that!(local::DELIMITEDS.get(&back).len(), eq(2));
    assert_that!(local::DELIMITEDS.get(&back).get(1).unwrap().number(), eq(3));
}

#[gtest]
fn extensions_nest() {
    let mut m = Host::new();
    let mut depth = part::PART.get_mut(&mut m);
    for _ in 0..40 {
        depth.set_number(1);
        depth = local::NESTED_PART.get_mut(depth);
    }
    let bytes = m.serialize().unwrap();
    let back = Host::parse(&bytes).unwrap();
    let mut view = part::PART.get(&back);
    let mut levels = 0;
    while view.number() == 1 {
        levels += 1;
        view = local::NESTED_PART.get(view);
    }
    assert_that!(levels, eq(40));
}

macro_rules! repeated_cases {
    ($message:ty: $($id:path => $values:expr;)*) => {$({
        let values = $values;
        let mut m = <$message>::new();
        assert_that!($id.get(&m).is_empty(), eq(true));
        $id.get_mut(&mut m).push(values[0]);
        $id.get_mut(&mut m).push(values[1]);
        let mut back = <$message>::parse(&m.serialize().unwrap()).unwrap();
        for m in [&m, &back] {
            assert_that!($id.get(m).len(), eq(2));
            assert_that!($id.get(m).get(1).unwrap() == values[1], eq(true));
        }
        $id.set(&mut back, values.iter().copied());
        assert_that!($id.get(&back).len(), eq(values.len()));
        $id.clear(&mut back);
        assert_that!($id.get(&back).len(), eq(0));
        assert_that!(back.serialize().unwrap().is_empty(), eq(true));
    })*};
}

#[gtest]
fn repeated_values_of_every_type() {
    repeated_cases! { TestExtensions:
        ext::REPEATED_I32_EXTENSION => [1, i32::MIN, 3];
        ext::REPEATED_I64_EXTENSION => [1, i64::MIN];
        ext::REPEATED_U32_EXTENSION => [1, u32::MAX];
        ext::REPEATED_U64_EXTENSION => [1, u64::MAX];
        ext::REPEATED_F32_EXTENSION => [1.0, 2.5];
        ext::REPEATED_F64_EXTENSION => [1.0, 2.5];
        ext::REPEATED_BOOL_EXTENSION => [false, true, false];
        ext::REPEATED_STR_EXTENSION => ["", "b"];
        ext::REPEATED_ENUM_EXTENSION => [ext::TestEnum::Bar, ext::TestEnum::Foo];
    }
    repeated_cases! { Host:
        local::ZIGS => [-1, i32::MAX];
        local::FIXES => [1, u64::MAX];
        local::RAWS => [b"\xff".as_slice(), b"".as_slice()];
        local::CLOSEDS => [Closed::First, Closed::Second];
        local::EXPANDED => [4, -4];
    }
    let mut m = TestExtensions::new();
    let id = ext::REPEATED_SUBMESSAGE_EXTENSION;
    id.get_mut(&mut m).push_default().set_i32_field(4);
    id.get_mut(&mut m).push(SimpleSubmessage::new());
    let back = TestExtensions::parse(&m.serialize().unwrap()).unwrap();
    assert_that!(id.get(&back).iter().map(|s| s.i32_field()).collect::<Vec<_>>(), eq(&vec![4, 123]));
}

#[gtest]
fn packed_and_expanded_records_mix() {
    // Tag 222: one value, a run of two, one value. Then the packed field 211.
    let wire = [0xf0, 0x0d, 1, 0xf2, 0x0d, 2, 2, 3, 0xf0, 0x0d, 4, 0x98, 0x0d, 1];
    let mut m = Host::parse(&wire).unwrap();
    assert_that!(local::EXPANDED.get(&m).iter().collect::<Vec<_>>(), eq(&vec![1, 2, 3, 4]));
    assert_that!(local::ZIGS.get(&m).iter().collect::<Vec<_>>(), eq(&vec![-1]));
    local::EXPANDED.get_mut(&mut m).set(0, 9);
    local::ZIGS.get_mut(&mut m).push(1);
    assert_that!(
        m.serialize().unwrap(),
        eq(&vec![0xf0, 0x0d, 9, 0xf0, 0x0d, 2, 0xf0, 0x0d, 3, 0xf0, 0x0d, 4, 0x9a, 0x0d, 2, 1, 2])
    );
}

#[gtest]
fn values_that_do_not_fit_stay_unknown() {
    // Closed enum 120 = 6 then 77, and repeated 220 = [5, 78].
    let wire = [0xc0, 0x07, 6, 0xc0, 0x07, 77, 0xe2, 0x0d, 2, 5, 78];
    let mut m = Host::parse(&wire).unwrap();
    assert_that!(local::CLOSED.get(&m), eq(Closed::Second));
    assert_that!(local::CLOSEDS.get(&m).iter().collect::<Vec<_>>(), eq(&vec![Closed::First]));
    local::CLOSED.set(&mut m, Closed::First);
    local::CLOSEDS.get_mut(&mut m).push(Closed::Second);
    let bytes = m.serialize().unwrap();
    assert_that!(bytes.windows(3).any(|w| w == [0xc0, 0x07, 77]), eq(true));
    assert_that!(bytes.windows(3).any(|w| w == [0xe0, 0x0d, 78]), eq(true));

    // A varint for the string, invalid UTF-8, and a truncated message.
    let wire = [0xb0, 0x07, 1, 0xb2, 0x07, 1, 0xff, 0xa2, 0x06, 2, 8, 0x80];
    let m = Host::parse(&wire).unwrap();
    assert_that!(local::LABEL.has(&m), eq(false));
    assert_that!(local::LABEL.get(&m), eq("none"));
    assert_that!(part::PART.get(&m).number(), eq(0));
    assert_that!(m.serialize().unwrap(), eq(&wire.to_vec()));
    let m = Host::parse(&[0xba, 0x07, 1, 0xff]).unwrap();
    assert_that!(local::LOOSE.get(&m).as_bytes(), eq(b"\xff".as_slice()));
}

#[gtest]
fn copies_and_comparisons_follow_the_value() {
    let mut a = Host::new();
    part::PART.get_mut(&mut a).set_number(1);
    local::ZIGS.get_mut(&mut a).push(1);
    let mut b = a.clone();
    assert_that!(a == b, eq(true));
    let parsed = Host::parse(&a.serialize().unwrap()).unwrap();
    assert_that!(a == parsed, eq(true));
    part::PART.get_mut(&mut b).set_number(2);
    assert_that!(a == b, eq(false));
    assert_that!(part::PART.get(&a).number(), eq(1));
    a.take_from(b.as_mut());
    assert_that!(part::PART.get(&a).number(), eq(2));
    assert_that!(part::PART.has(&b), eq(false));
    a.clear();
    assert_that!(part::PART.has(&a), eq(false));
}

#[gtest]
fn views_stay_valid_across_threads() {
    let mut m = Host::new();
    part::PART.get_mut(&mut m).set_number(7);
    local::ZIGS.set(&mut m, 0..50);
    let m = Host::parse(&m.serialize().unwrap()).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let zigs = local::ZIGS.get(&m);
                let part = part::PART.get(&m);
                assert_eq!((zigs.len(), part.number()), (50, 7));
            });
        }
    });
}

#[gtest]
fn hosts_and_values_can_come_from_other_packages() {
    let mut m = TestExtensions::new();
    local::FROM_OTHER_PACKAGE.get_mut(&mut m).set_number(4);
    assert_that!(local::FROM_OTHER_PACKAGE.get(&m).number(), eq(4));
}

// The unittest schema predates Edition 2024, so its messages store known
// extensions as fields. Identifiers and accessors reach the same value.
#[gtest]
fn identifiers_work_on_extensions_stored_as_fields() {
    let mut m = fields::TestAllExtensions::new();
    scalar_cases! { fields::TestAllExtensions:
        fields::OPTIONAL_INT32_EXTENSION => 0, 5;
        fields::DEFAULT_INT32_EXTENSION => 41, 42;
        fields::DEFAULT_STRING_EXTENSION => "hello", "bye";
        fields::OPTIONAL_BYTES_EXTENSION => b"".as_slice(), b"x".as_slice();
        fields::OPTIONAL_SINT64_EXTENSION => 0, -5;
    }
    fields::OPTIONAL_INT32_EXTENSION.set(&mut m, 5);
    assert_that!(m.optional_int32_extension(), eq(5));
    fields::OPTIONAL_NESTED_MESSAGE_EXTENSION.get_mut(&mut m).set_bb(3);
    assert_that!(fields::OPTIONAL_NESTED_MESSAGE_EXTENSION.get(&m).bb(), eq(3));
    fields::REPEATED_INT32_EXTENSION.get_mut(&mut m).push(1);
    fields::REPEATED_INT32_EXTENSION.get_mut(&mut m).push(2);
    assert_that!(fields::REPEATED_INT32_EXTENSION.get(&m).len(), eq(2));
    fields::REPEATED_INT32_EXTENSION.clear(&mut m);
    fields::OPTIONAL_NESTED_MESSAGE_EXTENSION.clear(&mut m);
    fields::OPTIONAL_INT32_EXTENSION.clear(&mut m);
    assert_that!(m.serialize().unwrap().is_empty(), eq(true));
}

/// Application code can be generic over the extension.
fn copy<E, T>(id: &ExtensionId<E, T>, from: &E, to: &mut E)
where
    E: Message + protobuf::rt::Extendable,
    T: Singular,
{
    id.set(to, id.get(from));
}

#[gtest]
fn identifiers_are_generic() {
    let mut from = Host::new();
    local::LABEL.set(&mut from, "x");
    let mut to = Host::new();
    copy(&local::LABEL, &from, &mut to);
    assert_that!(local::LABEL.get(&to), eq("x"));
}
