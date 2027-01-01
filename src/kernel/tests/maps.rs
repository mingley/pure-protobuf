//! Maps: random programs against `HashMap`, readers on several threads, keys
//! that collide, and entries that are not like others.
use super::*;
use crate::kernel::block::Header;
use crate::kernel::encode;
use crate::kernel::index::{Index, Seed};
use crate::kernel::map::{self, Key, Value};
use crate::kernel::node::{self, List, Node, Slot, Str};
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use crate::kernel::table::Field;
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;

/// The map is field 1 of message 0, and messages in it have type 2.
pub(super) fn tables(key: Type, value: Type) -> TableSet {
    let f = |number, ty| FieldSpec::new(number, ty, Label::Optional);
    let mut entry = vec![f(1, key), f(2, value)];
    if value == Type::Enum {
        entry[1].values = Some(vec![0, 1, 5]);
    }
    let inner = vec![f(1, Type::Int32), f(2, Type::String)];
    let top = vec![FieldSpec::new(1, Type::Message(1), Label::Map)];
    TableSet::new(&[top, entry, inner].map(|fields| MessageSpec { fields })).unwrap()
}
fn text(rng: &mut Rng, i: usize) -> Vec<u8> {
    let len = rng.pick(&[0, 1, 3, 7, 8, 15, 16, 17, 40]);
    let mut text = format!("{i}").into_bytes();
    text.resize(text.len().max(len), b'x');
    text
}

