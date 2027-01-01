//! Content that moves between messages, and buffers that a message keeps.
use super::*;
use crate::kernel::list;
use crate::kernel::node::{self, KEEP_FROM, Slot};
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use crate::kernel::take;

const TEXT: u32 = 1;
const CHILD: u32 = 2;
const NAMES: u32 = 3;

fn tables() -> TableSet {
    let fields = vec![
        FieldSpec::new(TEXT, Type::Bytes, Label::Optional),
        FieldSpec::new(CHILD, Type::Message(0), Label::Optional),
        FieldSpec::new(NAMES, Type::Bytes, Label::Repeated),
    ];
    TableSet::new(&[MessageSpec { fields }]).unwrap()
}
fn slot(t: &Table, number: u32) -> Slot {
    Slot::of(t, t.find(number).unwrap())
}
fn set_text(m: &mut Message, text: &[u8]) {
    let s = slot(m.table(), TEXT);
    let (h, m) = m.edit();
    // SAFETY: the message is unique, and the field has bytes.
    unsafe { node::set_bytes(h, m, s, text) }
}
/// A message with `size` bytes in each of its three fields.
fn sample(t: &'static Table, size: usize) -> Message {
    let mut child = Message::new(t);
    set_text(&mut child, &vec![b'c'; size]);
    let mut message = Message::new(t);
    set_text(&mut message, &vec![b't'; size]);
    let (h, m) = message.edit();
    // SAFETY: the message is unique, and the fields have these types.
    unsafe {
        node::set_child(h, m, slot(t, CHILD), child.give(h), t);
        list::push_string(h, node::list_mut(m, slot(t, NAMES)), &vec![b'n'; size]);
    }
    message
}
fn take(to: &mut Message, from: &mut Message) -> bool {
    let t = to.table();
    let ((h, m), (donor, from)) = (to.edit(), from.edit());
    // SAFETY: these are two unique messages of one type.
    unsafe { take::take(h, m, donor, from, t) }
}

#[test]
fn a_moved_message_and_its_source_change_apart() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    for size in [400, 3000, 40_000] {
        let wire = sample(t, size).encode().unwrap();
        let pinned = Message::parse_pinned(t, Bytes::from(wire.clone()), Options::default());
        let parsed = Message::parse(t, &wire, Options::default());
        for mut from in [sample(t, size), parsed.unwrap(), pinned.unwrap()] {
            let mut to = Message::new(t);
            assert!(take(&mut to, &mut from));
            assert_eq!(to.encode().unwrap(), wire);
            assert!(from.encode().unwrap().is_empty());
            // The source writes to memory of its own, and the target to what
            // it got, on two threads.
            let clone = to.clone();
            std::thread::scope(|scope| {
                scope.spawn(|| set_text(&mut from, b"source"));
                scope.spawn(|| {
                    drop(clone);
                    let (h, m) = to.edit();
                    // SAFETY: the message is unique.
                    unsafe {
                        let child = node::child_mut(h, m, slot(t, CHILD), t);
                        node::set_bytes(h, child, slot(t, TEXT), b"target");
                    }
                });
            });
            assert_eq!(from.encode().unwrap(), b"\x0a\x06source");
            drop(from);
            let mut want = Message::parse(t, &wire, Options::default()).unwrap();
            let (h, m) = want.edit();
            // SAFETY: the message is unique.
            unsafe {
                let child = node::child_mut(h, m, slot(t, CHILD), t);
                node::set_bytes(h, child, slot(t, TEXT), b"target");
            }
            assert_eq!(to.encode().unwrap(), want.encode().unwrap());
        }
    }
}

#[test]
fn small_shared_and_moved_messages_are_not_shared() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut to = Message::new(t);
    assert!(!take(&mut to, &mut sample(t, 10)));
    let mut first = Message::new(t);
    assert!(take(&mut first, &mut sample(t, 1000)));
    // Otherwise a long chain could be freed by recursion.
    assert!(!take(&mut to, &mut first));
    assert!(to.encode().unwrap().is_empty());
    assert_eq!(first.encode().unwrap(), sample(t, 1000).encode().unwrap());
}

#[test]
fn kept_buffers_can_be_written_and_are_freed() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut message = Message::new(t);
    let mut most = 0;
    for i in 0..if cfg!(miri) { 20 } else { 2000 } {
        let (h, m) = message.edit();
        // More space than the text needs, so that a later one fits.
        let mut text = Vec::with_capacity(KEEP_FROM + 100);
        text.resize(KEEP_FROM + i % 90, b'a');
        let kept = text.as_ptr();
        // SAFETY: the message is unique, and the fields have bytes.
        unsafe {
            node::clear(h, m, 0, t);
            node::set_buffer(h, m, slot(t, TEXT), text);
            if i == 0 {
                assert_eq!(node::bytes(m, slot(t, TEXT), b"").as_ptr(), kept);
            }
            let again = vec![b'b'; KEEP_FROM + 95];
            node::set_buffer(h, m, slot(t, TEXT), again.clone());
            assert_eq!(node::bytes(m, slot(t, TEXT), b""), again);
            // Much unused space is not kept.
            let mut loose = Vec::with_capacity(20 * KEEP_FROM);
            loose.resize(2 * KEEP_FROM, b'c');
            node::set_buffer(h, m, slot(t, TEXT), loose);
        }
        most = most.max(message.held());
    }
    assert!(most < 80 * KEEP_FROM, "held {most}");
    let clone = message.clone();
    drop(message);
    assert_eq!(clone.encode().unwrap().len(), 2 * KEEP_FROM + 3);
}
