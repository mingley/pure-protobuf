//! Lists: random programs against `Vec`, for each type of element, and runs of
//! equal strings.
use super::*;
use crate::kernel::block::Header;
use crate::kernel::list;
use crate::kernel::node::{self, List, Node, Slot, Str};
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use crate::kernel::table::Field;
use std::fmt::Debug;

const BOOLS: u32 = 1;
const NUMS: u32 = 2;
const LONGS: u32 = 3;
const TEXTS: u32 = 4;
const KIDS: u32 = 5;
const CLOSED: u32 = 6;

pub(super) fn tables() -> TableSet {
    let f = |number, ty, label| FieldSpec::new(number, ty, label);
    let top = vec![
        f(BOOLS, Type::Bool, Label::Packed),
        f(NUMS, Type::Uint32, Label::Packed),
        f(LONGS, Type::Sint64, Label::Repeated),
        f(TEXTS, Type::String, Label::Repeated),
        f(KIDS, Type::Message(1), Label::Repeated),
        f(CLOSED, Type::Enum, Label::Packed).values(vec![0, 1, 2]),
    ];
    let kid = vec![f(1, Type::String, Label::Optional)];
    TableSet::new(&[top, kid].map(|fields| MessageSpec { fields })).unwrap()
}
fn field(t: &'static Table, number: u32) -> (Slot, &'static Field) {
    let index = t.find(number).unwrap();
    (Slot::of(t, index), &t.fields[index])
}

/// An element, and what the model keeps for it.
trait Element: Copy {
    type Own: Clone + PartialEq + Debug;
    fn make(rng: &mut Rng) -> Self::Own;
    fn zero() -> Self::Own;
    unsafe fn read(list: List, i: usize, f: &Field) -> Self::Own;
    unsafe fn set(h: *mut Header, list: *mut List, i: usize, v: &Self::Own, f: &Field);
    unsafe fn push(h: *mut Header, list: *mut List, v: &Self::Own, f: &Field);
}
macro_rules! numbers { ($($t:ident)*) => {$(
    impl Element for $t {
        type Own = $t;
        fn make(rng: &mut Rng) -> $t {
            let v = rng.next() >> rng.below(64);
            if size_of::<$t>() == 1 { (v & 1) as $t } else { v as $t }
        }
        fn zero() -> $t {
            0
        }
        unsafe fn read(list: List, i: usize, _: &Field) -> $t {
            unsafe { list::get(list, i) }
        }
        unsafe fn set(_: *mut Header, list: *mut List, i: usize, v: &$t, _: &Field) {
            unsafe { list::set(list, i, *v) }
        }
        unsafe fn push(h: *mut Header, list: *mut List, v: &$t, _: &Field) {
            unsafe { list::push::<$t>(h, list).write(*v) }
        }
    }
)*}}
numbers!(u8 u32 u64);
impl Element for Str {
    type Own = Vec<u8>;
    fn make(rng: &mut Rng) -> Vec<u8> {
        let len = rng.pick(&[0, 3, 3, 3, 3, 3, 20, 200]);
        vec![b'a' + rng.below(20) as u8; len]
    }
    fn zero() -> Vec<u8> {
        Vec::new()
    }
    unsafe fn read(list: List, i: usize, _: &Field) -> Vec<u8> {
        unsafe { list::string(list, i).to_vec() }
    }
    unsafe fn set(h: *mut Header, list: *mut List, i: usize, v: &Vec<u8>, _: &Field) {
        unsafe { list::set_string(h, list, i, v) }
    }
    unsafe fn push(h: *mut Header, list: *mut List, v: &Vec<u8>, _: &Field) {
        unsafe { list::push_string(h, list, v) }
    }
}
impl Element for *mut Node {
    type Own = Vec<u8>;
    fn make(rng: &mut Rng) -> Vec<u8> {
        Str::make(rng)
    }
    fn zero() -> Vec<u8> {
        Vec::new()
    }
    unsafe fn read(list: List, i: usize, f: &Field) -> Vec<u8> {
        unsafe {
            let m = list::get::<*mut Node>(list, i);
            node::bytes(m, Slot::of(f.table(), 0), b"").to_vec()
        }
    }
    unsafe fn set(h: *mut Header, list: *mut List, i: usize, v: &Vec<u8>, f: &Field) {
        unsafe {
            // Changed in place, or replaced by a message of its own.
            if v.len() < 10 {
                let m = list::message_mut(list, i);
                node::set_bytes(h, m, Slot::of(f.table(), 0), v);
            } else {
                list::set_message(h, list, i, own(v, f).give(h), f);
            }
        }
    }
    unsafe fn push(h: *mut Header, list: *mut List, v: &Vec<u8>, f: &Field) {
        unsafe {
            if v.len() < 10 {
                let m = list::push_new(h, list, f.table());
                node::set_bytes(h, m, Slot::of(f.table(), 0), v);
            } else {
                list::push_message(h, list, own(v, f).give(h));
            }
        }
    }
}
fn own(text: &[u8], f: &Field) -> Message {
    // SAFETY: a field of messages has a table. The message is unique.
    unsafe {
        let mut message = Message::new(f.table());
        let (h, m) = message.edit();
        node::set_bytes(h, m, Slot::of(f.table(), 0), text);
        message
    }
}

