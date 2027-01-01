//! Closed and open enums in every kind of field.

use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;
use crate::target::canonical;
use parity_rust_proto::*;

#[gtest]
fn closed_enums_work_in_every_field_kind() {
    let mut m = Enums::new();
    m.set_one(Closed::Two);
    m.packed_mut().push(Closed::One);
    m.set_expanded([Closed::Neg, Closed::Two].into_iter());
    m.by_id_mut().insert(7, Closed::One);
    m.set_picked(Closed::Neg);
    m.open_mut().push(Open::from(99));
    m.open_by_name_mut().insert("k", Open::One);

    let bytes = m.serialize().unwrap();
    let back = Enums::parse(&bytes).unwrap();
    assert_that!(back.one(), eq(Closed::Two));
    assert_that!(back.packed().iter().collect::<Vec<_>>(), elements_are![eq(&Closed::One)]);
    assert_that!(back.expanded().len(), eq(2));
    assert_that!(back.expanded().get(0), some(eq(Closed::Neg)));
    assert_that!(back.by_id().get(7), some(eq(Closed::One)));
    assert_that!(back.picked(), eq(Closed::Neg));
    assert_that!(i32::from(back.open().get(0).unwrap()), eq(99));
    assert_that!(back.open_by_name().get("k"), some(eq(Open::One)));
}

/// Parse `bytes`, which hold an unnamed closed value, and check it survives
/// serialization without reaching the field.
fn keeps_unnamed(bytes: &[u8]) -> Enums {
    let m = Enums::parse(bytes).unwrap();
    let again = Enums::parse(&m.serialize().unwrap()).unwrap();
    assert_that!(again.serialize().unwrap().len(), eq(m.serialize().unwrap().len()));
    assert!(!m.serialize().unwrap().is_empty());
    m
}

#[gtest]
fn unnamed_closed_values_become_unknown_fields() {
    let m = keeps_unnamed(&[0x08, 0x2a]);
    assert_that!(m.has_one(), eq(false));

    // Packed 1, 42, 2.
    let m = keeps_unnamed(&[0x12, 0x03, 0x01, 0x2a, 0x02]);
    assert_that!(m.packed().len(), eq(2));
    assert_that!(m.packed().get(1), some(eq(Closed::Two)));
    assert_that!(canonical(&m).len(), eq(6));

    // Expanded 42, 1.
    let m = keeps_unnamed(&[0x18, 0x2a, 0x18, 0x01]);
    assert_that!(m.expanded().len(), eq(1));

    // A packed run for the expanded field.
    let m = keeps_unnamed(&[0x1a, 0x02, 0x2a, 0x01]);
    assert_that!(m.expanded().len(), eq(1));

    // {7: 42} in the map.
    let m = keeps_unnamed(&[0x22, 0x04, 0x08, 0x07, 0x10, 0x2a]);
    assert_that!(m.by_id().len(), eq(0));
    assert_that!(m.serialize().unwrap(), eq(&vec![0x22, 0x04, 0x08, 0x07, 0x10, 0x2a]));

    // The unnamed value does not select the oneof member.
    let m = keeps_unnamed(&[0x32, 0x01, b'a', 0x28, 0x2a]);
    assert_that!(m.choice_case(), eq(parity_rust_proto::enums::ChoiceCase::Text));
}

#[gtest]
fn unnamed_repeated_values_move_out_of_the_field_unchanged() {
    // Packed -5, 1. The field keeps 1, and -5 follows as an unknown field.
    let negative = [0xfb, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1];
    let bytes = [&[0x12, 11][..], &negative, &[1]].concat();
    let m = Enums::parse(&bytes).unwrap();
    assert_that!(m.packed().iter().collect::<Vec<_>>(), elements_are![eq(&Closed::One)]);
    let expected = [&[0x12, 1, 1, 0x10][..], &negative].concat();
    assert_that!(canonical(&m), eq(&expected));
}
