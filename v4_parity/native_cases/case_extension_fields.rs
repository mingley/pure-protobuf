//! Extensions of messages in the same build are checked and converted like
//! ordinary fields.

use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;

use crate::protos::parity_extensions_rust_proto as local;
use local::{Closed, Host, Needy, part};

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
        eq(&vec![0x9a, 0x0d, 2, 1, 2, 0xf0, 0x0d, 9, 0xf0, 0x0d, 2, 0xf0, 0x0d, 3, 0xf0, 0x0d, 4])
    );
}

#[gtest]
fn unnamed_closed_values_stay_unknown() {
    // Closed enum 120 = 6 then 77, and repeated 220 = [5, 78].
    let wire = [0xc0, 0x07, 6, 0xc0, 0x07, 77, 0xe2, 0x0d, 2, 5, 78];
    let mut m = Host::parse(&wire).unwrap();
    assert_that!(local::CLOSED.get(&m), eq(Closed::Second));
    assert_that!(local::CLOSEDS.get(&m).iter().collect::<Vec<_>>(), eq(&vec![Closed::First]));
    local::CLOSED.set(&mut m, Closed::First);
    let bytes = m.serialize().unwrap();
    assert_that!(bytes.windows(3).any(|w| w == [0xc0, 0x07, 77]), eq(true));
    assert_that!(bytes.windows(3).any(|w| w == [0xe0, 0x0d, 78]), eq(true));
}

#[gtest]
fn malformed_payloads_are_rejected() {
    // Invalid UTF-8 in a checked string, and a message cut short.
    assert_that!(Host::parse(&[0xb2, 0x07, 1, 0xff]).is_err(), eq(true));
    let cut_short = Host::parse(&[0xa2, 0x06, 2, 8, 0x80]);
    assert_that!(cut_short.is_err(), eq(true));
    // Unchecked strings take any bytes. A wrong wire type is unknown.
    let m = Host::parse(&[0xba, 0x07, 1, 0xff, 0xb0, 0x07, 1]).unwrap();
    assert_that!(local::LOOSE.get(&m).as_bytes(), eq(b"\xff".as_slice()));
    assert_that!(local::LABEL.has(&m), eq(false));
}

#[gtest]
fn required_fields_inside_extensions_are_checked() {
    let mut m = Host::new();
    local::NEEDY.set(&mut m, Needy::new());
    assert_that!(Host::parse(&m.serialize().unwrap()).is_err(), eq(true));
    // Field 302 holds an empty message.
    assert_that!(Host::parse(&[0xf2, 0x12, 0]).is_err(), eq(true));
    local::NEEDY.get_mut(&mut m).set_id(1);
    let m = Host::parse(&m.serialize().unwrap()).unwrap();
    assert_that!(local::NEEDY.get(&m).id(), eq(1));
}

#[gtest]
fn json_and_text_name_extensions() {
    let mut m = Host::new();
    m.set_id(1);
    local::LABEL.set(&mut m, "x");
    local::ZIGS.set(&mut m, [1, -1]);
    part::PART.get_mut(&mut m).set_number(2);
    local::NESTED_PART.get_mut(part::PART.get_mut(&mut m)).set_number(3);
    local::CLOSED.set(&mut m, Closed::First);

    let json = m.to_json().unwrap();
    for part in [
        r#""[parity.ext.label]":"x""#,
        r#""[parity.ext.zigs]":[1,-1]"#,
        r#""[parity.ext.nested_part]":{"number":3}"#,
        r#""[parity.ext.closed]":"FIRST""#,
    ] {
        assert_that!(json, contains_substring(part));
    }
    assert_that!(json.contains("__extension"), eq(false));
    assert_that!(Host::from_json(&json).unwrap() == m, eq(true));

    let text = m.to_text().unwrap();
    assert_that!(text, contains_substring("[parity.ext.label]: \"x\""));
    assert_that!(text, contains_substring("[parity.ext.Part.part] {"));
    assert_that!(text.contains("__extension"), eq(false));
    assert_that!(Host::from_text(&text).unwrap() == m, eq(true));
}

#[gtest]
fn json_and_text_name_extensions_of_small_messages() {
    let mut m = local::Small::new();
    m.set_id(1);
    local::SMALL_COUNT.set(&mut m, 2);
    local::SMALL_LABEL.set(&mut m, "x");
    local::SMALL_STEPS.set(&mut m, [1, -1]);
    let json = m.to_json().unwrap();
    assert_that!(json, contains_substring(r#""[parity.ext.small_count]":2"#));
    assert_that!(json, contains_substring(r#""[parity.ext.small_label]":"x""#));
    assert_that!(local::Small::from_json(&json).unwrap() == m, eq(true));
    assert_that!(local::Small::from_json(r#"{"smallCount":2}"#).is_err(), eq(true));
    let text = m.to_text().unwrap();
    assert_that!(text, contains_substring("[parity.ext.small_count]: 2"));
    assert_that!(text, contains_substring("[parity.ext.small_label]: \"x\""));
    assert_that!(local::Small::from_text(&text).unwrap() == m, eq(true));
}
