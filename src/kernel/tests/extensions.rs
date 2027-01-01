//! Extensions and MessageSets by hand. `differential` compares random ones.
use super::schema::varint;
use super::*;
use crate::kernel::encode::{append, encoded_len, forget_input};
use crate::kernel::extension::{self, Registry};
use crate::kernel::list;
use crate::kernel::node::{self, Node, Slot};
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};

// Types of the set.
const SET: usize = 1;
const INNER: usize = 2;
// Holders.
const NUM: usize = 3;
const TEXTS: usize = 4;
const CHILD: usize = 5;
const NUMS: usize = 6;
const ITEM: usize = 7;
const OTHER_ITEM: usize = 8;
/// Has a child of type 0.
const PARENT: usize = 9;

/// Type 0 has one field. Its extensions are 100 to 103, and those of the
/// MessageSet 1000 and 5.
struct Types {
    set: TableSet,
    registry: Registry,
}
impl Types {
    fn new() -> Types {
        let one = |number, ty, label| MessageSpec {
            fields: vec![FieldSpec::new(number, ty, label)],
        };
        let mut set = TableSet::new(&[
            one(1, Type::String, Label::Optional),
            MessageSpec::default(),
            one(1, Type::Int32, Label::Optional),
            one(100, Type::Int32, Label::Optional),
            one(101, Type::String, Label::Repeated),
            one(102, Type::Message(INNER), Label::Optional),
            one(103, Type::Uint32, Label::Packed),
            one(1000, Type::Message(INNER), Label::Optional),
            one(5, Type::Message(SET), Label::Optional),
            one(1, Type::Message(0), Label::Optional),
        ])
        .unwrap();
        set.set_message_set(SET);
        let mut registry = Registry::new();
        let types = Types {
            set,
            registry: Registry::new(),
        };
        for holder in NUM..=OTHER_ITEM {
            let of = if holder >= ITEM { SET } else { 0 };
            assert!(registry.add(types.table(of), types.table(holder)));
            assert!(!registry.add(types.table(of), types.table(holder)));
        }
        Types { registry, ..types }
    }
    fn table(&self, i: usize) -> &'static Table {
        // SAFETY: in these tests all messages go before the types.
        unsafe { self.set.get(i) }
    }
    fn options(&self) -> Options {
        Options {
            // SAFETY: only used for calls that end before the types go.
            registry: Some(unsafe { &*std::ptr::from_ref(&self.registry) }),
            ..Options::default()
        }
    }
}
fn slot(t: &Table) -> Slot {
    Slot::of(t, 0)
}
fn block(out: &mut Vec<u8>, number: u32, body: &[u8]) {
    varint(out, u64::from(number << 3 | 2));
    varint(out, body.len() as u64);
    out.extend(body);
}
fn number(out: &mut Vec<u8>, number: u32, v: u64) {
    varint(out, u64::from(number << 3));
    varint(out, v);
}

/// What a program keeps for the extensions of one message.
#[derive(Clone, Default, Debug)]
struct Model {
    num: Option<i32>,
    texts: Vec<Vec<u8>>,
    child: Option<i32>,
    nums: Vec<u32>,
    unknown: Vec<u8>,
}
impl Model {
    fn wire(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.num
            .iter()
            .for_each(|&v| number(&mut out, 100, v as u64));
        self.texts.iter().for_each(|v| block(&mut out, 101, v));
        if let Some(v) = self.child {
            let mut body = Vec::new();
            number(&mut body, 1, v as u64);
            block(&mut out, 102, &body);
        }
        if !self.nums.is_empty() {
            let mut body = Vec::new();
            self.nums.iter().for_each(|&v| varint(&mut body, v.into()));
            block(&mut out, 103, &body);
        }
        out.extend(&self.unknown);
        out
    }
}

