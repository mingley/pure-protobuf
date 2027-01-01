//! Tables and encoders in the form that a generator writes.
use super::*;
use crate::kernel::encode::{self, append, encoded_len, to_segments};
use crate::kernel::node::{self, List, Node, Slot, Str, UNKNOWN};
use crate::kernel::output::{Out, ROOM, put_tag, put_varint};
use crate::kernel::owned::{Describe, Owned};
use crate::kernel::spec::{FieldSpec, Label, MessageSpec, TableSet, Type};
use crate::kernel::table::{
    Entry, EnumValues, Field, Kind, Layout, Tag, choose_hash, second_level,
};
use std::mem::offset_of;

#[repr(C)]
struct TreeData {
    node: Node,
    name: Str,
    kids: List,
    scores: List,
    /// `count` or `size`.
    one: u64,
    id: i32,
    color: i32,
}
/// What `choose_hash` returns for these fields. A test checks it.
const HASH: (u32, u32) = (1_359_758_873, 31);
static COLORS: EnumValues = EnumValues::new(0b111, &[-5, 1000]);
static FIELDS: [Field; 7] = [
    Field::new(1, Kind::Str, offset_of!(TreeData, name)),
    Field::new(2, Kind::V32, offset_of!(TreeData, id)).with(Field::SIGNED | Field::IMPLICIT),
    Field::new(3, Kind::Msg, offset_of!(TreeData, kids))
        .with(Field::REPEATED)
        .message(&TREE),
    Field::new(4, Kind::V32, offset_of!(TreeData, one)).oneof(1 << 6, &[]),
    Field::new(5, Kind::F64, offset_of!(TreeData, scores)).with(Field::REPEATED | Field::PACKED),
    Field::new(20, Kind::Enum, offset_of!(TreeData, color)).values(&COLORS),
    Field::new(300, Kind::F64, offset_of!(TreeData, one)).oneof(1 << 3, &[]),
];
static SECOND: [Entry; 2] = second_level(&FIELDS, 0, HASH.0, HASH.1);
// SAFETY: the offsets are those of the struct, and the encoder is for it.
static TREE: Table = unsafe {
    Table::new(Layout {
        size: size_of::<TreeData>(),
        fields: &FIELDS,
        second: &SECOND,
        mul: HASH.0,
        shift: HASH.1,
        encode: write_tree,
        ..Layout::EMPTY
    })
};

/// SAFETY: this is the contract of `EncodeFn`. A field is read when its bit is
/// set, and `need` comes before every write.
unsafe fn write_tree(
    m: *const Node,
    t: &'static Table,
    p: *mut u8,
    w: &mut Out,
    depth: usize,
) -> *mut u8 {
    unsafe {
        let has = (*m).has;
        let d = m.cast::<TreeData>();
        let mut p = w.need(p, ROOM);
        if has & 1 != 0 {
            p = w.string(
                p,
                const { Tag::new(1, 2) },
                &raw const (*d).name,
                ROOM,
                depth,
            );
        }
        if has & 2 != 0 && (*d).id != 0 {
            p = put_tag(p, const { Tag::new(2, 0) });
            p = put_varint(p, (*d).id as i64 as u64);
        }
        if has & 4 != 0 {
            for &kid in (*d).kids.as_slice::<*const Node>() {
                let tag = const { Tag::new(3, 2) };
                p = encode::message(kid, t, write_tree, tag, p, w, ROOM, depth);
                if w.failed() {
                    return p;
                }
            }
        }
        if has & 8 != 0 {
            p = put_tag(p, const { Tag::new(4, 0) });
            p = put_varint(p, (&raw const (*d).one).cast::<u32>().read().into());
        }
        if has & 16 != 0 {
            p = w.need(p, ROOM);
            p = encode::repeated(p, &FIELDS[4], &raw const (*d).scores, w, ROOM, depth);
        }
        if has & 32 != 0 {
            p = put_tag(p, const { Tag::new(20, 0) });
            p = put_varint(p, (*d).color as i64 as u64);
        }
        if has & 64 != 0 {
            p = put_tag(p, const { Tag::new(300, 1) });
            p.cast::<[u8; 8]>().write((*d).one.to_le_bytes());
            p = p.add(8);
        }
        if has & UNKNOWN != 0 {
            p = w.unknown(p, m, ROOM, depth);
        }
        p
    }
}

