//! Changes, against a plain Rust model of the same message. The model encodes
//! itself in the one form that the kernel should give, so bytes are compared.
use super::*;
use crate::kernel::DEPTH;
use crate::kernel::block::Header;
use crate::kernel::copy;
use crate::kernel::list;
use crate::kernel::node::{self, Node, Slot};
use crate::kernel::parse::Source;
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const NUM: u32 = 1;
const TEXT: u32 = 2;
const CHILD: u32 = 3;
const NUMS: u32 = 4;
const NAMES: u32 = 5;
const KIDS: u32 = 6;
const ONE_NUM: u32 = 7;
const ONE_TEXT: u32 = 8;
const ONE_CHILD: u32 = 9;
/// Field number 90 has index 79, so its presence is in a word after the node.
const FAR: u32 = 90;
const FAR_TEXT: u32 = 91;

#[derive(Clone, Default, Debug, PartialEq)]
enum One {
    #[default]
    None,
    Num(i32),
    Text(Vec<u8>),
    Child(Box<Model>),
}
#[derive(Clone, Default, Debug, PartialEq)]
struct Model {
    num: Option<i32>,
    text: Option<Vec<u8>>,
    child: Option<Box<Model>>,
    nums: Vec<u32>,
    names: Vec<Vec<u8>>,
    kids: Vec<Model>,
    one: One,
    far: One,
    unknown: Vec<u8>,
}

pub(super) fn tables() -> TableSet {
    let f = |number, ty| FieldSpec::new(number, ty, Label::Optional);
    let mut fields = vec![
        f(NUM, Type::Int32),
        f(TEXT, Type::String),
        f(CHILD, Type::Message(0)),
        FieldSpec::new(NUMS, Type::Uint32, Label::Packed),
        FieldSpec::new(NAMES, Type::Bytes, Label::Repeated),
        FieldSpec::new(KIDS, Type::Message(0), Label::Repeated),
        f(ONE_NUM, Type::Int32).oneof(0),
        f(ONE_TEXT, Type::Bytes).oneof(0),
        f(ONE_CHILD, Type::Message(0)).oneof(0),
        f(FAR, Type::Int32).oneof(1),
        f(FAR_TEXT, Type::Bytes).oneof(1),
    ];
    fields.extend((20..FAR).map(|number| f(number, Type::Double)));
    TableSet::new(&[MessageSpec { fields }]).unwrap()
}
fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 127 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}
fn block(out: &mut Vec<u8>, number: u32, body: &[u8]) {
    varint(out, u64::from(number << 3 | 2));
    varint(out, body.len() as u64);
    out.extend(body);
}
fn number(out: &mut Vec<u8>, number: u32, v: i32) {
    varint(out, u64::from(number << 3));
    varint(out, i64::from(v) as u64);
}
impl One {
    fn write(&self, out: &mut Vec<u8>, first: u32) {
        match self {
            One::None => {}
            One::Num(v) => number(out, first, *v),
            One::Text(v) => block(out, first + 1, v),
            One::Child(v) => block(out, first + 2, &v.wire()),
        }
    }
}
impl Model {
    /// How deep messages nest below this one.
    fn depth(&self) -> usize {
        let one = match &self.one {
            One::Child(v) => Some(&**v),
            _ => None,
        };
        let below = self
            .child
            .as_deref()
            .into_iter()
            .chain(&self.kids)
            .chain(one);
        below.map(|v| 1 + v.depth()).max().unwrap_or(0)
    }
    fn wire(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.num.iter().for_each(|&v| number(&mut out, NUM, v));
        self.text.iter().for_each(|v| block(&mut out, TEXT, v));
        let child = self.child.iter();
        child.for_each(|v| block(&mut out, CHILD, &v.wire()));
        if !self.nums.is_empty() {
            let mut body = Vec::new();
            self.nums.iter().for_each(|&v| varint(&mut body, v.into()));
            block(&mut out, NUMS, &body);
        }
        self.names.iter().for_each(|v| block(&mut out, NAMES, v));
        let kids = self.kids.iter();
        kids.for_each(|v| block(&mut out, KIDS, &v.wire()));
        self.one.write(&mut out, ONE_NUM);
        self.far.write(&mut out, FAR);
        out.extend(&self.unknown);
        out
    }
}