/// A key, and how a test makes it.
trait TestKey: Key {
    type Own: Clone + Eq + Hash + Debug + Send + Sync;
    fn make(rng: &mut Rng, range: usize) -> Self::Own;
    fn ask(own: &Self::Own) -> Self::Query<'_>;
}
/// A value, and what the model keeps for it.
trait TestValue: Value {
    type Own: Clone + PartialEq + Debug + Send + Sync;
    fn make(rng: &mut Rng) -> Self::Own;
    /// Inserts it. True for a new key.
    unsafe fn insert<K: TestKey>(to: Map, key: &K::Own, own: &Self::Own) -> bool;
    unsafe fn read(self, t: &'static Table) -> Self::Own;
    unsafe fn change(at: *mut Self, to: Map, own: &Self::Own);
}
/// A map that one owner has for changes.
#[derive(Clone, Copy)]
struct Map {
    h: *mut Header,
    list: *mut List,
    f: &'static Field,
}
impl Map {
    fn of(message: &mut Message) -> Map {
        let t = message.table();
        let (h, m) = message.edit();
        // SAFETY: the map is a list.
        let list = unsafe { node::list_mut(m, Slot::of(t, 0)) };
        let f = &t.fields[0];
        Map { h, list, f }
    }
    /// The type of values that are messages.
    fn inner(self) -> &'static Table {
        inner(self.f)
    }
}
fn inner(f: &'static Field) -> &'static Table {
    // SAFETY: a map has the table of its entries. The tables live long enough.
    unsafe {
        let value = &f.table().fields[1];
        let message = value.kind == f.kind;
        if message { value.table() } else { f.table() }
    }
}
fn list(m: &Message) -> List {
    // SAFETY: the message is live.
    unsafe { node::list(m.root(), Slot::of(m.table(), 0)) }
}

macro_rules! numbers { ($($t:ident)*) => {$(
    impl TestKey for $t {
        type Own = $t;
        fn make(rng: &mut Rng, range: usize) -> $t {
            let i = rng.below(range) as u64;
            match size_of::<$t>() {
                1 => (i % 2) as $t,
                // Close together, or different in the highest bits only.
                n if i % 2 == 0 => (i << (n * 8 - 12)) as $t,
                _ => i as $t,
            }
        }
        fn ask(own: &$t) -> $t {
            *own
        }
    }
    impl TestValue for $t {
        type Own = $t;
        // Fits every type of this width, also a bool and the closed enum.
        fn make(rng: &mut Rng) -> $t {
            rng.below(2) as $t
        }
        unsafe fn insert<K: TestKey>(to: Map, key: &K::Own, own: &$t) -> bool {
            unsafe { map::insert::<K, $t>(to.h, to.list, K::ask(key), *own, to.f) }
        }
        unsafe fn read(self, _: &'static Table) -> $t {
            self
        }
        unsafe fn change(at: *mut $t, _: Map, own: &$t) {
            unsafe { at.write(*own) }
        }
    }
)*}}
numbers!(u8 u32 u64);
impl TestKey for Str {
    type Own = Vec<u8>;
    fn make(rng: &mut Rng, range: usize) -> Vec<u8> {
        let i = rng.below(range);
        text(&mut Rng(i as u64), i)
    }
    fn ask(own: &Vec<u8>) -> &[u8] {
        own
    }
}
impl TestValue for Str {
    type Own = Vec<u8>;
    fn make(rng: &mut Rng) -> Vec<u8> {
        text(rng, 0)
    }
    unsafe fn insert<K: TestKey>(to: Map, key: &K::Own, own: &Vec<u8>) -> bool {
        unsafe { map::insert_string::<K>(to.h, to.list, K::ask(key), own) }
    }
    unsafe fn read(self, _: &'static Table) -> Vec<u8> {
        unsafe { self.as_slice().to_vec() }
    }
    unsafe fn change(at: *mut Str, to: Map, own: &Vec<u8>) {
        unsafe { node::put(to.h, at, own) }
    }
}
unsafe fn fill(h: *mut Header, m: *mut Node, t: &'static Table, own: &(i32, Vec<u8>)) {
    unsafe {
        node::set(m, Slot::of(t, t.find(1).unwrap()), own.0);
        node::set_bytes(h, m, Slot::of(t, t.find(2).unwrap()), &own.1);
    }
}
impl TestValue for *mut Node {
    type Own = (i32, Vec<u8>);
    fn make(rng: &mut Rng) -> Self::Own {
        (rng.below(3) as i32, text(rng, 0))
    }
    unsafe fn insert<K: TestKey>(to: Map, key: &K::Own, own: &Self::Own) -> bool {
        let t = to.inner();
        unsafe {
            // Made in place, or in memory of its own.
            if own.0 == 0 {
                let known = map::get::<K, *mut Node>(*to.list, K::ask(key)).is_some();
                let m = map::message_mut::<K>(to.h, to.list, K::ask(key), t);
                fill(to.h, m, t, own);
                return !known;
            }
            let mut message = Message::new(t);
            let (h, m) = message.edit();
            fill(h, m, t, own);
            map::insert::<K, *mut Node>(to.h, to.list, K::ask(key), message.give(to.h), to.f)
        }
    }
    unsafe fn read(self, t: &'static Table) -> Self::Own {
        unsafe {
            let text = node::bytes(self, Slot::of(t, t.find(2).unwrap()), b"");
            let number = node::get(self, Slot::of(t, t.find(1).unwrap()), 0);
            (number, text.to_vec())
        }
    }
    unsafe fn change(at: *mut *mut Node, to: Map, own: &Self::Own) {
        unsafe { fill(to.h, *at, to.inner(), own) }
    }
}

type Model<K, V> = HashMap<<K as TestKey>::Own, <V as TestValue>::Own>;

/// The content agrees, by key and as a sequence.
fn same<K: TestKey, V: TestValue>(m: &Message, model: &Model<K, V>, first_by_key: bool) {
    let (list, t) = (list(m), inner(&m.table().fields[0]));
    // SAFETY: the message lives through this and does not change.
    unsafe {
        let by_key = || {
            for (key, value) in model {
                let entry = map::get::<K, V>(list, K::ask(key)).expect("a known key");
                assert_eq!(V::read(entry.value, t), *value, "{key:?}");
            }
        };
        if first_by_key {
            by_key();
        }
        let entries = map::iter::<K, V>(list);
        assert_eq!(entries.len(), model.len());
        assert_eq!(map::len::<K, V>(list), model.len());
        let mut count = 0;
        for entry in entries {
            let q = entry.key.query();
            let known = model.iter().find(|(key, _)| entry.key.is(K::ask(key)));
            let (key, value) = known.expect("only known keys");
            assert_eq!(V::read(entry.value, t), *value, "{key:?}");
            assert!(entry.key.is(q));
            count += 1;
        }
        assert_eq!(count, model.len());
        by_key();
    }
}
/// Reads what `parts` say, one after the other.
fn read(rng: &mut Rng, t: &'static Table, wire: &[u8]) -> Message {
    let parts = cut(rng, wire, 50);
    match rng.below(3) {
        0 => Message::parse(t, wire, Options::default()),
        1 => Message::parse_pinned(t, Bytes::copy_from_slice(wire), Options::default()),
        _ => Message::parse_pinned(t, parts, Options::default()),
    }
    .unwrap()
}

/// A random program. `range` bounds the number of keys.
fn program<K: TestKey, V: TestValue>(t: &'static Table, rng: &mut Rng, steps: usize, range: usize) {
    let mut all: Vec<(Message, Model<K, V>)> = vec![(Message::new(t), HashMap::new())];
    for _ in 0..steps {
        let i = rng.below(all.len());
        let j = rng.below(all.len());
        let key = K::make(rng, range);
        let value = V::make(rng);
        match rng.below(20) {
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
            // Two maps one after the other on the wire. The later value wins, and
            // messages are not merged either.
            3 | 4 if all.len() < 4 => {
                let mut wire = all[i].0.encode().unwrap();
                wire.extend(all[j].0.encode().unwrap());
                let mut model = all[i].1.clone();
                model.extend(all[j].1.iter().map(|(k, v)| (k.clone(), v.clone())));
                all.push((read(rng, t, &wire), model));
            }
            5 if i != j => {
                let (from, other) = (all[j].0.clone(), all[j].1.clone());
                let to = Map::of(&mut all[i].0);
                // SAFETY: `to` is unique, `from` is another message.
                unsafe { map::extend::<K, V>(to.h, to.list, list(&from), to.f) };
                all[i].1.extend(other);
            }
            6 if rng.one_in(6) => {
                let to = Map::of(&mut all[i].0);
                // SAFETY: `to` is unique.
                unsafe { map::clear(to.h, to.list, to.f) };
                all[i].1.clear();
            }
            7 => {
                let to = Map::of(&mut all[i].0);
                // SAFETY: `to` is unique.
                unsafe { map::reserve::<K, V>(to.h, to.list, rng.below(30)) };
            }
            8 => same::<K, V>(&all[i].0, &all[i].1, rng.one_in(2)),
            9..=11 => {
                let to = Map::of(&mut all[i].0);
                // SAFETY: `to` is unique.
                unsafe {
                    let gone = map::remove::<K, V>(to.h, to.list, K::ask(&key), to.f);
                    let gone = gone.map(|entry| V::read(entry.value, to.inner()));
                    assert_eq!(gone, all[i].1.remove(&key));
                }
            }
            12 | 13 => {
                let to = Map::of(&mut all[i].0);
                // SAFETY: `to` is unique.
                unsafe {
                    let at = map::get_mut::<K, V>(to.h, to.list, K::ask(&key));
                    assert_eq!(at.is_some(), all[i].1.contains_key(&key));
                    if let Some(at) = at {
                        V::change(at, to, &value);
                        all[i].1.insert(key, value);
                    }
                }
            }
            _ => {
                let to = Map::of(&mut all[i].0);
                // SAFETY: `to` is unique, and the value has the type of the field.
                let new = unsafe { V::insert::<K>(to, &key, &value) };
                assert_eq!(new, all[i].1.insert(key, value).is_none());
            }
        }
    }
    for (message, model) in &all {
        same::<K, V>(message, model, false);
        let wire = message.encode().unwrap();
        same::<K, V>(&read(rng, t, &wire), model, true);
    }
}
fn programs<K: TestKey, V: TestValue>(key: Type, value: Type) {
    let set = tables(key, value);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let (seeds, steps) = if cfg!(miri) { (2, 60) } else { (12, 600) };
    for seed in 0..seeds {
        let mut rng = Rng(seed);
        let range = rng.pick(&[6, 12, 40, 400]);
        scattered(seed % 2 == 1, || program::<K, V>(t, &mut rng, steps, range));
    }
}

/// A short program for map type `which`.
#[cfg(fuzzing)]
pub(super) fn any(which: usize, rng: &mut Rng) {
    use std::cell::RefCell;
    use std::rc::Rc;
    thread_local! {
        static SETS: RefCell<HashMap<usize, Rc<TableSet>>> = RefCell::default();
    }
    fn run<K: TestKey, V: TestValue>(which: usize, rng: &mut Rng, key: Type, value: Type) {
        let new = || Rc::new(tables(key, value));
        let set = SETS.with_borrow_mut(|sets| sets.entry(which).or_insert_with(new).clone());
        let range = rng.pick(&[6, 12, 40, 400]);
        // SAFETY: every message is dropped before the set.
        program::<K, V>(unsafe { set.get(0) }, rng, 60, range);
    }
    match which % 7 {
        0 => run::<u32, u32>(0, rng, Type::Int32, Type::Int32),
        1 => run::<u32, Str>(1, rng, Type::Sint32, Type::String),
        2 => run::<u64, *mut Node>(2, rng, Type::Sfixed64, Type::Message(2)),
        3 => run::<u8, u64>(3, rng, Type::Bool, Type::Sint64),
        4 => run::<Str, u32>(4, rng, Type::String, Type::Enum),
        5 => run::<Str, Str>(5, rng, Type::String, Type::Bytes),
        _ => run::<Str, *mut Node>(6, rng, Type::String, Type::Message(2)),
    }
}

#[test]
fn programs_agree_with_a_hash_map() {
    for key in [Type::Int32, Type::Sint32, Type::Fixed32] {
        programs::<u32, u32>(key, Type::Int32);
        programs::<u32, Str>(key, Type::String);
    }
    programs::<u64, u64>(Type::Uint64, Type::Double);
    programs::<u64, u8>(Type::Sint64, Type::Bool);
    programs::<u64, *mut Node>(Type::Sfixed64, Type::Message(2));
    programs::<u8, u8>(Type::Bool, Type::Bool);
    programs::<u8, u64>(Type::Bool, Type::Sint64);
    programs::<u8, *mut Node>(Type::Bool, Type::Message(2));
    programs::<u32, u32>(Type::Uint32, Type::Enum);
    programs::<u32, u64>(Type::Uint32, Type::Fixed64);
    programs::<Str, u8>(Type::String, Type::Bool);
    programs::<Str, u32>(Type::String, Type::Float);
    programs::<Str, u32>(Type::String, Type::Enum);
    programs::<Str, Str>(Type::String, Type::Bytes);
    programs::<Str, *mut Node>(Type::String, Type::Message(2));
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 127 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}
/// An entry with this body.
fn entry(body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x0a];
    varint(&mut out, body.len() as u64);
    out.extend(body);
    out
}
fn number_entry(key: u64, value: u64) -> Vec<u8> {
    let mut body = vec![8];
    varint(&mut body, key);
    body.push(16);
    varint(&mut body, value);
    entry(&body)
}

