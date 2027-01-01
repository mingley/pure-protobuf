//! Tiny messages, which are not built until someone looks at them.
use super::*;
use crate::kernel::node::{self, Slot};
use crate::kernel::owned::pad;
use crate::kernel::parse::TINY;
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use std::ptr;
use std::sync::Barrier;

const TEXT: u32 = 1;
const CHILD: u32 = 2;
const NEEDED: u32 = 3;

fn tables() -> TableSet {
    let text = || FieldSpec::new(TEXT, Type::Bytes, Label::Optional);
    let fields = vec![
        text(),
        FieldSpec::new(CHILD, Type::Message(0), Label::Optional),
    ];
    let needed = FieldSpec::new(NEEDED, Type::Bytes, Label::Required);
    let strict = vec![text(), needed];
    TableSet::new(&[MessageSpec { fields }, MessageSpec { fields: strict }]).unwrap()
}
/// `len` bytes of input, in an allocation of their own so that Miri sees reads
/// past the end. Fields 1 or 15, the latter unknown.
fn wire(len: usize, number: u8) -> Box<[u8]> {
    let mut wire: Vec<u8> = (0..len as u8).map(|i| b'a' + i).collect();
    if len >= 2 {
        wire[0] = number << 3 | 2;
        wire[1] = len as u8 - 2;
    }
    wire.into()
}
fn parse(t: &'static Table, wire: &[u8]) -> Message {
    Message::parse(t, wire, Options::default()).unwrap()
}
fn text(m: &Message) -> Vec<u8> {
    let slot = Slot::of(m.table(), m.table().find(TEXT).unwrap());
    // SAFETY: the message is live, and the field has bytes.
    unsafe { node::bytes(m.root(), slot, &[]).to_vec() }
}
fn set_text(m: &mut Message, text: &[u8]) {
    let slot = Slot::of(m.table(), m.table().find(TEXT).unwrap());
    let (h, m) = m.edit();
    // SAFETY: the message is unique, and the field has bytes.
    unsafe { node::set_bytes(h, m, slot, text) }
}

#[test]
fn pad_keeps_every_byte() {
    for len in 0..=TINY {
        let wire: Box<[u8]> = (0..len as u8).map(|i| 0xf0 ^ i).collect();
        let mut want = [0; TINY];
        want[..len].copy_from_slice(&wire);
        assert_eq!(pad(&wire), want);
    }
}

#[test]
fn a_tiny_message_is_built_when_someone_looks() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    for number in [1, 15] {
        for len in (0..=TINY + 2).filter(|&len| len != 1) {
            // Otherwise this type counts as one that is read.
            t.hints.set_read(0);
            let wire = wire(len, number);
            let message = parse(t, &wire);
            let clone = message.clone();
            for m in [&message, &clone] {
                assert_eq!(m.encode().unwrap(), *wire);
                assert_eq!(m.input(), Some(&*wire));
                assert_eq!(m.held() == 0, len <= TINY, "{len}");
            }
            let kept = message.input().unwrap();
            let want = if number == 1 { wire.get(2..) } else { None };
            assert_eq!(text(&message), want.unwrap_or(&[]));
            assert!(message.held() > 0);
            // A borrow from before is still good, and the other one is as it was.
            assert_eq!(kept, &*wire);
            assert_eq!(clone.held() == 0, len <= TINY);
            assert_eq!(message.deep_clone().encode().unwrap(), *wire);
            let mut changed = clone.clone();
            set_text(&mut changed, b"new");
            assert_eq!(text(&changed), b"new");
            drop(message);
            assert_eq!(text(&clone), want.unwrap_or(&[]));
            assert_eq!(clone.encode().unwrap(), *wire);
        }
    }
}

#[test]
fn other_tiny_input_is_built_or_fails_at_once() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let (t, strict) = unsafe { (set.get(0), set.get(1)) };
    // A field twice, which an encoder writes once.
    let twice = parse(t, &[0x0a, 1, b'a', 0x0a, 1, b'b']);
    assert!(twice.held() > 0);
    assert_eq!(twice.encode().unwrap(), [0x0a, 1, b'b']);
    for wire in [&[0x0a][..], &[0x0a, 5, 1], &[0x12, 2, 0x0a, 1], &[0]] {
        let result = Message::parse(t, wire, Options::default());
        assert!(matches!(result, Err(Failure::Malformed)), "{wire:?}");
    }
    let lacks = [0x0a, 1, b'a'];
    let result = Message::parse(strict, &lacks, Options::default());
    assert!(matches!(result, Err(Failure::Incomplete)));
    let partial = Options {
        partial: true,
        ..Options::default()
    };
    let message = Message::parse(strict, &lacks, partial).unwrap();
    assert_eq!(text(&message), b"a");
    // What a caller asks for decides too, and sees the whole message.
    for (len, ok) in [(5, true), (5, false), (40, true), (40, false)] {
        let wire = wire(len, 1);
        let also = |m: *const node::Node| {
            let slot = Slot::of(t, t.find(TEXT).unwrap());
            // SAFETY: the parser passes a live message.
            assert_eq!(unsafe { node::bytes(m, slot, &[]) }, &wire[2..]);
            ok
        };
        let result = Message::parse_if(t, &wire, Options::default(), also);
        assert_eq!(result.is_ok(), ok);
    }
}

