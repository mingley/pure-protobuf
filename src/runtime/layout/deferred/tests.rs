use super::super::copy_msg;
use super::*;
use crate::runtime::encode::{ROOT_BUDGET, encode_msg, message_len};
use crate::runtime::{StringView, compare, kernel_array_push, map::kernel_map_insert};
use FieldType::*;

const CHILD: u32 = 4;
const TEXTS: u32 = 3;
const ENTRIES: u32 = 7;
const GROUP: u32 = 8;
const NUMBERS: [u32; 2] = [11, 12];

struct Schema {
    table: *mut MiniTable,
    entry: *mut MiniTable,
}

impl Schema {
    fn new() -> Self {
        let field = |number, ty| MiniField {
            number,
            ty,
            repeated: false,
            packed: false,
            proto3_singular: false,
            required: false,
            is_map: false,
            sub: MiniTablePtr::dangling(),
            closed_enum: None,
            oneof_group: 0,
        };
        let entry = MiniTable::new(vec![field(1, String), field(2, Int32)], true, false).planned();
        let entry = Box::into_raw(Box::new(entry));
        let table = Box::into_raw(Box::<MiniTable>::new_uninit()).cast::<MiniTable>();
        let own = MiniTablePtr(table);
        let implicit = |f| MiniField {
            proto3_singular: true,
            ..f
        };
        let repeated = |f| MiniField {
            repeated: true,
            ..f
        };
        let oneof = |f| MiniField {
            oneof_group: 1,
            ..f
        };
        let mut fields = vec![
            field(1, Int32),
            field(2, String),
            implicit(field(3, String)),
            repeated(field(4, String)),
            MiniField {
                sub: own,
                ..field(5, Message)
            },
            oneof(field(6, Int32)),
            oneof(field(7, String)),
            MiniField {
                sub: MiniTablePtr(entry),
                is_map: true,
                ..field(8, Message)
            },
            MiniField {
                sub: own,
                ..field(9, Group)
            },
            field(10, SInt64),
            implicit(field(11, Float)),
            repeated(field(12, Int32)),
            MiniField {
                packed: true,
                ..repeated(field(13, Int32))
            },
        ];
        // More singular fields than one message can record as edits, some
        // of them with long tags and past the reach of a frame lookup.
        fields.extend((20..26).map(|n| implicit(field(n, Fixed32))));
        fields.extend((1000..1004).map(|n| field(n, Bytes)));
        // SAFETY: the box has room for the table, whose address its own
        // child fields already use.
        unsafe { table.write(MiniTable::new(fields, false, false).planned()) };
        Self { table, entry }
    }

    fn message(&self, arena: &Arena) -> MessagePtr<()> {
        at(arena.alloc_msg(MiniTablePtr(self.table)))
    }

    fn fields(&self) -> &[MiniField] {
        // SAFETY: initialized above and freed on drop.
        unsafe { &(*self.table).fields }
    }
}

impl Drop for Schema {
    fn drop(&mut self) {
        // SAFETY: the tests drop their messages first.
        unsafe {
            drop(Box::from_raw(self.table));
            drop(Box::from_raw(self.entry));
        }
    }
}

fn at(raw: *mut MsgData) -> MessagePtr<()> {
    MessagePtr::at(raw)
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) as u32) % n
    }

    fn text(&mut self) -> Vec<u8> {
        let len = [0, 1, 5, 14, 15, 40, 300][self.below(7) as usize];
        vec![b'a' + self.below(26) as u8; len]
    }
}

fn encoded(message: MessagePtr<()>) -> Vec<u8> {
    let mut out = Vec::new();
    encode_msg(message.raw, &mut out, ROOT_BUDGET).unwrap();
    assert_eq!(
        message_len(message.raw, ROOT_BUDGET).unwrap(),
        out.len() as u64
    );
    out
}

/// One mutation, made in the same way to each message in turn.
#[derive(Clone, Debug)]
enum Op {
    Int(u32, i32),
    Text(u32, Vec<u8>),
    Clear(u32),
    ClearAll,
    // Through `child_mut` first, or through the general path.
    Child(u32, bool, Box<Op>),
    PushText(Vec<u8>),
    PushInt(u32, i32),
    Insert(u8, i32),
    // Parse on top of the current contents.
    Merge(Vec<u8>),
}