#[test]
fn programs_agree_with_a_plain_struct() {
    let types = Types::new();
    let t = types.table(0);
    for seed in 0..if cfg!(miri) { 2 } else { 200 } {
        let mut rng = Rng(seed);
        let mut all = vec![(Message::new(t), Model::default())];
        for _ in 0..if cfg!(miri) { 40 } else { 200 } {
            let i = rng.below(all.len());
            match rng.below(10) {
                0 if all.len() < 4 => {
                    let (m, model) = &all[i];
                    let copy = if rng.one_in(2) {
                        m.clone()
                    } else {
                        m.deep_clone()
                    };
                    all.push((copy, model.clone()));
                }
                1 if all.len() > 1 => drop(all.swap_remove(i)),
                2 => all[i].0.compact(),
                3 => {
                    let wire = all[i].1.wire();
                    let parts = cut(&mut rng, &wire, 9);
                    all[i].0 = Message::parse_pinned(t, parts, types.options()).unwrap();
                }
                _ => {}
            }
            let i = rng.below(all.len());
            let (message, model) = &mut all[i];
            let (h, m) = message.edit();
            let holder = |i| types.table(i);
            // SAFETY: the message is unique, and the holders fit.
            unsafe {
                let edit = |i| extension::find_mut(h, m, t, holder(i));
                match rng.below(9) {
                    0 | 1 => {
                        let v = rng.next() as i32;
                        node::set(edit(NUM), slot(holder(NUM)), v);
                        model.num = Some(v);
                    }
                    2 | 3 => {
                        let v = vec![b'x'; rng.below(40)];
                        let list = node::list_mut(edit(TEXTS), slot(holder(TEXTS)));
                        list::push_string(h, list, &v);
                        model.texts.push(v);
                    }
                    4 => {
                        let inner = holder(INNER);
                        let c = node::child_mut(h, edit(CHILD), slot(holder(CHILD)), inner);
                        node::set(c, slot(inner), 7i32);
                        model.child = Some(7);
                    }
                    5 => {
                        let list = node::list_mut(edit(NUMS), slot(holder(NUMS)));
                        list::extend(h, list, &[1u32, 300]);
                        model.nums.extend([1, 300]);
                    }
                    6 => {
                        let i = rng.below(4) + NUM;
                        extension::clear(h, m, holder(i));
                        match i {
                            NUM => model.num = None,
                            TEXTS => model.texts.clear(),
                            CHILD => model.child = None,
                            _ => model.nums.clear(),
                        }
                        assert!(std::ptr::eq(extension::find(m, holder(i)), node::unset()));
                    }
                    7 => {
                        number(&mut model.unknown, 90, 5);
                        node::push_unknown(h, m, &model.unknown[model.unknown.len() - 3..]);
                    }
                    _ => {
                        node::clear_unknown(m);
                        model.unknown.clear();
                    }
                }
            }
            for (message, model) in &all {
                assert_eq!(message.encode().unwrap(), model.wire());
                // SAFETY: the message is live.
                unsafe {
                    let m = message.root();
                    let num = extension::find(m, holder(NUM));
                    let num = node::get(num, slot(holder(NUM)), -1i32);
                    assert_eq!(num, model.num.unwrap_or(-1));
                    let texts = extension::find(m, holder(TEXTS));
                    let texts = node::list(texts, slot(holder(TEXTS)));
                    assert!(list::strings(texts).eq(model.texts.iter().map(|v| &v[..])));
                    let numbers = extension::items(m).iter().map(|item| item.number());
                    assert!(numbers.is_sorted());
                }
            }
        }
    }
}

/// Extensions that a parser did not know can be found later.
#[test]
fn unknown_fields_become_extensions() {
    let types = Types::new();
    let t = types.table(0);
    let model = Model {
        num: Some(-5),
        texts: vec![b"one".to_vec(), b"two".to_vec()],
        child: Some(9),
        nums: vec![1, 2, 300],
        unknown: vec![0xd0, 5, 1],
    };
    // The unknown field comes first, and one has another wire type.
    let mut wire = model.unknown.clone();
    wire.extend(model.wire());
    let mut other = Vec::new();
    block(&mut other, 100, b"no number");
    wire.extend(&other);
    parse_all(&mut Rng(1), t, &wire, |mut message| {
        let (h, m) = message.edit();
        // SAFETY: the message is unique.
        unsafe {
            assert!(extension::items(m).is_empty());
            for i in [CHILD, NUM, NUMS, TEXTS] {
                assert_eq!(extension::promote(h, m, t, types.table(i), None), Ok(true));
            }
            // The one of another wire type stays, and a second look finds it.
            let mut want = model.clone();
            want.unknown.extend(&model.unknown);
            want.unknown.extend(&other);
            assert_eq!(message.encode().unwrap(), want.wire());
            let wrong = [0xa2, 6, 200];
            let (h, m) = message.edit();
            node::clear_unknown(m);
            node::push_unknown(h, m, &wrong);
            assert!(extension::promote(h, m, t, types.table(NUM), None).is_err());
        }
    })
    .unwrap();
}