/// The same type, described while the program runs.
fn described() -> TableSet {
    let f = FieldSpec::new;
    let fields = vec![
        f(1, Type::String, Label::Optional),
        f(2, Type::Int32, Label::Implicit),
        f(3, Type::Message(0), Label::Repeated),
        f(4, Type::Uint32, Label::Optional).oneof(0),
        f(5, Type::Double, Label::Packed),
        f(20, Type::Enum, Label::Optional).values(vec![0, 1, 2, -5, 1000]),
        f(300, Type::Fixed64, Label::Optional).oneof(0),
    ];
    TableSet::new(&[MessageSpec { fields }]).unwrap()
}

#[test]
fn hash_constants_are_those_of_the_generator() {
    assert_eq!(choose_hash(&FIELDS, 0), HASH);
}

/// A handle that is one pointer, like those of generated code.
#[derive(Clone)]
struct Tree;
// SAFETY: always the same table, which describes `TreeData`.
unsafe impl Describe for Tree {
    fn table(&self) -> &'static Table {
        &TREE
    }
}

#[test]
fn a_static_table_works_like_a_described_one() {
    assert_eq!(size_of::<Owned<Tree>>(), size_of::<usize>() + 16);
    let set = described();
    // SAFETY: every message is dropped before the set.
    let other = unsafe { set.get(0) };
    let mut rng = Rng(9);
    let mut wire: Vec<Vec<u8>> = vec![vec![]];
    for _ in 0..if cfg!(miri) { 60 } else { 5000 } {
        let long = vec![b'k'; rng.pick(&[1, 20, 130, 3000])];
        let mut out = rng.pick_from(&wire).clone();
        match rng.below(9) {
            0 => out.extend([0x0a, 2, b'h', b'i']),
            1 => {
                out.extend([0x0a, long.len() as u8 | 128, (long.len() >> 7) as u8]);
                out.extend(long);
            }
            2 => out.extend([0x10, rng.below(3) as u8]),
            3 => {
                let kid = rng.pick_from(&wire);
                if kid.len() < 1 << 14 {
                    out.extend([0x1a, kid.len() as u8 | 128, (kid.len() >> 7) as u8]);
                    out.extend(kid);
                }
            }
            4 => out.extend([0x20, 9]),
            5 => out.extend([0x2a, 8, 1, 2, 3, 4, 5, 6, 7, 8]),
            // Known and unknown values of the enum.
            6 => out.extend([0xa0, 1, rng.below(6) as u8]),
            7 => out.extend([0xe1, 0x12, 1, 2, 3, 4, 5, 6, 7, 8]),
            _ => out.extend([0xfa, 1, 0]),
        }
        let mut a = Owned::parse(Tree, &out, Options::default()).unwrap();
        let mut b = Message::parse(other, &out, Options::default()).unwrap();
        // SAFETY: both roots are live.
        unsafe {
            // Input with a field that came twice is not copied.
            let (a, b) = ((*a.root()).src, (*b.root()).src);
            assert_eq!(a.is_null(), b.is_null());
        }
        let ((_, m), (_, n)) = (a.edit(), b.edit());
        // SAFETY: both are unique.
        unsafe {
            encode::forget_input(m, &TREE);
            encode::forget_input(n, other);
            let bytes = a.encode().unwrap();
            assert!(bytes == b.encode().unwrap(), "{out:02x?}");
            assert_eq!(encoded_len(m, &TREE), Ok(bytes.len()));
            // A prefix that is filled in later.
            let mut buffer = Vec::with_capacity(rng.below(5000));
            buffer.extend([7; 5]);
            append(m, &TREE, &mut buffer).unwrap();
            assert!(buffer[..5] == [7; 5] && buffer[5..] == bytes);
            let segments = to_segments(m, &TREE, 100).unwrap();
            assert_eq!(segments.len(), bytes.len());
            let parts: Vec<&[u8]> = segments.iter().collect();
            assert!(parts.iter().all(|part| !part.is_empty()));
            assert!(parts.concat() == bytes);
        }
        wire.push(out);
    }
}