fn program<T: Element>(t: &'static Table, number: u32, rng: &mut Rng, steps: usize) {
    let (slot, f) = field(t, number);
    let mut all: Vec<(Message, Vec<T::Own>)> = vec![(Message::new(t), Vec::new())];
    for _ in 0..steps {
        let i = rng.below(all.len());
        let v = T::make(rng);
        match rng.below(16) {
            0 if all.len() < 4 => {
                let (m, model) = &all[i];
                let copy = if rng.one_in(2) {
                    m.clone()
                } else {
                    m.deep_clone()
                };
                all.push((copy, model.clone()));
                continue;
            }
            1 if all.len() > 1 => {
                all.swap_remove(i);
                continue;
            }
            2 => all[i].0.compact(),
            // Equal strings one after the other become a run here.
            3 | 4 => {
                let wire = all[i].0.encode().unwrap();
                let parts = cut(rng, &wire, 200);
                let options = Options::default();
                all[i].0 = match rng.below(3) {
                    0 => Message::parse(t, &wire, options),
                    1 => Message::parse_pinned(t, Bytes::from(wire), options),
                    _ => Message::parse_pinned(t, parts, options),
                }
                .unwrap();
            }
            _ => {}
        }
        let from = all[rng.below(all.len())].clone();
        let (message, model) = &mut all[i];
        if model.len() > 300 {
            (*message, *model) = (Message::new(t), Vec::new());
        }
        let (h, m) = message.edit();
        // SAFETY: the message is unique, and `T` is the type of the field.
        unsafe {
            let list = node::list_mut(m, slot);
            let len = model.len();
            match rng.below(12) {
                0 | 1 if len > 0 => {
                    let i = rng.below(len);
                    T::set(h, list, i, &v, f);
                    model[i] = v;
                }
                2 => {
                    let n = rng.below(len + 3);
                    list::truncate(h, list, n, f);
                    model.truncate(n);
                }
                3 => {
                    let n = rng.below(len + 20);
                    list::resize(h, list, n, f);
                    model.resize(n, T::zero());
                }
                4 if len > 0 => {
                    let (a, b) = (rng.below(len), rng.below(len));
                    list::swap(h, list, a, b, f);
                    model.swap(a, b);
                }
                5 => {
                    list::extend_field(h, list, node::list(from.0.root(), slot), f);
                    model.extend(from.1);
                }
                6 if len < 100 => {
                    list::extend_field(h, list, *list, f);
                    model.extend_from_within(..);
                }
                7 if rng.one_in(4) => {
                    list::clear(h, list, f);
                    model.clear();
                }
                8 => list::reserve(h, list, rng.below(50), f.kind.width()),
                _ => {
                    // Often many equal ones, for runs.
                    for _ in 0..rng.pick(&[1, 1, 20]) {
                        T::push(h, list, &v, f);
                        model.push(v.clone());
                    }
                }
            }
        }
        for (message, model) in &all {
            // SAFETY: the message is live.
            unsafe {
                let list = node::list(message.root(), slot);
                assert_eq!(list.len as usize, model.len());
                for (i, v) in model.iter().enumerate() {
                    assert_eq!(T::read(list, i, f), *v);
                }
            }
        }
    }
}