impl Op {
    fn random(rng: &mut Rng, fields: &[MiniField]) -> Self {
        match rng.below(13) {
            0 => Self::PushText(rng.text()),
            1 => Self::PushInt(NUMBERS[rng.below(2) as usize], rng.below(1 << 20) as i32),
            2 => {
                let field = [CHILD, GROUP][rng.below(2) as usize];
                Self::Child(
                    field,
                    rng.below(2) == 0,
                    Box::new(Self::random(rng, fields)),
                )
            }
            12 => Self::Insert(b'a' + rng.below(4) as u8, rng.below(300) as i32),
            3 | 4 => Self::Clear(rng.below(fields.len() as u32)),
            5 if rng.below(8) == 0 => Self::ClearAll,
            _ => loop {
                let index = rng.below(fields.len() as u32);
                let field = &fields[index as usize];
                match field.ty {
                    String | Bytes if !field.repeated => {
                        return Self::Text(index, rng.text());
                    }
                    Int32 | SInt64 | Float | Fixed32 if !field.repeated => {
                        let value = rng.below(3) * rng.below(1 << 24);
                        return Self::Int(index, value as i32);
                    }
                    _ => {}
                }
            },
        }
    }

    fn apply(&self, to: MessagePtr<()>, arena: &Arena, fields: &[MiniField]) {
        // SAFETY: the caller owns the message and its arena, and the fields
        // have the types that each accessor expects.
        unsafe {
            match self {
                Self::Int(i, value) => match fields[*i as usize].ty {
                    SInt64 => to.set_base_field_i64_at_index(*i, i64::from(*value) << 20),
                    Float => to.set_base_field_f32_at_index(*i, *value as f32),
                    Fixed32 => to.set_base_field_u32_at_index(*i, *value as u32),
                    _ => to.set_base_field_i32_at_index(*i, *value),
                },
                Self::Text(i, value) => {
                    to.set_base_field_string_at_index(*i, value.as_slice().into());
                }
                Self::Clear(i) => to.clear_field_at_index(*i),
                Self::ClearAll => to.clear(),
                Self::Child(i, direct, op) => {
                    let mt = MiniTablePtr((*to.raw).mt.0);
                    if let FieldSlots::Deferred(frame) = &mut to.local_mut().slots {
                        if let Some(child) =
                            direct.then(|| frame.child_mut(*i, mt, arena)).flatten()
                        {
                            return op.apply(at(child), arena, fields);
                        }
                    }
                    to.settle_for(*i, arena);
                    let child = to.get_message_at_index::<()>(*i).unwrap_or_else(|| {
                        let child = at(arena.alloc_msg(mt));
                        to.set_base_field_message_at_index(*i, child);
                        child
                    });
                    op.apply(child, arena, fields);
                }
                Self::PushText(value) => {
                    let array = to.get_or_create_mutable_array_at_index(TEXTS, arena);
                    let value = crate::ProtoBytes::from(value.as_slice());
                    kernel_array_push(array.unwrap(), value, Some(arena), None);
                }
                Self::PushInt(i, value) => {
                    let array = to.get_or_create_mutable_array_at_index(*i, arena);
                    kernel_array_push(array.unwrap(), *value, Some(arena), None);
                }
                Self::Insert(key, value) => {
                    let map = to.get_or_create_mutable_map_at_index(ENTRIES, arena);
                    let key = crate::ProtoString::from((*key as char).to_string());
                    kernel_map_insert(map.unwrap(), key, *value, Some(arena), None);
                }
                Self::Merge(wire) => {
                    decode::parse_into(to.raw, wire, arena, false, 0).unwrap();
                }
            }
        }
    }
}

fn check_getters(left: MessagePtr<()>, right: MessagePtr<()>, index: u32, field: &MiniField) {
    if field.repeated || field.is_map {
        // The encoded field covers its order, length and values.
        let only = |message: MessagePtr<()>| {
            let mut out = Vec::new();
            crate::runtime::encode::encode_slot(field, message.slot(index), &mut out);
            out
        };
        assert_eq!(only(left), only(right));
        return;
    }
    let ty = field.ty;
    let missing = StringView::from(b"default");
    // SAFETY: both messages are live and share a schema.
    unsafe {
        assert_eq!(
            left.has_field_at_index(index),
            right.has_field_at_index(index)
        );
        match ty {
            String | Bytes => {
                let (a, b) = (
                    left.get_string_at_index(index, missing),
                    right.get_string_at_index(index, missing),
                );
                assert_eq!(a.as_ref(), b.as_ref());
            }
            Int32 => assert_eq!(
                left.get_i32_at_index(index, -1),
                right.get_i32_at_index(index, -1)
            ),
            SInt64 => assert_eq!(
                left.get_i64_at_index(index, -1),
                right.get_i64_at_index(index, -1)
            ),
            Float => assert_eq!(
                left.get_f32_at_index(index, -1.),
                right.get_f32_at_index(index, -1.)
            ),
            Fixed32 => assert_eq!(
                left.get_u32_at_index(index, 9),
                right.get_u32_at_index(index, 9)
            ),
            _ => {
                let a = left.get_message_at_index::<()>(index).map(encoded);
                assert_eq!(a, right.get_message_at_index::<()>(index).map(encoded));
            }
        }
    }
}