fn text(rng: &mut Rng) -> Vec<u8> {
    let len = rng.pick(&[0, 1, 7, 8, 9, 15, 16, 17, 31, 33, 100, 700]);
    let from = b'a' + rng.below(20) as u8;
    (0..len).map(|i| from + (i % 6) as u8).collect()
}
fn slot(t: &Table, number: u32) -> (Slot, usize) {
    let index = t.find(number).unwrap();
    (Slot::of(t, index), index)
}
/// The other member of a oneof goes away before a new one is set.
unsafe fn member(h: *mut Header, m: *mut Node, t: &'static Table, number: u32) -> Slot {
    let (s, index) = slot(t, number);
    unsafe { node::select(h, m, &t.fields[index], t) };
    s
}

/// One random change somewhere in the tree, in both.
unsafe fn change(
    rng: &mut Rng,
    h: *mut Header,
    m: *mut Node,
    t: &'static Table,
    model: &mut Model,
    spare: &mut Vec<(Message, Model)>,
) {
    let of = |number| slot(t, number).0;
    unsafe {
        node::touch(m);
        match rng.below(20) {
            0 => {
                let v = rng.next() as i32;
                node::set(m, of(NUM), v);
                model.num = Some(v);
            }
            1 | 2 => {
                let v = text(rng);
                node::set_bytes(h, m, of(TEXT), &v);
                model.text = Some(v);
            }
            3..=5 => {
                let c = node::child_mut(h, m, of(CHILD), t);
                let inner = model.child.get_or_insert_default();
                change(rng, h, c, t, inner, spare);
            }
            6 => {
                let list = node::list_mut(m, of(NUMS));
                for _ in 0..rng.below(40) {
                    let v = (rng.next() >> rng.below(64)) as u32;
                    node::push::<u32>(h, list).write(v);
                    model.nums.push(v);
                }
            }
            7 | 8 => {
                let list = node::list_mut(m, of(NAMES));
                let v = text(rng);
                if (*list).len > 0 && rng.one_in(2) {
                    let i = rng.below((*list).len as usize);
                    list::set_string(h, list, i, &v);
                    model.names[i] = v;
                } else {
                    list::push_string(h, list, &v);
                    model.names.push(v);
                }
            }
            9 | 10 => {
                let list = node::list_mut(m, of(KIDS));
                if (*list).len > 0 && rng.one_in(2) {
                    let i = rng.below((*list).len as usize);
                    let c = *(*list).ptr.cast::<*mut Node>().add(i);
                    change(rng, h, c, t, &mut model.kids[i], spare);
                } else {
                    let c = node::new_node(h, t);
                    node::push::<*mut Node>(h, list).write(c);
                    model.kids.push(Model::default());
                }
            }
            11 => {
                node::set(m, member(h, m, t, ONE_NUM), 5i32);
                model.one = One::Num(5);
            }
            12 => {
                let v = text(rng);
                node::set_bytes(h, m, member(h, m, t, ONE_TEXT), &v);
                model.one = One::Text(v);
            }
            13 => {
                let c = node::child_mut(h, m, member(h, m, t, ONE_CHILD), t);
                if !matches!(model.one, One::Child(_)) {
                    model.one = One::Child(Box::default());
                }
                if let One::Child(inner) = &mut model.one {
                    change(rng, h, c, t, inner, spare);
                }
            }
            14 => {
                node::set(m, member(h, m, t, FAR), -7i32);
                model.far = One::Num(-7);
            }
            15 => {
                let v = text(rng);
                node::set_bytes(h, m, member(h, m, t, FAR_TEXT), &v);
                model.far = One::Text(v);
            }
            16 => {
                let v = [0xa0, 6, rng.below(128) as u8];
                node::push_unknown(h, m, &v);
                model.unknown.extend(v);
            }
            17 => {
                node::clear_unknown(m);
                model.unknown.clear();
            }
            18 => {
                let number = rng.below(9) as u32 + 1;
                node::clear(h, m, slot(t, number).1, t);
                match number {
                    NUM => model.num = None,
                    TEXT => model.text = None,
                    CHILD => model.child = None,
                    NUMS => model.nums.clear(),
                    NAMES => model.names.clear(),
                    KIDS => model.kids.clear(),
                    ONE_NUM if !matches!(model.one, One::Num(_)) => {}
                    ONE_TEXT if !matches!(model.one, One::Text(_)) => {}
                    ONE_CHILD if !matches!(model.one, One::Child(_)) => {}
                    _ => model.one = One::None,
                }
            }
            // Another message becomes a child, with its memory and input.
            _ if !spare.is_empty() => {
                let (other, inner) = spare.swap_remove(rng.below(spare.len()));
                let c = other.give(h);
                if rng.one_in(2) {
                    node::set_child(h, m, of(CHILD), c, t);
                    model.child = Some(Box::new(inner));
                } else {
                    node::push::<*mut Node>(h, node::list_mut(m, of(KIDS))).write(c);
                    model.kids.push(inner);
                }
            }
            _ => {}
        }
    }
}