/// A program for one of the five fields.
pub(super) fn any(t: &'static Table, field: usize, rng: &mut Rng, steps: usize) {
    match field {
        0 => program::<u8>(t, BOOLS, rng, steps),
        1 => program::<u32>(t, NUMS, rng, steps),
        2 => program::<u64>(t, LONGS, rng, steps),
        3 => program::<Str>(t, TEXTS, rng, steps),
        _ => program::<*mut Node>(t, KIDS, rng, steps),
    }
}

#[test]
fn programs_agree_with_a_vector() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let (seeds, steps) = if cfg!(miri) { (2, 50) } else { (30, 500) };
    for seed in 0..seeds {
        let rng = &mut Rng(seed);
        scattered(seed % 2 == 1, || (0..5).for_each(|i| any(t, i, rng, steps)));
    }
}

/// Runs of every length around the limits, read in all ways.
#[test]
fn equal_strings_are_read_in_all_ways() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let (slot, f) = field(t, TEXTS);
    let mut rng = Rng(5);
    let mut runs = 0;
    for _ in 0..if cfg!(miri) { 4 } else { 400 } {
        let counts = [17, 16, 1, 15, 18, 40];
        let n = rng.pick(&counts[..if cfg!(miri) { 2 } else { 6 }]);
        let lengths = [0, 1, 5, 9, 14, 30, 126, 127, 128];
        let each = rng.pick(&lengths[..if cfg!(miri) { 4 } else { 9 }]);
        let mut want: Vec<Vec<u8>> = (0..n).map(|i| vec![b'a' + i as u8 % 26; each]).collect();
        if rng.one_in(2) {
            want.insert(rng.below(n + 1), b"other".to_vec());
        }
        if rng.one_in(3) {
            want.extend((0..16).map(|_| b"again".to_vec()));
        }
        let mut wire = Vec::new();
        for text in &want {
            wire.push(TEXTS as u8 * 8 + 2);
            super::schema::varint(&mut wire, text.len() as u64);
            wire.extend(text);
        }
        let mut rng2 = Rng(rng.next());
        parse_all(&mut rng, t, &wire, |mut m| {
            // SAFETY: the message is live, and not changed while it is read.
            unsafe {
                let list = node::list(m.root(), slot);
                runs += usize::from(list.is_run());
                assert!(list::strings(list).eq(want.iter().map(|v| &v[..])));
                assert!(
                    list::strings(list)
                        .rev()
                        .eq(want.iter().rev().map(|v| &v[..]))
                );
                let i = rng2.below(want.len());
                assert_eq!(list::strings(list).nth(i), Some(&want[i][..]));
                assert_eq!(list::strings(list).len(), want.len());
                let mut all = Vec::new();
                list::strings(list).for_each(|v| all.push(v.to_vec()));
                assert_eq!(all, want);
            }
            let old = m.clone();
            let mut want = want.clone();
            let (h, root) = m.edit();
            // SAFETY: the message is unique now.
            unsafe {
                let list = node::list_mut(root, slot);
                let (i, len) = (rng2.below(want.len()), want.len());
                match rng2.below(4) {
                    0 => list::set_string(h, list, i, b"new"),
                    1 => list::push_string(h, list, b"new"),
                    2 => list::truncate(h, list, i, f),
                    _ => list::swap(h, list, i, len - 1, f),
                }
                match () {
                    _ if (*list).len as usize > len => want.push(b"new".to_vec()),
                    _ if ((*list).len as usize) < len => want.truncate(i),
                    _ if list::string(*list, i) == b"new" => want[i] = b"new".to_vec(),
                    _ => want.swap(i, len - 1),
                }
                assert!(list::strings(*list).eq(want.iter().map(|v| &v[..])));
            }
            assert_eq!(old.encode().unwrap(), wire);
            let again = Message::parse(t, &m.encode().unwrap(), Options::default()).unwrap();
            // SAFETY: the message is live.
            let list = unsafe { node::list(again.root(), slot) };
            // SAFETY: as above.
            assert!(unsafe { list::strings(list) }.eq(want.iter().map(|v| &v[..])));
        })
        .unwrap();
    }
    assert!(runs > 0, "no list was a run");
}