/// A canonical frame for a message built from random operations. A frame
/// never contains a oneof, which the edits below do cover.
fn frame(schema: &Schema, rng: &mut Rng) -> Vec<u8> {
    loop {
        let wire = random_wire(schema, rng);
        if passes(MiniTablePtr(schema.table), &wire) {
            return wire;
        }
    }
}

fn random_wire(schema: &Schema, rng: &mut Rng) -> Vec<u8> {
    let arena = Arena::new();
    let message = schema.message(&arena);
    for _ in 0..rng.below(16) {
        Op::random(rng, schema.fields()).apply(message, &arena, schema.fields());
    }
    if rng.below(2) == 0 {
        // Map entries, which the setters above do not cover.
        let entry = |key: u8, value| [66, 5, 10, 1, key, 16, value];
        let wire = [entry(b'a', 1), entry(b'b', 2)].concat();
        Op::Merge(wire).apply(message, &arena, schema.fields());
    }
    encoded(message)
}

fn open(schema: &Schema, arena: &Arena, wire: &[u8]) -> MessagePtr<()> {
    let table = MiniTablePtr(schema.table);
    assert!(passes(table, wire));
    let message = schema.message(arena);
    let frame = match Short::new(wire, u16::MAX, 0) {
        Some(short) if wire.len() % 2 == 0 => Deferred::short(table, &short),
        _ => Deferred::new(table, wire.into()),
    };
    message.local_mut().slots = FieldSlots::Deferred(frame);
    message
}

fn tree(schema: &Schema, arena: &Arena, wire: &[u8]) -> MessagePtr<()> {
    let message = schema.message(arena);
    decode::parse_into(message.raw, wire, arena, false, 0).unwrap();
    message
}

/// Whether the check accepts this input. It must keep exactly these bytes,
/// and nothing of an input that it refuses.
fn passes(table: MiniTablePtr, bytes: &[u8]) -> bool {
    let mut wire = canonical::Wire::new(None);
    let passed = canonical::verify(table, bytes, &mut wire).is_some();
    assert_eq!(
        wire.as_ref().map(canonical::Frame::bytes),
        passed.then_some(bytes)
    );
    passed
}