/// A child whose last field is an extension, cut anywhere in it. The child is not
/// in one piece then, and must not be copied from its first one.
#[test]
fn an_extension_can_end_in_another_part() {
    let types = Types::new();
    let t = types.table(PARENT);
    let mut body = Vec::new();
    block(&mut body, 101, &[b'x'; 80]);
    let mut wire = Vec::new();
    block(&mut wire, 1, &body);
    for at in 1..wire.len() {
        let (a, b) = wire.split_at(at);
        let parts = [a, b].map(|part| Bytes::from(part.to_vec().into_boxed_slice()));
        let m = Message::parse_pinned(t, parts.to_vec(), types.options()).unwrap();
        assert_eq!(m.encode().unwrap(), wire);
    }
}

/// A registry reaches the messages inside a message, however they are read.
#[test]
fn extensions_inside_of_extensions_are_found() {
    let types = Types::new();
    let (outer, set) = (types.table(0), types.table(SET));
    let (nested, inner) = (types.table(OTHER_ITEM), types.table(ITEM));
    let body = item(1000, &[8, 5]);
    let wire = item(5, &body);
    // SAFETY: the messages are live, and the ones that change are unique.
    unsafe {
        let value = |m: *const Node| {
            let child = node::child(extension::find(m, nested), slot(nested));
            let c = node::child(extension::find(child, inner), slot(inner));
            node::get(c, slot(types.table(INNER)), 0i32)
        };
        let known = Message::parse(set, &wire, types.options()).unwrap();
        assert_eq!(value(known.root()), 5);
        for registry in [None, types.options().registry] {
            let mut late = Message::parse(set, &wire, Options::default()).unwrap();
            let (h, m) = late.edit();
            assert_eq!(extension::promote(h, m, set, nested, registry), Ok(true));
            assert_eq!(value(m), if registry.is_some() { 5 } else { 0 });
            assert_eq!(late.encode().unwrap(), wire);
        }
        // Other unknown fields are left alone.
        let mut plain = Message::parse(outer, &[0xd0, 5, 1], types.options()).unwrap();
        let (h, m) = plain.edit();
        let holder = types.table(NUM);
        assert_eq!(extension::promote(h, m, outer, holder, None), Ok(false));
    }
}