/// Text that is wrong in one place, among many strings that are checked at once.
#[test]
fn wrong_text_is_found_in_every_place() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut rng = Rng(11);
    for _ in 0..if cfg!(miri) { 10 } else { 4000 } {
        let n = 1 + rng.below(40);
        let equal = rng.one_in(2);
        let mut wire = Vec::new();
        let mut valid = true;
        for _ in 0..n {
            let mut text = if equal {
                "aé€😀b".to_string()
            } else {
                "é".repeat(rng.below(20))
            };
            text.push('z');
            let mut text = text.into_bytes();
            if rng.one_in(n * 2) {
                // Also a character that is cut and goes on in the next string.
                match rng.below(3) {
                    0 => text[0] = 0xff,
                    1 => *text.last_mut().unwrap() = 0xc3,
                    _ => text[0] = 0x80,
                }
                valid = false;
            }
            wire.push(TEXTS as u8 * 8 + 2);
            wire.push(text.len() as u8);
            wire.extend(text);
        }
        let result = parse_all(&mut rng, t, &wire, |_| {});
        assert_eq!(result.is_ok(), valid, "{wire:02x?}");
    }
}

/// Packed numbers of all lengths, in every kind of input, and closed enums.
#[test]
fn packed_numbers_are_exact() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut rng = Rng(13);
    for _ in 0..if cfg!(miri) { 10 } else { 2000 } {
        let n = rng.pick(if cfg!(miri) {
            &[1, 17, 64]
        } else {
            &[0, 1, 7, 15, 16, 17, 31, 64, 100, 300]
        });
        let bits = rng.pick(&[1, 7, 14, 32]);
        let nums: Vec<u32> = (0..n).map(|_| rng.next() as u32 >> (32 - bits)).collect();
        let closed: Vec<u32> = (0..n)
            .map(|_| rng.below(if bits == 1 { 3 } else { 5 }) as u32)
            .collect();
        let mut wire = Vec::new();
        for (number, all) in [(NUMS, &nums), (CLOSED, &closed)] {
            let mut body = Vec::new();
            for &v in all {
                super::schema::varint(&mut body, v.into());
                // A longer form of the same number.
                if rng.one_in(50) {
                    *body.last_mut().unwrap() |= 0x80;
                    body.push(0);
                }
            }
            wire.push(number as u8 * 8 + 2);
            super::schema::varint(&mut wire, body.len() as u64);
            wire.extend(body);
        }
        parse_all(&mut rng, t, &wire, |m| {
            // SAFETY: the message is live.
            unsafe {
                let read = |number| {
                    let list = node::list(m.root(), field(t, number).0);
                    (0..list.len as usize)
                        .map(|i| list::get::<u32>(list, i))
                        .collect::<Vec<_>>()
                };
                assert_eq!(read(NUMS), nums);
                let known: Vec<_> = closed.iter().copied().filter(|&v| v < 3).collect();
                assert_eq!(read(CLOSED), known);
                let unknown: Vec<_> = node::unknown_runs(m.root()).collect();
                let others = closed.iter().filter(|&&v| v >= 3);
                let others: Vec<u8> = others.flat_map(|&v| [CLOSED as u8 * 8, v as u8]).collect();
                assert_eq!(unknown.concat(), others);
            }
        })
        .unwrap();
    }
}

/// Wide numbers, packed and one by one, and values that are too long.
#[test]
fn wide_numbers_are_exact() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut rng = Rng(17);
    for _ in 0..if cfg!(miri) { 12 } else { 3000 } {
        let n = rng.pick(if cfg!(miri) {
            &[1, 9, 40]
        } else {
            &[1, 8, 9, 17, 40, 100, 300]
        });
        let mostly_short = rng.one_in(2);
        let nums: Vec<u64> = (0..n)
            .map(|_| {
                let short = mostly_short && !rng.one_in(12);
                rng.next() >> if short { 58 } else { rng.below(64) }
            })
            .collect();
        let packed = rng.one_in(2);
        let bad = rng.one_in(5).then(|| rng.below(n));
        let mut body = Vec::new();
        for (i, &v) in nums.iter().enumerate() {
            if !packed {
                body.push(LONGS as u8 * 8);
            }
            super::schema::varint(&mut body, v << 1 ^ ((v as i64) >> 63) as u64);
            if bad == Some(i) {
                *body.last_mut().unwrap() |= 0x80;
                body.extend([0x80; 10]);
                body.push(0);
            }
        }
        let mut wire = body;
        if packed {
            let body = std::mem::take(&mut wire);
            wire.push(LONGS as u8 * 8 + 2);
            super::schema::varint(&mut wire, body.len() as u64);
            wire.extend(body);
        }
        let result = parse_all(&mut rng, t, &wire, |m| {
            // SAFETY: the message is live.
            let list = unsafe { node::list(m.root(), field(t, LONGS).0) };
            // SAFETY: as above.
            assert_eq!(unsafe { list.as_slice::<u64>() }, nums);
        });
        assert_eq!(result.is_err(), bad.is_some(), "{wire:02x?}");
    }
}

