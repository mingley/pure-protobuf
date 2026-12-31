//! A message named `From`, which Google's generated code can't compile.
use crate::protos::parity::trait_names::{From, Uses};
use googletest::prelude::*;
use protobuf::proto;

#[gtest]
fn a_message_can_be_named_from() {
    let msg = proto!(Uses { from: From { id: 1 }, by_name: [("a", From { id: 2 })] });
    assert_that!(msg.from().id(), eq(1));
    assert_that!(msg.by_name().get("a").unwrap().id(), eq(2));
}