/// Many threads read one large map with repeated keys, for the first time.
#[test]
fn readers_build_the_index_together() {
    let set = tables(Type::Uint64, Type::Uint64);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let n = if cfg!(miri) { 20 } else { 3000 };
    let wire: Vec<u8> = (0..n * 2).flat_map(|i| number_entry(i % n, i)).collect();
    for _ in 0..if cfg!(miri) { 3 } else { 100 } {
        let message = Message::parse(t, &wire, Options::default()).unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (message, start) = (message.clone(), &start);
                scope.spawn(move || {
                    start.wait();
                    let list = list(&message);
                    // SAFETY: nobody changes the message.
                    unsafe {
                        match thread {
                            0 => assert_eq!(map::len::<u64, u64>(list), n as usize),
                            1 => assert!(map::iter::<u64, u64>(list).all(|e| e.value == e.key + n)),
                            2 => assert_eq!(message.encode().unwrap(), wire_of(t, n)),
                            _ => {}
                        }
                        for key in 0..n {
                            let entry = map::get::<u64, u64>(list, key).unwrap();
                            assert_eq!(entry.value, key + n);
                            assert!(map::get::<u64, u64>(list, key + n).is_none());
                        }
                    }
                });
            }
        });
    }
}
/// Some threads build and use the index of a shared map. Others copy, change,
/// compact and give away their own handle at the same time.
#[test]
fn copies_change_while_others_read() {
    let set = tables(Type::Uint64, Type::Uint64);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let n = if cfg!(miri) { 12 } else { 500 };
    let wire: Vec<u8> = (0..n * 2).flat_map(|i| number_entry(i % n, i)).collect();
    for round in 0..if cfg!(miri) { 8 } else { 300 } {
        let message = match round % 2 {
            0 => Message::parse(t, &wire, Options::default()),
            _ => Message::parse_pinned(t, Bytes::from(wire.clone()), Options::default()),
        }
        .unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (mut message, start) = (message.clone(), &start);
                scope.spawn(move || {
                    start.wait();
                    if thread == 3 {
                        message.compact();
                    }
                    if thread >= 2 {
                        let to = Map::of(&mut message);
                        // SAFETY: `to` is unique now.
                        unsafe {
                            assert!(map::remove::<u64, u64>(to.h, to.list, 3, to.f).is_some());
                            assert!(<u64 as TestValue>::insert::<u64>(to, &(9 * n), &1));
                            assert_eq!(map::len::<u64, u64>(*to.list), n as usize);
                        }
                    } else {
                        let list = list(&message);
                        // SAFETY: nobody changes this message.
                        unsafe {
                            for key in 0..n {
                                let entry = map::get::<u64, u64>(list, key).unwrap();
                                assert_eq!(entry.value, key + n);
                            }
                            assert!(map::get::<u64, u64>(list, 9 * n).is_none());
                        }
                    }
                });
            }
            drop(message);
        });
    }
}
fn wire_of(_: &Table, n: u64) -> Vec<u8> {
    (0..n * 2).flat_map(|i| number_entry(i % n, i)).collect()
}

