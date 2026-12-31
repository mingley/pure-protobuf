//! `proto!` syntax and merge order that Google's suite leaves out.
#![allow(unused_parens, unused_braces)]

use googletest::prelude::*;
use protobuf::prelude::*;
use protobuf::proto;
use unittest_rust_proto::test_all_types::{self, NestedMessage};
use unittest_rust_proto::{NestedTestAllTypes, TestAllTypes};
use map_unittest_rust_proto::{TestMap, TestMapWithMessages};

type Alias = TestAllTypes;

#[gtest]
fn message_types_can_be_paths() {
    let msg = proto!(crate::protos::unittest_rust_proto::TestAllTypes {
        optional_nested_message: test_all_types::NestedMessage { bb: 1 },
        repeated_nested_message: [
            test_all_types::NestedMessage { bb: 2 },
            crate::protos::unittest_rust_proto::test_all_types::NestedMessage { bb: 3 },
            __ { bb: 4 },
        ],
    });
    assert_that!(msg.optional_nested_message().bb(), eq(1));
    let numbers: Vec<i32> = msg.repeated_nested_message().iter().map(|m| m.bb()).collect();
    assert_that!(numbers, eq(&vec![2, 3, 4]));

    let map = proto!(TestMapWithMessages {
        map_int32_all_types: [
            (1, unittest_rust_proto::TestAllTypes { optional_int32: 5 }),
            (2, __ { optional_int32: 6 }),
        ],
    });
    assert_that!(map.map_int32_all_types().get(1).unwrap().optional_int32(), eq(5));
    assert_that!(map.map_int32_all_types().get(2).unwrap().optional_int32(), eq(6));
    assert_that!(proto!(Alias { optional_int32: 1 }).optional_int32(), eq(1));
    assert_that!(proto!(Alias {}).has_optional_int32(), eq(false));
}

#[gtest]
fn fields_apply_on_top_of_the_base() {
    let base = proto!(TestAllTypes {
        optional_int32: 1,
        optional_int64: 2,
        optional_nested_message: NestedMessage { bb: 3 },
        repeated_int32: [1, 2, 3],
        repeated_nested_message: [NestedMessage { bb: 1 }],
    });
    let msg = proto!(TestAllTypes {
        optional_int64: 20,
        repeated_int32: [9],
        ..base.as_view()
    });
    assert_that!(msg.optional_int32(), eq(1));
    assert_that!(msg.optional_int64(), eq(20));
    // A list replaces the merged one.
    assert_that!(msg.repeated_int32().iter().collect::<Vec<_>>(), eq(&vec![9]));
    assert_that!(msg.repeated_nested_message().len(), eq(1));

    let base = proto!(NestedTestAllTypes {
        child: NestedTestAllTypes {
            payload: TestAllTypes { optional_int32: 1, optional_int64: 2 },
        },
    });
    // A nested message edits the merged one, with or without its type.
    let msg = proto!(NestedTestAllTypes {
        child: NestedTestAllTypes { payload: __ { optional_int64: 5 } },
        ..base.as_view()
    });
    assert_that!(msg.child().payload().optional_int32(), eq(1));
    assert_that!(msg.child().payload().optional_int64(), eq(5));
}

#[gtest]
fn nested_messages_have_their_own_base() {
    let inner = proto!(TestAllTypes { optional_int32: 7 });
    let msg = proto!(NestedTestAllTypes {
        payload: TestAllTypes { optional_int64: 8, ..inner.as_view() },
    });
    assert_that!(msg.payload().optional_int32(), eq(7));
    assert_that!(msg.payload().optional_int64(), eq(8));
}

fn five() -> i32 {
    5
}

#[gtest]
fn values_are_any_expression() {
    let owned = String::from("b");
    let numbers = [1_i64, 2];
    let msg = proto!(TestAllTypes {
        optional_int32: unsafe { std::hint::black_box(five()) },
        optional_int64: match numbers.len() { 2 => 4, _ => 0 },
        optional_uint32: loop { break 6; },
        optional_uint64: const { 3 + 4 },
        optional_string: format!("{owned}c"),
        optional_nested_message: NestedMessage::new(),
        repeated_int32: 0..5,
        repeated_int64: numbers.iter().map(|n| n * 2),
        repeated_string: ["a", owned.as_str(), format!("{owned}d").as_str()],
        repeated_sint32: [-1, five(), 2 * 3,],
        repeated_nested_message: [proto!(NestedMessage { bb: 1 }), NestedMessage::new()],
    });
    assert_that!(msg.optional_int32(), eq(5));
    assert_that!(msg.optional_int64(), eq(4));
    assert_that!(msg.optional_uint32(), eq(6));
    assert_that!(msg.optional_uint64(), eq(7));
    assert_that!(msg.optional_string(), eq("bc"));
    assert_that!(msg.has_optional_nested_message(), eq(true));
    assert_that!(msg.repeated_int32().len(), eq(5));
    assert_that!(msg.repeated_int64().get(1), some(eq(4)));
    assert_that!(msg.repeated_string().get(2).unwrap(), eq("bd"));
    assert_that!(msg.repeated_sint32().iter().collect::<Vec<_>>(), eq(&vec![-1, 5, 6]));
    assert_that!(msg.repeated_nested_message().get(0).unwrap().bb(), eq(1));
}

#[gtest]
fn maps_take_expressions_and_long_lists_compile() {
    let key = 4;
    let msg = proto!(TestMap {
        map_int32_int32: [(1, 2), (key, key + 1), (-3, 9)],
        map_string_string: [("a", "b")],
    });
    assert_that!(msg.map_int32_int32().len(), eq(3));
    assert_that!(msg.map_int32_int32().get(4), some(eq(5)));
    let msg = proto!(TestAllTypes {
        repeated_int32: [
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
    });
    assert_that!(msg.repeated_int32().len(), eq(160));
}