#[test]
fn accessors_read_and_write_a_struct() {
    const ID: Slot = Slot::new(offset_of!(TreeData, id), 1);
    const KIDS: Slot = Slot::new(offset_of!(TreeData, kids), 2);
    const COUNT: Slot = Slot::new(offset_of!(TreeData, one), 3);
    const SIZE: Slot = Slot::new(offset_of!(TreeData, one), 6);
    let mut message = Owned::new(Tree);
    let (h, m) = message.edit();
    // SAFETY: `message` is unique, and the types are those of the fields.
    unsafe {
        assert_eq!(node::get(m, ID, 0i32), 0);
        assert_eq!(node::get(node::child(node::unset(), KIDS), ID, 3i32), 3);
        node::set(m, ID, 5i32);
        node::select(h, m, &FIELDS[3], &TREE);
        node::set(m, COUNT, 6u32);
        assert_eq!(node::get(m, COUNT, 0u32), 6);
        node::select(h, m, &FIELDS[6], &TREE);
        node::set(m, SIZE, 1.5f64);
        assert!(!node::has(m, 3));
        assert_eq!(node::get(m, SIZE, 0f64), 1.5);
        node::clear(h, m, 6, &TREE);
        let kids = node::list_mut(m, KIDS);
        for i in 1..=3 {
            let kid = node::new_node(h, &TREE);
            node::set(kid, ID, i);
            node::push::<*mut Node>(h, kids).write(kid);
        }
        assert_eq!(node::list(m, KIDS).as_slice::<*const Node>().len(), 3);
    }
    let want = [
        0x10, 5, 0x1a, 2, 0x10, 1, 0x1a, 2, 0x10, 2, 0x1a, 2, 0x10, 3,
    ];
    assert_eq!(message.encode().unwrap(), want);
}

/// At the depth limit no child is written, and none may use up the space that the
/// encoder has for what follows. Nothing stops between two fields here.
#[test]
fn children_that_are_too_deep_take_no_space() {
    unsafe fn write(
        m: *const Node,
        t: &'static Table,
        mut p: *mut u8,
        w: &mut Out,
        depth: usize,
    ) -> *mut u8 {
        // SAFETY: this is the contract of `EncodeFn`.
        unsafe {
            let room = encode::space(t.fields);
            p = w.need(p, room);
            for (i, f) in t.fields.iter().enumerate() {
                if node::has(m, i) {
                    p = encode::field(p, m, f, w, room, depth);
                }
                assert!(w.failed() || w.need(p, ROOM) == p);
            }
            p
        }
    }
    // Tags of five bytes, which are in no table.
    const COUNT: usize = 20;
    static CHILDREN: [Field; COUNT] = {
        let mut fields = [Field::new(1, Kind::Msg, 0); COUNT];
        let mut i = 0;
        while i < COUNT {
            let kind = if i % 2 == 0 { Kind::Msg } else { Kind::V64 };
            let f = Field::new((1 << 28) + i as u32, kind, size_of::<Node>() + i * 8);
            fields[i] = if i % 2 == 0 { f.message(&WIDE) } else { f };
            i += 1;
        }
        fields
    };
    // SAFETY: the offsets are those of the struct, and the encoder is for it.
    static WIDE: Table = unsafe {
        Table::new(Layout {
            size: size_of::<Node>() + COUNT * 8,
            fields: &CHILDREN,
            encode: write,
            ..Layout::EMPTY
        })
    };
    let mut message = Message::new(&WIDE);
    let (h, mut m) = message.edit();
    // SAFETY: the message is unique, and the slots are those of the fields.
    unsafe {
        for _ in 0..crate::kernel::DEPTH + 1 {
            let mut first = m;
            for i in (0..COUNT).rev() {
                let slot = Slot::of(&WIDE, i);
                if i % 2 == 0 {
                    first = node::child_mut(h, m, slot, &WIDE);
                } else {
                    node::set(m, slot, u64::MAX);
                }
            }
            m = first;
        }
        for start in 0..40 {
            let mut buffer = vec![1; start];
            let result = append(message.root(), &WIDE, &mut buffer);
            assert_eq!(result, Err(Failure::Depth));
            assert_eq!(buffer, vec![1; start]);
        }
    }
}