fn read(rng: &mut Rng, t: &'static Table, wire: &[u8]) -> Message {
    let options = Options::default();
    let parts = cut(rng, wire, 300);
    match rng.below(4) {
        0 => Message::parse(t, wire, options),
        1 => {
            let slices: Vec<&[u8]> = parts.iter().map(|p| &p[..]).collect();
            Message::parse_parts(t, &slices, options)
        }
        2 => Message::parse_pinned(t, Bytes::copy_from_slice(wire), options),
        _ => Message::parse_pinned(t, parts, options),
    }
    .unwrap()
}

pub(super) fn program(t: &'static Table, rng: &mut Rng, steps: usize) {
    let mut all: Vec<(Message, Model)> = vec![(Message::new(t), Model::default())];
    for step in 0..steps {
        let i = rng.below(all.len());
        match rng.below(12) {
            0 if all.len() < 6 => {
                let copy = (all[i].0.clone(), all[i].1.clone());
                all.push(copy);
            }
            1 if all.len() < 6 && all[i].1.depth() <= DEPTH => {
                let model = all[i].1.clone();
                all.push((read(rng, t, &model.wire()), model));
            }
            2 if all.len() < 6 => {
                let copy = (all[i].0.deep_clone(), all[i].1.clone());
                all.push(copy);
            }
            3 => all[i].0.compact(),
            4 if all.len() > 1 && rng.one_in(3) => drop(all.swap_remove(i)),
            _ => {
                let (mut message, mut model) = all.swap_remove(i);
                // Models can double when one becomes the child of another.
                let most = if cfg!(any(miri, fuzzing)) {
                    1500
                } else {
                    40_000
                };
                if model.wire().len() > most || model.depth() > DEPTH {
                    (message, model) = (Message::new(t), Model::default());
                }
                let (h, m) = message.edit();
                // SAFETY: `message` was just made unique.
                unsafe { change(rng, h, m, t, &mut model, &mut all) };
                all.push((message, model));
            }
        }
        for (message, model) in &all {
            // A child that did not change is copied without a look at its depth.
            let got = message.encode();
            if got != Err(Failure::Depth) || model.depth() <= DEPTH {
                assert_eq!(got, Ok(model.wire()), "step {step}");
            }
        }
    }
}

#[test]
fn random_changes_agree_with_a_plain_struct() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    for seed in 0..if cfg!(miri) { 2 } else { 150 } {
        let steps = if cfg!(miri) { 60 } else { 400 };
        scattered(seed % 2 == 1, || program(t, &mut Rng(seed), steps));
    }
}

/// Memory of a message that lives long and changes often stays in proportion.
#[test]
fn replaced_values_do_not_pile_up() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let rounds = if cfg!(miri) { 60 } else { 100_000 };
    let mut message = Message::new(t);
    let mut most = 0;
    for i in 0..rounds {
        let (h, m) = message.edit();
        // SAFETY: `message` is unique. Each value is of its field's type.
        unsafe {
            match i % 4 {
                // A child is replaced by one with memory of its own.
                0 => {
                    let mut child = Message::new(t);
                    let (ch, cm) = child.edit();
                    node::set_bytes(ch, cm, slot(t, TEXT).0, &[b'x'; 500]);
                    node::set_child(h, m, slot(t, CHILD).0, child.give(h), t);
                }
                1 => node::set_bytes(h, m, slot(t, TEXT).0, &vec![b'y'; 10 + i % 300]),
                2 => node::clear(h, m, slot(t, TEXT).1, t),
                _ => {
                    let list = node::list_mut(m, slot(t, NAMES).0);
                    list::push_string(h, list, &[b'z'; 50]);
                    if (*list).len > 20 {
                        node::clear(h, m, slot(t, NAMES).1, t);
                    }
                }
            }
        }
        most = most.max(message.held());
    }
    // SAFETY: the message is live.
    let used = unsafe { copy::usage(message.root(), t) };
    assert!(most < 64 << 10, "held {most}, used at the end {used:?}");
}