/// A map that lives long and changes often does not grow.
#[test]
fn memory_of_a_changing_map_is_bounded() {
    let set = tables(Type::String, Type::String);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let steps = if cfg!(miri) { 300 } else { 200_000 };
    for (size, clear) in [(5, false), (100, false), (100, true)] {
        let mut message = Message::new(t);
        let mut most = 0;
        for i in 0..steps {
            let to = Map::of(&mut message);
            let key = |i: usize| format!("key number {i}").into_bytes();
            // SAFETY: `to` is unique.
            unsafe {
                map::insert_string::<Str>(to.h, to.list, &key(i), &[b'v'; 30]);
                if clear && i % size == 0 {
                    map::clear(to.h, to.list, to.f);
                } else if !clear && i >= size {
                    let gone = map::remove::<Str, Str>(to.h, to.list, &key(i - size), to.f);
                    assert!(gone.is_some());
                }
            }
            most = most.max(message.held());
        }
        assert!(most < 8192 + 1000 * size, "{size} entries hold {most}");
    }
}

/// Keys whose fast hashes are equal in all bits that a small index uses, as an
/// attacker would send who knows the numbers of this process.
#[test]
#[cfg_attr(miri, ignore = "needs a million hashes")]
fn colliding_keys_change_the_hash() {
    let set = tables(Type::Uint64, Type::Uint64);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let part = |key: u64| Seed::fast().number(key) & (127 << 57 | 31);
    let bad = |key: &u64| part(*key) == part(1);
    let keys: Vec<u64> = (1..).filter(bad).take(250).collect();
    let check = |message: &Message| {
        // SAFETY: nobody changes the message.
        unsafe {
            for &key in &keys {
                let entry = map::get::<u64, u64>(list(message), key).unwrap();
                assert_eq!(entry.value, key + 1);
            }
            assert!(Index::seed(map::index(list(message))).is_strong());
        }
    };
    let mut message = Message::new(t);
    for &key in &keys {
        let to = Map::of(&mut message);
        // SAFETY: `to` is unique.
        unsafe { map::insert::<u64, u64>(to.h, to.list, key, key + 1, to.f) };
    }
    check(&message);
    let wire = message.encode().unwrap();
    // One index is built by a reader, and one for a change.
    let mut message = Message::parse(t, &wire, Options::default()).unwrap();
    check(&message);
    message = Message::parse(t, &wire, Options::default()).unwrap();
    let to = Map::of(&mut message);
    // SAFETY: `to` is unique.
    unsafe { map::insert::<u64, u64>(to.h, to.list, 0, 0, to.f) };
    check(&message);
}

