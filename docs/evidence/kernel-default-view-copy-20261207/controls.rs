#[test]
fn to_owned_on_chained_absent_getters_accepts_fields_and_remains_independent() {
    let root = tree::Node::new();
    let mut first = root.child().child().to_owned();
    let mut other = root.child().to_owned();
    first.set_n(42);
    first.set_text("yes");
    other.set_n(7);
    assert_eq!(first.serialize().unwrap(), b"\x08\x2a\x1a\x03yes");
    assert_eq!(other.serialize().unwrap(), b"\x08\x07");
    assert!(!root.has_child());
}

#[test]
fn copied_defaults_in_map_and_repeated_fields_are_independently_mutable() {
    let template = tree::Node::new();
    let mut messages = View::<tree::Mixed>::default().to_owned();
    messages.nodes_mut().push(template.child());
    assert!(messages.values_mut().insert(3, template.child()));
    messages.nodes_mut().get_mut(0).unwrap().set_n(7);
    messages.values_mut().get_mut(3).unwrap().set_n(11);
    assert_eq!(messages.nodes().get(0).unwrap().n(), 7);
    assert_eq!(messages.values().get(3).unwrap().n(), 11);
    let decoded = tree::Mixed::parse(&messages.serialize().unwrap()).unwrap();
    assert_eq!(decoded.nodes().get(0).unwrap().n(), 7);
    assert_eq!(decoded.values().get(3).unwrap().n(), 11);
}

#[test]
fn typed_child_in_a_oneof_can_replace_the_other_case_after_copying_a_default() {
    let source = tree::FreeChoice::new();
    let mut choice = source.child().to_owned();
    choice.set_replacement(1);
    assert!(choice.has_replacement());
    choice.set_node(source.node());
    assert!(!choice.has_replacement());
    assert!(choice.has_node());
    choice.node_mut().set_n(13);
    let decoded = tree::FreeChoice::parse(&choice.serialize().unwrap()).unwrap();
    assert!(decoded.has_node());
    assert_eq!(decoded.node().n(), 13);
    assert!(!source.has_node());
}

#[test]
fn ordinary_copy_of_populated_and_allocated_empty_children_remains_writable() {
    let mut old = tree::Node::parse(b"\x08\x0c\x12\x02\x08\x04\x38\x07").unwrap();
    let mut copy = tree::Node::new();
    copy.copy_from(old.as_view());
    old.child_mut().set_n(2);
    drop(old);
    assert_eq!(
        copy.serialize().unwrap(),
        b"\x08\x0c\x12\x02\x08\x04\x38\x07"
    );
    let mut parent = tree::Node::new();
    parent.child_mut();
    assert!(parent.has_child());
    copy.copy_from(parent.child());
    copy.set_n(3);
    assert_eq!(copy.serialize().unwrap(), b"\x08\x03");
}

#[test]
fn zero_field_typed_messages_copy_unknown_fields_and_clear_old_ones() {
    let mut target = codec::Empty::parse(b"\x58\x11").unwrap();
    let other = codec::Empty::parse(b"\x38\x07").unwrap();
    target.copy_from(other.as_view());
    assert_eq!(target.serialize().unwrap(), b"\x38\x07");
    target.copy_from(View::<codec::Empty>::default());
    assert!(target.serialize().unwrap().is_empty());
}

#[cfg(pbrs_self_copy)]
#[test]
fn raw_pbrs_self_copy_preserves_typed_and_unknown_fields() {
    use protobuf::__internal::Private;
    use protobuf::runtime::{UpbGetArena, UpbGetMessagePtrMut};
    let mut value = rust_out_person::Person::parse(b"\x12\x01x\x98\x06\x07").unwrap();
    let pointer = value.get_ptr_mut(Private);
    // The owned message and its own arena are live for the complete operation.
    assert!(unsafe { pointer.deep_copy(pointer, value.get_arena(Private)) });
    assert_eq!(value.serialize().unwrap(), b"\x12\x01x\x98\x06\x07");
}