fn item(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x0b, 0x10];
    varint(&mut out, id.into());
    block(&mut out, 3, body);
    out.push(0x0c);
    out
}
/// Parses a MessageSet in all ways and writes it again.
fn rewrite(types: &Types, wire: &[u8]) -> Result<Vec<u8>, Failure> {
    let t = types.table(SET);
    let mut all = None;
    parse_all_with(types.options(), &mut Rng(2), t, wire, |_, mut message| {
        let unchanged = message.encode().unwrap();
        let (_, m) = message.edit();
        // SAFETY: the message is unique.
        unsafe { forget_input(m, t) };
        let out = message.encode().unwrap();
        // Input that is copied has the same items, maybe in another order.
        assert_eq!(unchanged.len(), out.len(), "{wire:02x?}");
        let copy = message.deep_clone();
        // SAFETY: the message is live.
        unsafe {
            assert_eq!(encoded_len(m, t), Ok(out.len()));
            let mut again = Vec::new();
            append(copy.root(), t, &mut again).unwrap();
            assert_eq!(again, out);
        }
        assert_eq!(*all.get_or_insert_with(|| out.clone()), out, "{wire:02x?}");
    })?;
    Ok(all.unwrap())
}
#[test]
fn message_sets_do_as_in_upb() {
    let types = Types::new();
    let get = |parts: &[&[u8]]| rewrite(&types, &parts.concat());
    let same = |wire: &[u8]| assert_eq!(rewrite(&types, wire).as_deref(), Ok(wire));
    // Known, nested, and unknown types.
    same(&item(1000, &[8, 5]));
    same(&item(5, &item(1000, &[8, 5])));
    same(&item(77, &[1, 2, 3]));
    same(&item(1000, &[]));
    assert_eq!(
        get(&[&item(1000, &[8, 5]), &item(77, b"x"), &item(5, &[])]),
        Ok([item(5, &[]), item(1000, &[8, 5]), item(77, b"x")].concat())
    );
    // The message before its type, and other fields around both.
    let swapped = [0x0b, 0x1a, 2, 8, 5, 0x10, 0xe8, 7, 0x0c];
    assert_eq!(get(&[&swapped]), Ok(item(1000, &[8, 5])));
    let more = [
        0x0b, 0x20, 1, 0x1a, 2, 8, 5, 0x28, 1, 0x10, 0xe8, 7, 0x33, 0x34, 0x0c,
    ];
    assert_eq!(
        get(&[&more, &item(5, &[])]),
        Ok([item(5, &[]), item(1000, &[8, 5])].concat())
    );
    // Two items of one type are one message. In an item the first of each counts.
    assert_eq!(
        get(&[&item(1000, &[8, 5]), &item(1000, &[8, 6])]),
        Ok(item(1000, &[8, 6]))
    );
    let twice = [
        0x0b, 0x10, 0xe8, 7, 0x10, 5, 0x1a, 2, 8, 5, 0x1a, 2, 8, 6, 0x0c,
    ];
    assert_eq!(get(&[&twice]), Ok(item(1000, &[8, 5])));
    // Half an item means nothing.
    assert_eq!(get(&[&[0x0b, 0x0c]]), Ok(vec![]));
    assert_eq!(get(&[&[0x0b, 0x10, 5, 0x0c]]), Ok(vec![]));
    assert_eq!(get(&[&[0x0b, 0x1a, 1, 65, 0x0c]]), Ok(vec![]));
    // An extension in the ordinary form.
    let mut ordinary = Vec::new();
    block(&mut ordinary, 1000, &[8, 5]);
    assert_eq!(get(&[&ordinary]), Ok(item(1000, &[8, 5])));
    // Errors, at each place where the input can end.
    let whole = item(5, &item(1000, &[8, 5]));
    for n in 1..whole.len() {
        assert!(get(&[&whole[..n]]).is_err(), "{n}");
    }
    assert!(get(&[&item(1000, &[8])]).is_err());
    assert!(get(&[&[0x0c]]).is_err());
}
/// Random items, cut and damaged: all ways to parse agree, and what is written
/// is read as the same.
#[test]
fn random_message_sets_are_stable() {
    let types = Types::new();
    let mut rng = Rng(9);
    fn random(rng: &mut Rng, depth: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..rng.below(4) {
            let inner = if depth == 0 {
                vec![]
            } else {
                random(rng, depth - 1)
            };
            out.extend(match rng.below(5) {
                0 | 1 => item(1000, &[8, rng.below(128) as u8]),
                2 | 3 => item(5, &inner),
                _ => item(77, &inner),
            });
        }
        out
    }
    for _ in 0..if cfg!(miri) { 15 } else { 3000 } {
        let mut wire = random(&mut rng, 3);
        if !wire.is_empty() && rng.one_in(2) {
            let at = rng.below(wire.len());
            wire[at] = rng.pick(&[0, 8, 0x0b, 0x0c, 0x10, 0x1a, 255, rng.0 as u8]);
        }
        if let Ok(out) = rewrite(&types, &wire) {
            assert_eq!(
                rewrite(&types, &out).as_deref(),
                Ok(&out[..]),
                "{wire:02x?}"
            );
        }
    }
}

/// The memory of a message whose extensions come and go stays in proportion.
#[test]
fn memory_of_changing_extensions_is_bounded() {
    let types = Types::new();
    let (t, holder) = (types.table(0), types.table(TEXTS));
    let mut message = Message::new(t);
    let mut most = 0;
    for i in 0..if cfg!(miri) { 200 } else { 100_000 } {
        let (h, m) = message.edit();
        // SAFETY: the message is unique.
        unsafe {
            let place: *mut Node = extension::find_mut(h, m, t, holder);
            list::push_string(h, node::list_mut(place, slot(holder)), &[b'x'; 60]);
            if i % 3 == 2 {
                extension::clear(h, m, holder);
            }
        }
        most = most.max(message.held());
    }
    assert!(most < 32 << 10, "held {most}");
}