/// What the map field of `wire` gives: the entries, sorted, and unknown fields.
type Content = (Vec<(u32, u32)>, Vec<u8>);
fn numbers(t: &'static Table, wire: &[u8]) -> Result<Content, Failure> {
    let mut all = None;
    parse_all(&mut Rng(1), t, wire, |m| {
        // SAFETY: the message is live.
        let got = unsafe {
            let entries = map::iter::<u32, u32>(list(&m)).map(|e| (e.key, e.value));
            let mut entries: Vec<_> = entries.collect();
            entries.sort_unstable();
            let unknown: Vec<_> = node::unknown_runs(m.root()).collect();
            (entries, unknown.concat())
        };
        assert_eq!(*all.get_or_insert_with(|| got.clone()), got, "{wire:02x?}");
    })?;
    Ok(all.unwrap())
}
/// As in upb: an entry with a field that it does not know is no entry. The
/// message keeps it as an unknown field, written anew.
#[test]
fn unusual_entries_do_as_in_upb() {
    let set = tables(Type::Uint32, Type::Enum);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let get = |entries: &[&[u8]]| {
        let wire: Vec<u8> = entries.iter().flat_map(|body| entry(body)).collect();
        numbers(t, &wire).unwrap()
    };
    let nothing = Vec::new;
    // Value first, missing parts, and parts that come twice.
    assert_eq!(get(&[&[16, 5, 8, 7]]), (vec![(7, 5)], nothing()));
    assert_eq!(get(&[&[]]), (vec![(0, 0)], nothing()));
    assert_eq!(get(&[&[8, 9]]), (vec![(9, 0)], nothing()));
    assert_eq!(get(&[&[16, 1]]), (vec![(0, 1)], nothing()));
    assert_eq!(
        get(&[&[8, 1, 8, 2, 16, 1, 16, 5]]),
        (vec![(2, 5)], nothing())
    );
    // The later entry counts.
    assert_eq!(
        get(&[&[8, 1, 16, 1], &[8, 1, 16, 5]]),
        (vec![(1, 5)], nothing())
    );
    assert_eq!(get(&[&[8, 1, 16, 5], &[8, 1]]), (vec![(1, 0)], nothing()));
    // An unknown field, or a known one of another wire type.
    let odd = entry(&[8, 1, 16, 5, 24, 9]);
    assert_eq!(
        get(&[&[24, 9, 16, 5, 8, 1], &[8, 2]]),
        (vec![(2, 0)], odd.clone())
    );
    let odd = entry(&[16, 5, 10, 1, 65]);
    let (entries, unknown) = get(&[&[10, 1, 65, 16, 5]]);
    assert!(entries.is_empty() && unknown.len() >= odd.len());
    // An unknown value of a closed enum, which a later known one may replace.
    assert_eq!(get(&[&[8, 1, 16, 9]]), (vec![], entry(&[8, 1, 16, 9])));
    // Nothing wrong is accepted.
    for body in [&[8][..], &[0, 1], &[16, 5, 12], &[10, 9, 1]] {
        assert!(numbers(t, &entry(body)).is_err(), "{body:?}");
    }
}

