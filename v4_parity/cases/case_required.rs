//! Parsing checks required fields. Serializing doesn't.
use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::*;
use unittest_rust_proto::TestRequired;

#[gtest]
fn missing_required_fields() {
    let mut m = TestRequired::new();
    assert_that!(TestRequired::parse(&[]).is_err(), eq(true));
    assert_that!(TestRequired::parse_dont_enforce_required(&[]).is_ok(), eq(true));
    m.set_a(1);
    assert_that!(m.serialize().unwrap(), eq(&vec![8, 1]));
    assert_that!(m.as_view().serialize().unwrap(), eq(&vec![8, 1]));
    assert_that!(m.clear_and_parse(&[]).is_err(), eq(true));
}