#[test]
fn edits_of_a_frame_match_edits_of_its_tree() {
    let schema = Schema::new();
    let fields = schema.fields();
    let rounds = if cfg!(miri) { 60 } else { 20_000 };
    let mut open_at_end = 0;
    for seed in 1..=rounds {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        let wire = frame(&schema, &mut rng);
        let (mut a, mut b) = (Arena::new(), Arena::new());
        let mut left = open(&schema, &a, &wire);
        let mut right = tree(&schema, &b, &wire);
        for _ in 0..rng.below(14) {
            match rng.below(16) {
                0..=8 => {
                    let op = Op::random(&mut rng, fields);
                    op.apply(left, &a, fields);
                    op.apply(right, &b, fields);
                }
                9 | 10 => {
                    let index = rng.below(fields.len() as u32);
                    check_getters(left, right, index, &fields[index as usize]);
                }
                11 => {
                    let op = Op::Merge(frame(&schema, &mut rng));
                    op.apply(left, &a, fields);
                    op.apply(right, &b, fields);
                }
                12 => {
                    // Continue with copies and release the originals.
                    let (x, y) = (Arena::new(), Arena::new());
                    let (l, r) = (schema.message(&x), schema.message(&y));
                    copy_msg(l.raw, left.raw, &x);
                    copy_msg(r.raw, right.raw, &y);
                    (a, b, left, right) = (x, y, l, r);
                }
                13 => {
                    // Copy over a message in either state.
                    let other = frame(&schema, &mut rng);
                    let source = Arena::new();
                    let from = if rng.below(2) == 0 {
                        open(&schema, &source, &other)
                    } else {
                        tree(&schema, &source, &other)
                    };
                    copy_msg(left.raw, from.raw, &a);
                    copy_msg(right.raw, from.raw, &b);
                }
                14 => {
                    // Adopt the whole message as a child of another frame.
                    let index = [CHILD, GROUP][rng.below(2) as usize];
                    let other = frame(&schema, &mut rng);
                    for (message, arena) in [(&mut left, &mut a), (&mut right, &mut b)] {
                        let next = Arena::new();
                        let parent = open(&schema, &next, &other);
                        // SAFETY: the donor is only used through its parent.
                        unsafe {
                            next.fuse(arena);
                            parent.set_base_field_message_at_index(index, *message);
                        }
                        *message = parent;
                        *arena = next;
                    }
                }
                _ => {
                    assert!(
                        compare::messages::<true>(
                            left.local(),
                            right.local(),
                            crate::RECURSION_LIMIT
                        ),
                        "seed {seed} {wire:?}\n{:?}\n{:?}\n{:?}",
                        encoded(left),
                        left.local(),
                        right.local()
                    );
                }
            }
            if rng.below(3) == 0 {
                assert_eq!(encoded(left), encoded(right), "seed {seed}");
            }
        }
        open_at_end += u32::from(left.local().deferred().is_some());
        assert_eq!(encoded(left), encoded(right), "seed {seed}");
        for (i, field) in fields.iter().enumerate() {
            check_getters(left, right, i as u32, field);
        }
        assert_eq!(encoded(left), encoded(right), "seed {seed}");
        assert!(compare::messages::<true>(
            left.local(),
            right.local(),
            crate::RECURSION_LIMIT
        ));
    }
    // Both representations have to stay covered.
    assert!(open_at_end > rounds as u32 / 10 && open_at_end < rounds as u32 * 9 / 10);
}