struct Counted(Vec<u8>, Arc<AtomicUsize>);
impl Drop for Counted {
    fn drop(&mut self) {
        self.1.fetch_add(1, Ordering::Relaxed);
    }
}
// SAFETY: nobody changes the vector.
unsafe impl Source for Counted {
    fn parts(&self) -> usize {
        1
    }
    fn part(&self, _: usize) -> &[u8] {
        &self.0
    }
}
#[test]
fn kept_input_is_freed_once_with_the_last_owner() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let freed = Arc::new(AtomicUsize::new(0));
    let model = Model {
        text: Some(vec![b'x'; 100]),
        ..Model::default()
    };
    let pinned =
        |wire: Vec<u8>| Message::parse_pinned(t, Counted(wire, freed.clone()), Options::default());
    // A failure frees it, too.
    assert!(pinned(vec![0x12, 5]).is_err());
    assert_eq!(freed.swap(0, Ordering::Relaxed), 1);

    let child = pinned(model.wire()).unwrap();
    let copy = child.deep_clone();
    let mut parent = Message::new(t);
    let (h, m) = parent.edit();
    // SAFETY: `parent` is unique. A shared child is copied by `give`.
    unsafe {
        let shared = child.clone();
        node::set_child(h, m, slot(t, CHILD).0, shared.give(h), t);
        assert_eq!(freed.load(Ordering::Relaxed), 0);
        drop(child);
        assert_eq!(freed.swap(0, Ordering::Relaxed), 1);
        let child = pinned(model.wire()).unwrap();
        node::set_child(h, m, slot(t, CHILD).0, child.give(h), t);
    }
    let want = Model {
        child: Some(Box::new(model.clone())),
        ..Model::default()
    };
    let other = parent.clone();
    std::thread::spawn({
        let want = want.wire();
        let parent = parent.clone();
        // SAFETY: the thread ends before the set goes away.
        move || assert_eq!(parent.encode().unwrap(), want)
    })
    .join()
    .unwrap();
    drop(parent);
    assert_eq!(freed.load(Ordering::Relaxed), 0);
    assert_eq!(other.encode().unwrap(), want.wire());
    drop(other);
    assert_eq!(freed.load(Ordering::Relaxed), 1);
    assert_eq!(copy.encode().unwrap(), model.wire());
}

#[test]
fn shared_messages_are_freed_on_any_thread() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let model = Model {
        names: vec![vec![b'n'; 40]; 30],
        ..Model::default()
    };
    let message = Message::parse(t, &model.wire(), Options::default()).unwrap();
    std::thread::scope(|scope| {
        for i in 0..4 {
            let (mut message, model) = (message.clone(), &model);
            scope.spawn(move || {
                for _ in 0..if cfg!(miri) { 3 } else { 1000 } {
                    let mut copy = message.clone();
                    let (_, m) = copy.edit();
                    // SAFETY: `copy` is unique now.
                    unsafe { node::set(m, slot(t, NUM).0, i) };
                    assert_eq!(message.encode().unwrap(), model.wire());
                    message = message.clone();
                }
            });
        }
        drop(message);
    });
}

/// The place of a message that is not set is smaller than one with many fields.
#[test]
fn a_message_that_is_not_set_can_be_copied() {
    let field = |number| FieldSpec::new(number, Type::String, Label::Optional);
    let fields = (1..=200).map(field).collect();
    let set = TableSet::new(&[MessageSpec { fields }]).unwrap();
    // SAFETY: the message goes first.
    let t = unsafe { set.get(0) };
    let mut message = Message::new(t);
    // SAFETY: the message is unique.
    unsafe {
        let (h, m) = message.edit();
        node::set_bytes(h, m, Slot::of(t, 150), b"text");
        copy::into(h, m, node::unset(), t);
        assert!(!node::has(m, 150));
    }
    assert_eq!(message.encode().unwrap(), b"");
}