#[test]
fn an_unusual_entry_may_lack_required_fields_as_others_may() {
    let f = |number, ty, label| FieldSpec::new(number, ty, label);
    let set = TableSet::new(
        &[
            vec![f(1, Type::Message(1), Label::Map)],
            vec![
                f(1, Type::Int32, Label::Optional),
                f(2, Type::Message(2), Label::Optional),
            ],
            vec![f(1, Type::Int32, Label::Required)],
        ]
        .map(|fields| MessageSpec { fields }),
    )
    .unwrap();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    for body in [&[8, 1, 18, 0][..], &[8, 1, 18, 0, 24, 9]] {
        let wire = entry(body);
        let parse = |partial| {
            let options = Options {
                partial,
                ..Options::default()
            };
            Message::parse(t, &wire, options).map(|m| {
                // SAFETY: the message is live.
                unsafe { encode::to_vec_partial(m.root(), t) }.unwrap()
            })
        };
        assert_eq!(parse(true), Ok(wire.clone()));
        assert_eq!(parse(false), Err(Failure::Incomplete));
    }
}

/// More entries than are searched one by one, with repeated keys, mixed with
/// unusual ones: the last one counts in every case.
#[test]
fn the_last_entry_counts() {
    let set = tables(Type::Uint32, Type::Enum);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut rng = Rng(3);
    for _ in 0..if cfg!(miri) { 5 } else { 3000 } {
        let mut model = HashMap::new();
        let mut wire = Vec::new();
        for _ in 0..rng.below(30) {
            let (key, value) = (rng.below(12) as u8, rng.pick(&[0, 1, 5]));
            let odd = rng.one_in(6);
            wire.extend(match rng.below(3) {
                0 => entry(&[16, value, 8, key]),
                _ if odd => entry(&[8, key, 24, 1, 16, value]),
                _ => entry(&[8, key, 16, value]),
            });
            if !odd || wire.ends_with(&[8, key]) {
                model.insert(u32::from(key), u32::from(value));
            }
        }
        let mut model: Vec<_> = model.into_iter().collect();
        model.sort_unstable();
        assert_eq!(numbers(t, &wire).unwrap().0, model, "{wire:02x?}");
    }
}

/// Encoded and parsed again without the help of the input.
#[test]
fn an_edited_map_is_written_without_repeated_keys() {
    let set = tables(Type::Uint32, Type::Uint32);
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let wire: Vec<u8> = (0..100).flat_map(|i| number_entry(i % 20, i)).collect();
    let mut message = Message::parse(t, &wire, Options::default()).unwrap();
    // SAFETY: nobody else uses the message.
    unsafe {
        assert_eq!(map::len::<u32, u32>(list(&message)), 20);
        let (_, m) = message.edit();
        encode::forget_input(m, t);
        let short: Vec<u8> = (80..100).flat_map(|i| number_entry(i % 20, i)).collect();
        assert_eq!(message.encode().unwrap(), short);
    }
}