/// A list that lives long and changes often does not grow.
#[test]
fn memory_of_a_changing_list_is_bounded() {
    let set = tables();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let steps = if cfg!(miri) { 200 } else { 100_000 };
    for number in [NUMS, TEXTS, KIDS] {
        let (slot, f) = field(t, number);
        let mut message = Message::new(t);
        let mut most = 0;
        for i in 0..steps {
            let (h, m) = message.edit();
            // SAFETY: the message is unique, and the kinds fit.
            unsafe {
                let list = node::list_mut(m, slot);
                match number {
                    NUMS => list::push::<u32>(h, list).write(i),
                    TEXTS => list::push_string(h, list, &[b'x'; 40]),
                    _ => <*mut Node>::push(h, list, &vec![b'x'; 40], f),
                }
                if (*list).len == 50 {
                    list::truncate(h, list, i as usize % 40, f);
                }
            }
            most = most.max(message.held());
        }
        assert!(most < 64 << 10, "field {number} holds {most}");
    }
}

/// The writer looks at eight numbers at once, and has another way for long lists.
#[test]
fn packed_lists_of_every_kind_and_length_are_written() {
    use super::schema::varint;
    // How each type turns a random number into one on the wire.
    type Value = fn(u64) -> u64;
    let kinds: [(Type, Value); 7] = [
        (Type::Uint64, |v| v),
        (Type::Int64, |v| v),
        (Type::Sint64, |v| v),
        (Type::Uint32, |v| v & 0xffff_ffff),
        (Type::Int32, |v| v as i32 as u64),
        (Type::Sint32, |v| v & 0xffff_ffff),
        (Type::Bool, |v| v & 1),
    ];
    let fields = (1..).zip(&kinds);
    let fields = fields.map(|(i, kind)| FieldSpec::new(i, kind.0, Label::Packed));
    let fields = fields.collect();
    let set = TableSet::new(&[MessageSpec { fields }]).unwrap();
    // SAFETY: every message is dropped before the set.
    let t = unsafe { set.get(0) };
    let mut rng = Rng(21);
    for _ in 0..if cfg!(miri) { 20 } else { 3000 } {
        let n = rng.pick(&[1, 2, 7, 8, 9, 15, 16, 17, 24, 40]);
        let bits = rng.pick(&[1, 7, 8, 14, 15, 28, 32, 56, 63, 64]);
        let mut wire = Vec::new();
        for (i, kind) in kinds.iter().enumerate() {
            let mut body = Vec::new();
            for _ in 0..n {
                // Some are shorter than the others.
                let bits = if rng.one_in(3) { 5.min(bits) } else { bits };
                varint(&mut body, kind.1(rng.next() >> (64 - bits)));
            }
            wire.push(i as u8 * 8 + 10);
            varint(&mut wire, body.len() as u64);
            wire.extend(body);
        }
        let mut message = Message::parse(t, &wire, Options::default()).unwrap();
        let (_, m) = message.edit();
        // SAFETY: the message is unique.
        unsafe {
            assert!(!(*m).src.is_null());
            crate::kernel::encode::forget_input(m, t);
        }
        assert!(message.encode().unwrap() == wire, "{n} of {bits} bits");
    }
}

/// Space for too many strings after a run panics, as for any other list.
#[test]
#[should_panic(expected = "list is too long")]
fn no_run_gets_space_for_too_many_strings() {
    let set = tables();
    // SAFETY: the message goes first.
    let t = unsafe { set.get(0) };
    let wire = [0x22, 1, b'a'].repeat(20);
    let mut message = Message::parse(t, &wire, Options::default()).unwrap();
    let (h, m) = message.edit();
    // SAFETY: the message is unique.
    unsafe { list::reserve(h, node::list_mut(m, field(t, TEXTS).0), usize::MAX - 5, 16) };
}
