//! Port the v36.2 shared repeated-message tests to the checked-in protoc
//! 36.2 bindings. The nested integer here is called `a` instead of `bb`.

#[allow(nonstandard_style, unused, clippy::all)]
#[path = "../../../bench/src/peer_gen/gpb36_tat/generated.rs"]
mod generated;
use generated::{test_all_types_proto3::NestedMessage, TestAllTypesProto3};
use protobuf::{Parse, Repeated, Serialize};

fn message() -> TestAllTypesProto3 {
    let mut msg = TestAllTypesProto3::new();
    for value in 0..3 {
        let mut child = NestedMessage::new();
        child.set_a(value);
        msg.repeated_nested_message_mut().push(child);
    }
    msg
}

fn assert_children(msg: &TestAllTypesProto3, expected: &[i32]) {
    let bytes = msg.serialize().unwrap();
    let parsed = TestAllTypesProto3::parse(&bytes).unwrap();
    for parent in [msg, &parsed] {
        let children = parent.repeated_nested_message();
        assert_eq!(children.len(), expected.len());
        for (i, &value) in expected.iter().enumerate() {
            assert_eq!(children.get(i).unwrap().a(), value);
        }
    }
}

#[test]
fn forward_updates_each_child_once() {
    let mut msg = message();
    let mut iter = msg.repeated_nested_message_mut().iter_mut();
    assert_eq!(iter.len(), 3);
    while let Some(mut child) = iter.next() {
        let value = child.a();
        child.set_a(value + 10);
    }
    assert_eq!(iter.len(), 0);
    assert!(iter.next_back().is_none());
    assert_children(&msg, &[10, 11, 12]);
}

#[test]
fn reverse_keeps_an_empty_child_on_the_wire() {
    let mut msg = message();
    let mut iter = msg.repeated_nested_message_mut().iter_mut();
    for value in [200, 100, 0] {
        iter.next_back().unwrap().set_a(value);
    }
    assert_eq!(iter.len(), 0);
    assert!(iter.next_back().is_none());
    assert!(iter.next().is_none());
    assert_children(&msg, &[0, 100, 200]);
    // Repeated field 48. The zero-valued first child has length zero.
    assert_eq!(
        msg.serialize().unwrap(),
        b"\x82\x03\x00\x82\x03\x02\x08\x64\x82\x03\x03\x08\xc8\x01"
    );
}

#[test]
fn mixed_directions_share_one_remaining_range() {
    let mut msg = TestAllTypesProto3::parse(&message().serialize().unwrap()).unwrap();
    let mut iter = msg.repeated_nested_message_mut().iter_mut();
    iter.next_back().unwrap().set_a(4);
    assert_eq!(iter.len(), 2);
    iter.next().unwrap().set_a(5);
    assert_eq!(iter.len(), 1);
    iter.next_back().unwrap().set_a(6);
    assert_eq!(iter.len(), 0);
    assert!(iter.next().is_none());
    assert!(iter.next_back().is_none());
    assert_children(&msg, &[5, 6, 4]);
}

#[test]
fn empty_and_singleton_allow_indexed_edits_after_iteration() {
    let mut msg = TestAllTypesProto3::new();
    let mut iter = msg.repeated_nested_message_mut().iter_mut();
    assert_eq!(iter.len(), 0);
    assert!(iter.next().is_none());
    assert!(iter.next_back().is_none());
    msg.repeated_nested_message_mut().push_default().set_a(7);
    let mut iter = msg.repeated_nested_message_mut().iter_mut();
    assert_eq!(iter.len(), 1);
    iter.next().unwrap().set_a(8);
    assert!(iter.next_back().is_none());
    assert_children(&msg, &[8]);
    msg.repeated_nested_message_mut()
        .get_mut(0)
        .unwrap()
        .set_a(9);
    assert_children(&msg, &[9]);
}

#[test]
fn owned_repeated_can_be_reborrowed_after_an_early_exit() {
    let mut children = Repeated::<NestedMessage>::new();
    let mut field = protobuf::AsMut::as_mut(&mut children);
    field.push_default().set_a(1);
    field.push_default().set_a(2);
    let mut iter = protobuf::AsMut::as_mut(&mut field).iter_mut();
    iter.next_back().unwrap().set_a(3);
    assert_eq!(iter.len(), 1);
    field.push_default().set_a(4);
    assert_eq!(field.get(0).unwrap().a(), 1);
    assert_eq!(field.get(1).unwrap().a(), 3);
    assert_eq!(field.get(2).unwrap().a(), 4);
}
