use pbrs::rt::LazyMsg;
use pbrs::{Parse, Serialize};

#[allow(nonstandard_style, dead_code, unused)]
mod previous {
    include!("legacy.rs");
}

#[allow(nonstandard_style, dead_code, unused)]
mod current {
    include!("current.rs");
}

#[test]
fn new_and_frozen_recursive_bindings_agree() {
    let wire = [8, 1, 18, 2, 8, 7];
    let mut old = previous::Node::parse(&wire).unwrap();
    let mut new = current::Node::parse(&wire).unwrap();
    let mut a = previous::Node::new();
    let mut b = current::Node::new();
    a.set_n(19);
    b.set_n(19);
    old.set_child(a);
    new.set_child(b);
    assert_eq!(old.serialize().unwrap(), new.serialize().unwrap());
    assert_eq!(old.child().n(), 19);
    assert_eq!(new.child().n(), 19);
}

#[test]
fn replace_and_clear_own_a_new_child_and_release_old_wire() {
    let bytes = pbrs::rt::Bytes::copy_from_slice(&[8, 1, 18, 2, 8, 7]);
    for touch in [false, true] {
        let mut msg = current::Node::parse_bytes(bytes.clone()).unwrap();
        let clone = msg.clone();
        if touch {
            assert_eq!(msg.child().n(), 7);
        }
        assert_eq!(msg.serialize().unwrap(), bytes);
        let mut value = current::Node::new();
        value.set_n(129);
        msg.set_child(value);
        assert_eq!(msg.serialize().unwrap(), [8, 1, 18, 3, 8, 129, 1]);
        let mut value = current::Node::new();
        value.set_n(0);
        msg.set_child(value);
        assert_eq!(msg.serialize().unwrap(), [8, 1, 18, 0]);
        assert_eq!(clone.serialize().unwrap(), bytes);
        msg.clear_child();
        assert!(!msg.has_child());
    }
}

#[test]
fn panicking_drop_installs_new_value_once() {
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    struct Counted<'a>(&'a Cell<usize>, bool);
    impl Drop for Counted<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
            assert!(!self.1, "previous child destructor");
        }
    }
    let old = Cell::new(0);
    let new = Cell::new(0);
    let mut child = LazyMsg::from_owned(Counted(&old, true));
    let result = catch_unwind(AssertUnwindSafe(|| child.set_owned(Counted(&new, false))));
    assert!(result.is_err());
    assert_eq!((old.get(), new.get()), (1, 0));
    child.clear();
    drop(child);
    assert_eq!((old.get(), new.get()), (1, 1));
}

mod allocator {
    #![allow(unused_imports)]
    include!("counter.rs");
    pub fn requests(action: impl FnOnce()) -> usize {
        measure(action).1
    }
}

#[test]
fn cold_owned_and_shared_replacement_reuses_the_slot() {
    let mut old = previous::Rpc::new();
    let mut new = current::Rpc::new();
    old.set_meta(previous::Meta::new());
    new.set_meta(current::Meta::new());
    assert_eq!(old.serialize().unwrap(), new.serialize().unwrap());
    // Meta is stored in Rpc's optional cold box. Replacing it must keep
    // that storage and retire any borrowed wire and prior parsed state.
    for touch in [false, true] {
        let bytes = pbrs::rt::Bytes::copy_from_slice(&[42, 2, 8, 7]);
        let mut m = current::Rpc::parse_bytes(bytes.clone()).unwrap();
        if touch {
            assert_eq!(m.meta().id(), 7);
        }
        assert_eq!(m.serialize().unwrap(), bytes);
        let mut meta = current::Meta::new();
        meta.set_id(129);
        assert_eq!(allocator::requests(|| m.set_meta(meta)), 0);
        assert_eq!(m.serialize().unwrap(), [42, 3, 8, 129, 1]);
        assert_eq!(allocator::requests(|| m.set_meta(current::Meta::new())), 0);
        assert_eq!(m.serialize().unwrap(), [42, 0]);
    }
    let mut a = previous::Meta::new();
    let mut b = current::Meta::new();
    a.set_id(123);
    b.set_id(123);
    assert_eq!(allocator::requests(|| old.set_meta(a)), 1);
    assert_eq!(allocator::requests(|| new.set_meta(b)), 0);
    assert_eq!(old.serialize().unwrap(), new.serialize().unwrap());
}