#[test]
fn a_budget_counts_tiny_messages() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let small = Options {
        budget: Some(8),
        ..Options::default()
    };
    assert!(Message::parse(t, &wire(5, 1), small).is_err());
}

#[test]
fn threads_can_look_first_at_the_same_time() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    for round in 0..if cfg!(miri) { 20 } else { 2000 } {
        t.hints.set_read(round as u16 % 9);
        let wire = wire(2 + round % 15, 1);
        let message = parse(t, &wire);
        let start = Barrier::new(4);
        let roots: Vec<usize> = std::thread::scope(|scope| {
            let look = |i: usize| {
                let (message, start, wire) = (&message, &start, &wire);
                move || {
                    start.wait();
                    if i == 3 {
                        // Copies and writes meanwhile.
                        let mut clone = message.clone();
                        assert_eq!(clone.encode().unwrap(), **wire);
                        set_text(&mut clone, b"other");
                    } else if i == 2 {
                        let clone = message.clone();
                        assert_eq!(message.input(), Some(&**wire));
                        assert_eq!(text(&clone), wire[2..]);
                    }
                    assert_eq!(text(message), wire[2..]);
                    message.root().addr()
                }
            };
            let threads: Vec<_> = (0..4).map(|i| scope.spawn(look(i))).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(roots.iter().all(|&root| root == message.root().addr()));
    }
}

#[test]
fn types_that_are_read_are_built_at_once() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let wire = wire(9, 1);
    let built = || parse(t, &wire).held() > 0;
    let share = |n: usize| (0..n).filter(|_| built()).count();
    assert_eq!(share(100), 0);
    for _ in 0..200 {
        text(&parse(t, &wire));
    }
    // This also counts as not reading them, which takes a while to matter.
    assert!(share(500) > 450);
    share(10_000);
    assert_eq!(share(100), 0);
}

#[test]
fn clones_do_not_hide_that_nobody_reads() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    t.hints.set_read(8);
    for _ in 0..20_000 {
        let message = parse(t, &wire(9, 1));
        assert_eq!(message.clone().encode().unwrap(), *wire(9, 1));
    }
    assert!(!t.hints.is_read());
}

#[test]
fn input_that_is_built_anyway_is_not_checked_first() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    for _ in 0..200 {
        parse(t, &[0x0a, 1, b'a', 0x0a, 1, b'b']);
    }
    assert!(t.hints.is_read());
}

#[test]
fn a_new_thread_follows_the_hint() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    t.hints.set_read(8);
    let built = || parse(t, &wire(9, 1)).held() > 0;
    std::thread::scope(|s| assert!(s.spawn(built).join().unwrap()));
}

#[test]
fn a_kept_message_is_built_once_for_many_clones() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let message = parse(t, &wire(9, 1));
    for _ in 0..1000 {
        // Others of its type that nobody reads.
        (0..4).for_each(|_| drop(parse(t, &wire(5, 1))));
        text(&message.clone());
    }
    assert!(message.held() > 0);
}

#[test]
fn clones_share_what_is_read() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let message = parse(t, &wire(9, 1));
    t.hints.set_read(8);
    (0..100).for_each(|_| drop(message.clone()));
    let clone = message.clone();
    assert!(ptr::eq(message.root(), clone.root()));
}

#[test]
fn a_tiny_message_can_become_a_child() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let child = parse(t, &wire(6, 1));
    let mut parent = parse(t, &wire(4, 1));
    assert!(child.held() == 0 && parent.held() == 0);
    let slot = Slot::of(t, t.find(CHILD).unwrap());
    let (h, m) = parent.edit();
    // SAFETY: the parent is unique, and the field has this type.
    unsafe { node::set_child(h, m, slot, child.give(h), t) };
    let want = [&*wire(4, 1), &[0x12, 6], &*wire(6, 1)].concat();
    assert_eq!(parent.encode().unwrap(), want);
}