#[test]
fn concurrent_readers_agree_on_one_tree() {
    struct Shared(MessagePtr<()>);
    // SAFETY: the threads below only read, as for a generated view.
    unsafe impl Sync for Shared {}
    let schema = Schema::new();
    let arena = Arena::new();
    let texts = [b"\x22\x0a0123456789".as_slice(); 4].concat();
    let message = open(&schema, &arena, &texts);
    // SAFETY: this test owns the message.
    unsafe { message.set_base_field_string_at_index(1, b"a value too long for a slot".into()) };
    // SAFETY: as above. The view stays valid while a reader builds the tree.
    let text = unsafe { message.get_string_at_index(1, StringView::empty()).as_ref() };
    let shared = &Shared(message);
    let arrays: Vec<usize> = std::thread::scope(|scope| {
        let read = move || {
            // SAFETY: a shared read of a live message.
            let array = unsafe { shared.0.get_array_at_index(TEXTS) };
            array.unwrap().addr()
        };
        let threads: Vec<_> = (0..4).map(|_| scope.spawn(read)).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(arrays.iter().all(|a| *a == arrays[0]));
    assert_eq!(text, b"a value too long for a slot");
    assert_eq!(
        encoded(message),
        [b"\x12\x1ba value too long for a slot", &*texts].concat()
    );
}

#[test]
fn readers_of_one_child_share_it_and_edits_replace_it() {
    let schema = Schema::new();
    let arena = Arena::new();
    let child = [b"\x12\x24", [b'x'; 36].as_slice()].concat();
    let wire = [&[8, 1, 42, child.len() as u8], child.as_slice(), &[80, 2]].concat();
    let message = open(&schema, &arena, &wire);
    // SAFETY: the test owns this live message and its arena.
    unsafe {
        let read = || message.get_message_at_index::<()>(CHILD).unwrap();
        let first = read();
        assert_eq!(first.raw, read().raw);
        assert_eq!(encoded(first), child);
        // Neither the message nor its larger child has slots yet.
        assert!(message.local().deferred().is_some());
        assert!(first.local().deferred().is_some());
        message.settle_for(CHILD, &arena);
        let edited = read();
        edited.set_base_field_i32_at_index(0, 7);
        assert_eq!(read().get_i32_at_index(0, 0), 7);
        // The tree that another reader builds has the same child.
        assert!(message.get_array_at_index(TEXTS).is_none());
        assert_eq!(message.data().slots.len(), schema.fields().len());
        assert_eq!(read().raw, edited.raw);
    }
    let expected = [
        &[8, 1, 42, child.len() as u8 + 2, 8, 7],
        child.as_slice(),
        &[80, 2],
    ]
    .concat();
    assert_eq!(encoded(message), expected);
}

#[test]
fn a_child_opens_at_its_place_in_the_frame() {
    let schema = Schema::new();
    let table = MiniTablePtr(schema.table);
    let arena = Arena::new();
    let child_mut = |message: MessagePtr<()>, index| {
        let FieldSlots::Deferred(frame) = &mut message.local_mut().slots else {
            panic!("the message has slots");
        };
        frame.child_mut(index, table, &arena).map(at)
    };
    // Fields 1, 5 (a message), 9 (a group) and 10, with each child both
    // present and absent.
    for (child, group) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut wire = vec![8, 1];
        let mut expected = wire.clone();
        if child {
            wire.extend([42, 2, 8, 3]);
        }
        expected.extend([42, 2, 8, 7]);
        if group {
            wire.extend([75, 8, 4, 76]);
        }
        expected.extend([75, 8, 6, 76]);
        wire.extend([80, 2]);
        expected.extend([80, 2]);
        let message = open(&schema, &arena, &wire);
        // SAFETY: the test owns this live message and its arena.
        unsafe {
            // Out of field order, so that both positions are remembered.
            let opened = child_mut(message, GROUP).unwrap();
            assert_eq!(opened.get_i32_at_index(0, 0), if group { 4 } else { 0 });
            opened.set_base_field_i32_at_index(0, 6);
            let opened = child_mut(message, CHILD).unwrap();
            assert_eq!(opened.get_i32_at_index(0, 0), if child { 3 } else { 0 });
            opened.set_base_field_i32_at_index(0, 7);
            assert_eq!(child_mut(message, CHILD).unwrap().raw, opened.raw);
            assert_eq!(encoded(message), expected);

            // A copy keeps the positions but not the children.
            let copy = schema.message(&arena);
            copy_msg(copy.raw, message.raw, &arena);
            assert_ne!(child_mut(copy, CHILD).unwrap().raw, opened.raw);
            assert_eq!(encoded(copy), expected);

            // A cleared child starts empty.
            message.clear_field_at_index(CHILD);
            message.clear_field_at_index(GROUP);
            assert_eq!(encoded(message), [8, 1, 80, 2]);
            let opened = child_mut(message, CHILD).unwrap();
            assert!(encoded(opened).is_empty());
            assert_eq!(encoded(message), [8, 1, 42, 0, 80, 2]);
        }
        // Collections, oneofs and other types take the general path.
        for index in [TEXTS, 5, 6, ENTRIES] {
            assert!(child_mut(message, index).is_none());
        }
    }
    // So does an edit that no longer fits in the list.
    let message = open(&schema, &arena, &[8, 1]);
    for index in 13..16 {
        // SAFETY: the test owns this live message.
        unsafe { message.set_base_field_u32_at_index(index, 7) };
    }
    assert!(child_mut(message, CHILD).is_none());
}

#[test]
fn records_of_a_field_are_found_in_one_walk() {
    let schema = Schema::new();
    let wire: &[u8] = &[8, 1, 34, 1, b'a', 34, 0, 80, 2];
    let frame = Deferred::new(MiniTablePtr(schema.table), wire.into());
    for (start, number, expected) in [
        (0, 1, 0..2),
        (0, 2, 2..2),
        (0, 4, 2..7),
        (2, 4, 2..7),
        (2, 5, 7..7),
        (0, 10, 7..9),
        (0, 11, 9..9),
        (9, 11, 9..9),
    ] {
        assert_eq!(frame.records(start, number), Some(expected));
    }
}

#[test]
fn many_edits_of_a_flat_frame_settle_in_place() {
    let schema = Schema::new();
    for (wire, flat) in [
        (b"\x08\x01\x12\x01a".as_slice(), true),
        (b"\x22\x01a", false),
    ] {
        let arena = Arena::new();
        let message = open(&schema, &arena, wire);
        for index in 13..19 {
            // SAFETY: the test owns this live message.
            unsafe { message.set_base_field_u32_at_index(index, 7) };
        }
        assert_eq!(
            !matches!(message.local().slots, FieldSlots::Deferred(_)),
            flat
        );
        let edits: Vec<u8> = (20..26u32)
            .flat_map(|n| [(n * 8 + 5) as u8 | 128, (n / 16) as u8, 7, 0, 0, 0])
            .collect();
        assert_eq!(encoded(message), [wire, &edits].concat());
    }
}

#[test]
fn concurrent_readers_of_two_fields_agree() {
    struct Shared(MessagePtr<()>);
    // SAFETY: the threads below only read, as for a generated view.
    unsafe impl Sync for Shared {}
    let schema = Schema::new();
    let rounds = if cfg!(miri) { 4 } else { 200 };
    for _ in 0..rounds {
        let arena = Arena::new();
        // A repeated string, a child and a group.
        let wire = b"\x22\x01a\x22\x01b\x2a\x02\x08\x05\x4b\x08\x06\x4c";
        let shared = &Shared(open(&schema, &arena, wire));
        std::thread::scope(|scope| {
            for reader in 0..6 {
                scope.spawn(move || {
                    let message = shared.0;
                    // SAFETY: shared reads of a live message.
                    unsafe {
                        match reader % 3 {
                            0 => {
                                let array = message.get_array_at_index(TEXTS).unwrap();
                                assert_eq!((*array).items.borrow().len(), 2);
                            }
                            1 => {
                                let child = message.get_message_at_index::<()>(CHILD).unwrap();
                                assert_eq!(child.get_i32_at_index(0, 0), 5);
                            }
                            _ => {
                                let group = message.get_message_at_index::<()>(GROUP).unwrap();
                                assert_eq!(group.get_i32_at_index(0, 0), 6);
                            }
                        }
                    }
                });
            }
        });
        assert_eq!(encoded(shared.0), wire);
    }
}

#[test]
fn a_deep_frame_still_exceeds_the_limit_as_a_child() {
    let schema = Schema::new();
    let mut wire = Vec::new();
    for _ in 0..98 {
        let mut outer = vec![42];
        crate::wire::encode_varint(&mut outer, wire.len() as u64);
        outer.append(&mut wire);
        wire = outer;
    }
    let arena = Arena::new();
    let child = open(&schema, &arena, &wire);
    assert_eq!(encoded(child), wire);
    let parent = schema.message(&arena);
    let top = schema.message(&arena);
    // SAFETY: all three messages share one live arena.
    unsafe {
        parent.set_base_field_message_at_index(CHILD, child);
        top.set_base_field_message_at_index(CHILD, parent);
    }
    for (message, fits) in [(parent, true), (top, false)] {
        let result = encode_msg(message.raw, &mut Vec::new(), ROOT_BUDGET);
        assert_eq!(result.is_ok(), fits);
        assert_eq!(message_len(message.raw, ROOT_BUDGET).is_ok(), fits);
    }
}

/// Building slots during the check has to accept what the check alone does,
/// and to agree with the ordinary reader on all that it accepts.
#[test]
fn a_checked_build_matches_verification_and_the_reader() {
    let schema = Schema::new();
    let table = MiniTablePtr(schema.table);
    let rounds = if cfg!(miri) { 40 } else { 10_000 };
    let mut changed = 0;
    for seed in 1..=rounds {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        // Children keep their own guess, so cover both of its answers.
        if rng.below(2) == 0 {
            (0..6).for_each(|_| usage::needed_slots(table));
        }
        let wire = random_wire(&schema, &mut rng);
        for round in 0..8 {
            let mut wire = wire.clone();
            for _ in 0..rng.below(3).min(round) {
                let at = rng.below(wire.len() as u32 + 1) as usize;
                match rng.below(4) {
                    0 => wire.truncate(at),
                    1 => wire.insert(at, [0, 1, 0x80, 0xff][rng.below(4) as usize]),
                    _ if at == wire.len() => {}
                    2 => drop(wire.remove(at)),
                    _ => wire[at] ^= 1 << rng.below(8),
                }
            }
            let verified = passes(table, &wire);
            let Some(arena) = decode::build_checked(table, &wire) else {
                assert!(!verified, "{wire:?}");
                continue;
            };
            let mut root = Root::default();
            root.set(arena);
            let built = at(root.get().unwrap().0);
            let other = Arena::new();
            let read = tree(&schema, &other, &wire);
            assert_eq!(encoded(built), encoded(read), "{wire:?}");
            changed += usize::from(!verified);
        }
    }
    assert!(changed > 0 || cfg!(miri));
}
