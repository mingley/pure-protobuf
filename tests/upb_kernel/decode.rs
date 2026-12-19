//! Retained MiniTable trees obey protobuf merge and initialization rules.
#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    reason = "the fixture owns exact table/slot layouts and asserts wire semantics"
)]

use pbrs::__internal::{Private, SealedInternal};
use pbrs::runtime::{
    Arena, FieldKind, FieldType, MessagePtr, MiniField, MiniTable, MiniTablePtr, MsgData,
    UpbGetArena, UpbGetMessagePtr, UpbGetMessagePtrMut,
};
use pbrs::{ClearAndParse, Parse, Serialize};
use std::ptr::NonNull;
use std::rc::Rc;

fn field(number: u32, ty: FieldType) -> MiniField {
    MiniField {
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
    }
}
fn table(fields: Vec<MiniField>, is_map: bool) -> MiniTable {
    MiniTable::new(fields, is_map, true)
}
// Drop order keeps tables alive until root and arena pointers are destroyed.
struct Fixture {
    root: Box<MsgData>,
    arena: Arena,
    // The Rc allocations stay alive and moving the owners does not retag the
    // pointees behind the linked raw MiniTable pointers.
    _tables: Vec<Rc<MiniTable>>,
}
impl Default for Fixture {
    fn default() -> Self {
        Self::with_group_options(false, false)
    }
}
impl Fixture {
    fn with_group_options(required: bool, null_table: bool) -> Self {
        let child = Rc::new(table(
            vec![
                MiniField {
                    required: true,
                    ..field(1, FieldType::Int32)
                },
                MiniField {
                    required: true,
                    ..field(2, FieldType::Int32)
                },
            ],
            false,
        ));
        let child_ptr = MiniTablePtr(Rc::as_ptr(&child));
        let entry = Rc::new(table(
            vec![
                field(1, FieldType::Int32),
                MiniField {
                    sub: child_ptr,
                    ..field(2, FieldType::Message)
                },
            ],
            true,
        ));
        let entry_ptr = MiniTablePtr(Rc::as_ptr(&entry));
        let parent = Rc::new_cyclic(|parent| {
            let parent_ptr = MiniTablePtr(parent.as_ptr());
            let mut parent = table(
                vec![
                    MiniField {
                        sub: child_ptr,
                        ..field(1, FieldType::Message)
                    },
                    MiniField {
                        sub: child_ptr,
                        repeated: true,
                        ..field(2, FieldType::Message)
                    },
                    MiniField {
                        sub: child_ptr,
                        oneof_group: 1,
                        ..field(3, FieldType::Message)
                    },
                    MiniField {
                        oneof_group: 1,
                        ..field(4, FieldType::Int32)
                    },
                    MiniField {
                        sub: entry_ptr,
                        repeated: true,
                        is_map: true,
                        ..field(5, FieldType::Message)
                    },
                ],
                false,
            );
            parent.fields.push(MiniField {
                sub: parent_ptr,
                ..field(6, FieldType::Message)
            });
            parent.fields.push(MiniField {
                repeated: true,
                ..field(7, FieldType::Int32)
            });
            parent.fields.push(MiniField {
                repeated: true,
                packed: true,
                ..field(8, FieldType::Int32)
            });
            parent.fields.push(MiniField {
                repeated: true,
                packed: true,
                ..field(9, FieldType::Float)
            });
            parent.fields.push(MiniField {
                repeated: true,
                ..field(10, FieldType::Double)
            });
            parent.fields.extend([
                MiniField {
                    sub: if null_table {
                        MiniTablePtr::dangling()
                    } else {
                        child_ptr
                    },
                    required,
                    ..field(11, FieldType::Group)
                },
                MiniField {
                    sub: child_ptr,
                    repeated: true,
                    ..field(12, FieldType::Group)
                },
                MiniField {
                    sub: child_ptr,
                    oneof_group: 2,
                    ..field(13, FieldType::Group)
                },
                MiniField {
                    oneof_group: 2,
                    ..field(14, FieldType::Int32)
                },
                MiniField {
                    sub: parent_ptr,
                    ..field(15, FieldType::Group)
                },
                MiniField {
                    repeated: true,
                    packed: true,
                    ..field(16, FieldType::Bool)
                },
            ]);
            parent
        });
        let parent_ptr = MiniTablePtr(Rc::as_ptr(&parent));
        Self {
            root: Box::new(MsgData {
                slots: vec![FieldKind::Empty; parent.fields.len()].into(),
                strs: Default::default(),
                unknown: pbrs::rt::UnknownFields::default(),
                mt: parent_ptr,
            }),
            arena: Arena::new(),
            _tables: vec![child, entry, parent],
        }
    }
}
impl SealedInternal for Fixture {}
// SAFETY: root has a stable Box address and linked tables owned by self.
unsafe impl UpbGetMessagePtr for Fixture {
    type Msg = Self;
    fn get_ptr(&self, _: Private) -> MessagePtr<Self> {
        unsafe { MessagePtr::wrap(NonNull::from(self.root.as_ref())) }
    }
}
// SAFETY: the mutable self borrow is exclusive and root's Box remains live.
unsafe impl UpbGetMessagePtrMut for Fixture {
    type Msg = Self;
    fn get_ptr_mut(&mut self, _: Private) -> MessagePtr<Self> {
        unsafe { MessagePtr::wrap(NonNull::from(self.root.as_mut())) }
    }
}
// SAFETY: self owns root and the arena holding every parsed descendant.
unsafe impl UpbGetArena for Fixture {
    fn get_arena(&mut self, _: Private) -> &Arena {
        &self.arena
    }
}
fn len_field(number: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    pbrs::rt::encode_len_field(&mut bytes, number, body);
    bytes
}
fn group_field(number: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    pbrs::rt::encode_tag(&mut bytes, number, pbrs::rt::WIRE_SGROUP);
    bytes.extend_from_slice(body);
    pbrs::rt::encode_tag(&mut bytes, number, pbrs::rt::WIRE_EGROUP);
    bytes
}
fn child(data: &MsgData, index: usize) -> &MsgData {
    let FieldKind::Msg(raw) = data.slots[index] else {
        panic!("expected child")
    };
    // SAFETY: this fixture's live arena owns every decoded child.
    unsafe { &*raw }
}
fn integer(data: &MsgData, index: usize) -> i32 {
    let FieldKind::I32(value) = data.slots[index] else {
        panic!("expected integer")
    };
    value
}
fn map_value(data: &MsgData) -> &MsgData {
    let FieldKind::Map(raw) = data.slots[4] else {
        panic!("expected map")
    };
    // SAFETY: this fixture's live arena owns the map and its value.
    let entries = unsafe { (*raw).entries.borrow() };
    assert_eq!(entries.len(), 1);
    let FieldKind::Msg(raw) = entries[0].1 else {
        panic!("expected map message")
    };
    unsafe { &*raw }
}
fn entry(parts: &[&[u8]]) -> Vec<u8> {
    let mut value = vec![8, 7];
    for part in parts {
        value.extend(len_field(2, part));
    }
    len_field(5, &value)
}
#[test]
fn singular_fragments_merge_before_required_initialization() {
    let message = Fixture::parse(
        &[
            len_field(1, &[8, 11]),
            len_field(1, &[16, 22]),
            len_field(1, &[]),
        ]
        .concat(),
    )
    .unwrap();
    assert_eq!(integer(child(&message.root, 0), 0), 11);
    assert_eq!(integer(child(&message.root, 0), 1), 22);
}
#[test]
fn merge_calls_and_empty_enforcing_merge_validate_retained_tree() {
    let mut message = Fixture::default();
    message
        .merge_from_bytes_dont_enforce_required(&len_field(1, &[8, 11]))
        .unwrap();
    assert!(message.merge_from_bytes(&[]).is_err());
    message.merge_from_bytes(&len_field(1, &[16, 22])).unwrap();
    assert_eq!(integer(child(&message.root, 0), 0), 11);
    assert_eq!(integer(child(&message.root, 0), 1), 22);
    message.merge_from_bytes(&[]).unwrap();
}

#[test]
fn clearing_parse_modes_keep_required_checks_independent() {
    let complete = len_field(1, &[8, 11, 16, 22]);
    let mut message = Fixture::parse(&complete).unwrap();
    let root = message.get_ptr(Private).raw().as_ptr().addr();
    message
        .clear_and_parse_dont_enforce_required(&len_field(1, &[8, 33]))
        .unwrap();
    assert_eq!(message.get_ptr(Private).raw().as_ptr().addr(), root);
    assert!(!child(&message.root, 0).has(1));
    assert!(message.clear_and_parse(&len_field(1, &[16, 44])).is_err());
    assert!(!child(&message.root, 0).has(0));
    message.clear_and_parse(&complete).unwrap();
    assert_eq!(message.get_ptr(Private).raw().as_ptr().addr(), root);
    assert_eq!(integer(child(&message.root, 0), 0), 11);
    assert_eq!(integer(child(&message.root, 0), 1), 22);
}
#[test]
fn same_case_oneof_messages_merge_and_replaced_cases_disappear() {
    let message =
        Fixture::parse(&[len_field(3, &[8, 11]), len_field(3, &[16, 22])].concat()).unwrap();
    assert_eq!(integer(child(&message.root, 2), 0), 11);
    assert_eq!(integer(child(&message.root, 2), 1), 22);
    Fixture::parse(&[len_field(3, &[8, 11]), vec![32, 9]].concat()).unwrap();
    assert!(
        Fixture::parse(
            &[
                len_field(3, &[8, 11, 16, 22]),
                vec![32, 9],
                len_field(3, &[16, 33])
            ]
            .concat()
        )
        .is_err()
    );
}
#[test]
fn repeated_elements_remain_independent_and_are_initialized() {
    let bytes = [len_field(2, &[8, 11]), len_field(2, &[16, 22])].concat();
    assert!(
        Fixture::parse(&bytes).is_err(),
        "repeated fragments cannot merge into each other"
    );
    let message = Fixture::parse_dont_enforce_required(&bytes).unwrap();
    let FieldKind::Repeated(raw) = message.root.slots[1] else {
        panic!("expected array")
    };
    assert_eq!(unsafe { (*raw).items.borrow().len() }, 2);
    Fixture::parse(
        &[
            len_field(2, &[8, 11, 16, 22]),
            len_field(2, &[8, 33, 16, 44]),
        ]
        .concat(),
    )
    .unwrap();
}
#[test]
fn map_messages_merge_within_an_entry_and_last_entry_wins() {
    let complete = [8, 11, 16, 22];
    for bytes in [
        entry(&[&[8, 11], &[16, 22]]),
        [entry(&[&[8, 99]]), entry(&[&complete])].concat(),
        [entry(&[]), entry(&[&complete])].concat(),
    ] {
        let mut message = Fixture::default();
        assert!(message.merge_from_bytes(&bytes).is_err());
        // Reporting an earlier uninitialized value does not interrupt decoding.
        assert_eq!(integer(map_value(&message.root), 0), 11);
        assert_eq!(integer(map_value(&message.root), 1), 22);
        message.merge_from_bytes(&[]).unwrap();
        Fixture::parse_dont_enforce_required(&bytes).unwrap();
    }
    let message = Fixture::parse(&entry(&[&complete, &[16, 44]])).unwrap();
    assert_eq!(integer(map_value(&message.root), 0), 11);
    assert_eq!(integer(map_value(&message.root), 1), 44);
    assert!(Fixture::parse(&[entry(&[&[8, 11, 16, 22]]), entry(&[&[16, 33]])].concat()).is_err());
    assert!(
        Fixture::parse(&entry(&[])).is_err(),
        "omitted map value is an uninitialized default"
    );
    Fixture::parse_dont_enforce_required(&entry(&[])).unwrap();
}

#[test]
fn omitted_map_keys_replace_explicit_default_keys_in_both_directions() {
    let omitted_complete = len_field(5, &len_field(2, &[8, 11, 16, 22]));
    let explicit = len_field(5, &[vec![8, 0], len_field(2, &[8, 33, 16, 44])].concat());
    let message = Fixture::parse(&[explicit.clone(), omitted_complete.clone()].concat()).unwrap();
    assert_eq!(integer(map_value(&message.root), 0), 11);
    let message = Fixture::parse(&[omitted_complete, explicit].concat()).unwrap();
    assert_eq!(integer(map_value(&message.root), 0), 33);
}

fn keyed_entry(key: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = vec![8];
    pbrs::rt::encode_varint(&mut body, u64::from(key));
    body.extend(len_field(2, payload));
    len_field(5, &body)
}

#[test]
fn many_map_keys_and_duplicate_keys_keep_only_the_final_values() {
    const KEYS: u32 = 4096;
    let mut first = Vec::new();
    let mut last = Vec::new();
    for key in 0..KEYS {
        first.extend(keyed_entry(key, &[8, 33, 16, 44]));
        last.extend(keyed_entry(key, &[8, 11, 16, 22]));
    }
    // Both wire fragments enter the same singular child. Root finalization
    // must share map state across the recursive merges.
    let message = Fixture::parse(&[len_field(6, &first), len_field(6, &last)].concat()).unwrap();
    let FieldKind::Map(raw) = child(&message.root, 5).slots[4] else {
        panic!("expected map")
    };
    let entries = unsafe { (*raw).entries.borrow() };
    assert_eq!(entries.len(), KEYS as usize);
    for (_, value) in entries.iter() {
        let FieldKind::Msg(raw) = *value else {
            panic!("expected map message")
        };
        assert_eq!(integer(unsafe { &*raw }, 0), 11);
        assert_eq!(integer(unsafe { &*raw }, 1), 22);
    }

    let mut duplicates = Vec::new();
    for _ in 0..KEYS {
        duplicates.extend(keyed_entry(7, &[8, 33, 16, 44]));
    }
    duplicates.extend(keyed_entry(7, &[8, 11, 16, 22]));
    let message = Fixture::parse(&duplicates).unwrap();
    assert_eq!(integer(map_value(&message.root), 0), 11);
}

#[test]
fn map_normalization_also_finishes_after_wire_errors() {
    // A bad outer tag, a truncated map payload and an incomplete key.
    // Exercise both a fresh map and a merge into existing entries.
    for tail in [&[0][..], &[42, 4, 8], &[42, 2, 8, 128]] {
        let mut message = Fixture::default();
        for value in [11, 55] {
            let mut bytes = [entry(&[&[8, 33]]), entry(&[&[8, value, 16, 22]])].concat();
            bytes.extend_from_slice(tail);
            assert!(
                message
                    .merge_from_bytes_dont_enforce_required(&bytes)
                    .is_err()
            );
            assert_eq!(integer(map_value(&message.root), 0), i32::from(value));
            message.merge_from_bytes(&[]).unwrap();
        }
    }
}
#[test]
fn ancestor_fragments_can_complete_required_descendants() {
    let bytes = [
        len_field(6, &len_field(1, &[8, 11])),
        len_field(6, &len_field(1, &[16, 22])),
    ]
    .concat();
    let message = Fixture::parse(&bytes).unwrap();
    assert_eq!(integer(child(child(&message.root, 5), 0), 0), 11);
    assert_eq!(integer(child(child(&message.root, 5), 0), 1), 22);
}
#[test]
fn wrong_wire_messages_do_not_replace_valid_children() {
    let message = Fixture::parse(&[len_field(1, &[8, 11, 16, 22]), vec![8, 0]].concat()).unwrap();
    assert_eq!(integer(child(&message.root, 0), 0), 11);
    assert_eq!(integer(child(&message.root, 0), 1), 22);
}

#[test]
fn incompatible_scalar_wire_tags_preserve_oneof_case_presence_and_value() {
    for wrong in [vec![34, 0], vec![37, 0, 0, 0, 0], vec![35, 36]] {
        let message =
            Fixture::parse(&[len_field(3, &[8, 11, 16, 22]), wrong.clone()].concat()).unwrap();
        assert!(message.root.has(2));
        assert!(!message.root.has(3));
        assert_eq!(integer(child(&message.root, 2), 0), 11);
        assert_eq!(integer(child(&message.root, 2), 1), 22);
        assert!(
            Fixture::parse(&[len_field(3, &[8, 11]), wrong].concat()).is_err(),
            "wrong-wire scalar must not hide missing required child fields"
        );
    }
    assert!(
        Fixture::parse(&[len_field(3, &[8, 11, 16, 22]), vec![35, 44]].concat()).is_err(),
        "malformed skipped group still fails"
    );
}

#[test]
fn repeated_scalars_accept_packed_and_unpacked_independent_of_the_option() {
    let bytes = [
        vec![56, 11],
        len_field(7, &[22, 33]),
        len_field(8, &[44, 55]),
        vec![64, 66],
    ]
    .concat();
    let message = Fixture::parse(&bytes).unwrap();
    for (index, expected) in [(6, vec![11, 22, 33]), (7, vec![44, 55, 66])] {
        let FieldKind::Repeated(raw) = message.root.slots[index] else {
            panic!("expected array")
        };
        let actual = unsafe { (*raw).items.borrow() }
            .iter()
            .map(|value| match value {
                FieldKind::I32(n) => *n,
                _ => panic!("expected repeated integer"),
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
    // Field 7 emits one tag per value, field 8 one packed segment.
    let expected = [56, 11, 56, 22, 56, 33, 66, 3, 44, 55, 66];
    assert_eq!(message.serialize().unwrap(), expected);
    assert_eq!(message.serialized_len(), expected.len());
    assert!(
        Fixture::parse_dont_enforce_required(&len_field(7, &[0x80])).is_err(),
        "truncated packed varint still fails"
    );
}

#[test]
fn packed_floats_keep_the_same_typed_values_as_unpacked_floats() {
    let bytes = [
        len_field(9, &1.25f32.to_le_bytes()),
        [vec![77], (-2.5f32).to_le_bytes().to_vec()].concat(),
        len_field(10, &3.5f64.to_le_bytes()),
        [vec![81], (-4.75f64).to_le_bytes().to_vec()].concat(),
    ]
    .concat();
    let message = Fixture::parse(&bytes).unwrap();
    let FieldKind::Repeated(raw) = message.root.slots[8] else {
        panic!("expected float array")
    };
    let values = unsafe { (*raw).items.borrow() };
    assert!(
        matches!(values.as_slice(), [FieldKind::F32(a), FieldKind::F32(b)] if *a == 1.25 && *b == -2.5)
    );
    let FieldKind::Repeated(raw) = message.root.slots[9] else {
        panic!("expected double array")
    };
    let values = unsafe { (*raw).items.borrow() };
    assert!(
        matches!(values.as_slice(), [FieldKind::F64(a), FieldKind::F64(b)] if *a == 3.5 && *b == -4.75)
    );
    assert!(Fixture::parse_dont_enforce_required(&len_field(9, &[0, 0, 0])).is_err());
    assert!(Fixture::parse_dont_enforce_required(&len_field(10, &[0; 7])).is_err());
}
#[test]
fn packed_fixed_merges_keep_complete_values_before_a_truncated_tail() {
    // Two packed runs and one unpacked occurrence. Include a NaN payload and
    // negative zero to verify bitwise retention without float comparisons.
    let prior = [77, 0, 0, 0, 128];
    let values = [0xcd, 0xab, 0xc0, 0x7f, 0, 0, 0x80, 0x3f];
    for tail in 1..4 {
        let mut message = Fixture::parse(&prior).unwrap();
        message.merge_from_bytes(&len_field(9, &values)).unwrap();
        let partial = [&values[..], &values[..tail]].concat();
        assert!(message.merge_from_bytes(&len_field(9, &partial)).is_err());
        let retained = [&prior[1..], &values, &values].concat();
        assert_eq!(message.serialize().unwrap(), len_field(9, &retained));
    }
    // Field 10 writes expanded values even when they arrived packed.
    let value = (-2.25f64).to_le_bytes();
    for tail in 1..8 {
        let mut message = Fixture::default();
        let partial = [&value[..], &value, &value[..tail]].concat();
        assert!(
            message
                .merge_from_bytes_dont_enforce_required(&len_field(10, &partial))
                .is_err()
        );
        let item = [&[81][..], &value].concat();
        assert_eq!(message.serialize().unwrap(), item.repeat(2));
    }
}

#[test]
fn packed_bools_use_varint_semantics_across_runs() {
    let mut message = Fixture::parse(&len_field(16, &[0, 1, 2, 127])).unwrap();
    // Non-minimal zero and 128. A continuation byte is not a separate true.
    message
        .merge_from_bytes(&len_field(16, &[128, 0, 128, 1]))
        .unwrap();
    assert!(message.merge_from_bytes(&len_field(16, &[7, 128])).is_err());
    assert_eq!(
        message.serialize().unwrap(),
        len_field(16, &[0, 1, 1, 1, 0, 1, 1])
    );
}

#[test]
fn dont_enforce_rejects_bad_wire_and_excessive_depth() {
    for malformed in [vec![10, 1, 8], vec![10, 5], vec![0x1b, 0x24]] {
        assert!(Fixture::parse_dont_enforce_required(&malformed).is_err());
    }
    let mut bytes = Vec::new();
    for _ in 0..pbrs::RECURSION_LIMIT {
        bytes = len_field(6, &bytes);
    }
    Fixture::parse(&bytes).unwrap();
    assert!(Fixture::parse_dont_enforce_required(&len_field(6, &bytes)).is_err());
    Fixture::parse(&[len_field(1, &[8, 11, 16, 22]), len_field(99, &[0x1b, 0x24])].concat())
        .unwrap();
}

#[test]
fn known_groups_decode_contents_and_stop_before_parent_siblings() {
    let message =
        Fixture::parse(&[group_field(11, &[8, 11, 16, 22]), vec![32, 9]].concat()).unwrap();
    assert_eq!(integer(child(&message.root, 10), 0), 11);
    assert_eq!(integer(child(&message.root, 10), 1), 22);
    assert_eq!(integer(&message.root, 3), 9);
    assert!(message.root.has(10));
}

#[test]
fn singular_groups_merge_before_required_initialization() {
    let complete = [
        group_field(11, &[8, 11]),
        group_field(11, &[16, 22]),
        group_field(11, &[]),
    ]
    .concat();
    let message = Fixture::parse(&complete).unwrap();
    assert_eq!(integer(child(&message.root, 10), 0), 11);
    assert_eq!(integer(child(&message.root, 10), 1), 22);

    let mut message = Fixture::parse_dont_enforce_required(&group_field(11, &[8, 33])).unwrap();
    assert!(message.merge_from_bytes(&[]).is_err());
    message
        .merge_from_bytes(&group_field(11, &[16, 44]))
        .unwrap();
    assert_eq!(integer(child(&message.root, 10), 0), 33);
    assert_eq!(integer(child(&message.root, 10), 1), 44);
    message
        .clear_and_parse_dont_enforce_required(&group_field(11, &[8, 55]))
        .unwrap();
    assert!(message.merge_from_bytes(&[]).is_err());
    assert!(!child(&message.root, 10).has(1));
    assert!(
        message
            .clear_and_parse(&group_field(11, &[16, 66]))
            .is_err()
    );
}

#[test]
fn repeated_groups_keep_elements_independent_and_validate_each_one() {
    let incomplete = [group_field(12, &[8, 11]), group_field(12, &[16, 22])].concat();
    assert!(Fixture::parse(&incomplete).is_err());
    let message = Fixture::parse_dont_enforce_required(&incomplete).unwrap();
    let FieldKind::Repeated(raw) = message.root.slots[11] else {
        panic!("expected group array")
    };
    let values = unsafe { (*raw).items.borrow() };
    assert_eq!(values.len(), 2);
    let FieldKind::Msg(first) = values[0] else {
        panic!("expected first group")
    };
    let FieldKind::Msg(second) = values[1] else {
        panic!("expected second group")
    };
    assert_ne!(first, second);
    assert_eq!(integer(unsafe { &*first }, 0), 11);
    assert!(!unsafe { &*first }.has(1));
    assert_eq!(integer(unsafe { &*second }, 1), 22);
    assert!(!unsafe { &*second }.has(0));

    let message = Fixture::parse(
        &[
            group_field(12, &[8, 11, 16, 22]),
            group_field(12, &[8, 33, 16, 44]),
        ]
        .concat(),
    )
    .unwrap();
    let FieldKind::Repeated(raw) = message.root.slots[11] else {
        panic!("expected group array")
    };
    assert_eq!(unsafe { (*raw).items.borrow().len() }, 2);
}

#[test]
fn group_oneofs_merge_the_active_case_and_forget_replaced_children() {
    let message =
        Fixture::parse(&[group_field(13, &[8, 11]), group_field(13, &[16, 22])].concat()).unwrap();
    assert_eq!(integer(child(&message.root, 12), 0), 11);
    assert_eq!(integer(child(&message.root, 12), 1), 22);
    assert!(message.root.has(12));
    assert!(!message.root.has(13));

    let message = Fixture::parse(&[group_field(13, &[8, 11]), vec![112, 9]].concat()).unwrap();
    assert!(!message.root.has(12));
    assert!(message.root.has(13));
    assert_eq!(integer(&message.root, 13), 9);
    assert!(
        Fixture::parse(
            &[
                group_field(13, &[8, 11, 16, 22]),
                vec![112, 9],
                group_field(13, &[16, 33]),
            ]
            .concat(),
        )
        .is_err()
    );

    // Wrong-wire input for the group cannot clear an already selected scalar.
    let message = Fixture::parse(&[vec![112, 9], len_field(13, &[0x7b])].concat()).unwrap();
    assert_eq!(integer(&message.root, 13), 9);
    assert!(!message.root.has(12));
}

#[test]
fn known_groups_reject_malformed_or_unmatched_end_tags_in_both_parse_modes() {
    let malformed = [
        vec![0x5b],                   // missing group 11 end
        vec![0x5b, 8, 11],            // body parsed, end missing
        vec![0x5b, 0x64],             // end for field 12
        vec![0x5b, 0x5b, 0x64, 0x5c], // mismatched nested unknown group
        vec![0x7b, 0x7b, 0x5c, 0x7c], // crossed known group ends
        vec![0x5c],                   // end without a start
        vec![0x5b, 0],                // illegal field zero inside group
        vec![0x5b, 0x7b, 0x7c],       // inner valid, outer end missing
        vec![0x5b, 8, 0x80, 0x5c],    // truncated value eats end as data
        len_field(6, &[0x7b]),        // group must end inside its LEN frame
    ];
    for bytes in malformed {
        assert!(Fixture::parse(&bytes).is_err(), "{bytes:02x?}");
        assert!(
            Fixture::parse_dont_enforce_required(&bytes).is_err(),
            "{bytes:02x?}"
        );
    }
    let message = Fixture::parse(
        &[
            group_field(15, &group_field(99, &[])),
            group_field(11, &[8, 11, 16, 22]),
        ]
        .concat(),
    )
    .unwrap();
    assert_eq!(integer(child(&message.root, 10), 1), 22);
}

#[test]
fn required_group_presence_and_its_child_fields_are_checked_separately() {
    let mut message = Fixture::with_group_options(true, false);
    assert!(message.merge_from_bytes(&[]).is_err());
    assert!(message.merge_from_bytes(&group_field(11, &[])).is_err());
    message
        .merge_from_bytes(&group_field(11, &[8, 11, 16, 22]))
        .unwrap();
    assert!(message.root.has(10));
    assert_eq!(integer(child(&message.root, 10), 0), 11);
}

#[test]
fn known_groups_share_recursion_budget_with_messages_and_unknown_groups() {
    let mut groups = Vec::new();
    for _ in 0..pbrs::RECURSION_LIMIT {
        groups = group_field(15, &groups);
    }
    let message = Fixture::parse(&groups).unwrap();
    let mut node = message.root.as_ref();
    for _ in 0..pbrs::RECURSION_LIMIT {
        node = child(node, 14);
    }
    assert!(!node.has(14));
    assert!(Fixture::parse_dont_enforce_required(&group_field(15, &groups)).is_err());
    assert!(Fixture::parse_dont_enforce_required(&len_field(6, &groups)).is_err());

    let mut mixed = Vec::new();
    for _ in 0..pbrs::RECURSION_LIMIT / 2 {
        mixed = len_field(6, &group_field(15, &mixed));
    }
    Fixture::parse(&mixed).unwrap();
    assert!(Fixture::parse_dont_enforce_required(&group_field(15, &mixed)).is_err());
    Fixture::parse(&group_field(15, &len_field(99, &groups))).unwrap();

    let mut known_then_unknown = group_field(99, &[]);
    for _ in 0..pbrs::RECURSION_LIMIT - 1 {
        known_then_unknown = group_field(15, &known_then_unknown);
    }
    Fixture::parse(&known_then_unknown).unwrap();
    assert!(Fixture::parse_dont_enforce_required(&group_field(15, &known_then_unknown)).is_err());
}

#[test]
fn group_serialization_matches_protoc_and_roundtrips() {
    let fragments = [
        group_field(11, &[8, 11]),
        group_field(11, &[16, 22]),
        group_field(12, &[8, 33, 16, 44]),
        group_field(12, &[8, 55, 16, 66]),
    ]
    .concat();
    let message = Fixture::parse(&fragments).unwrap();
    // protoc --encode for one Singular and two Repeated proto2 groups emits
    // these start/body/end tags, with no length prefix around either body.
    let expected = vec![
        0x5b, 8, 11, 16, 22, 0x5c, 0x63, 8, 33, 16, 44, 0x64, 0x63, 8, 55, 16, 66, 0x64,
    ];
    let serialized = message.serialize().unwrap();
    assert_eq!(serialized, expected);
    assert_eq!(message.serialized_len(), expected.len());
    let reparsed = Fixture::parse(&serialized).unwrap();
    assert_eq!(integer(child(&reparsed.root, 10), 0), 11);
    assert_eq!(integer(child(&reparsed.root, 10), 1), 22);
    assert_eq!(reparsed.serialize().unwrap(), serialized);
}

#[test]
fn nested_and_oneof_group_serialization_keeps_message_framing() {
    let nested = group_field(15, &len_field(6, &group_field(11, &[8, 11, 16, 22])));
    let message = Fixture::parse(&nested).unwrap();
    assert_eq!(message.serialize().unwrap(), nested);
    let reparsed = Fixture::parse(&message.serialize().unwrap()).unwrap();
    assert_eq!(
        integer(child(child(child(&reparsed.root, 14), 5), 10), 1),
        22
    );

    let selected = group_field(13, &[8, 11, 16, 22]);
    assert_eq!(
        Fixture::parse(&selected).unwrap().serialize().unwrap(),
        selected
    );
    let replaced = [selected, vec![112, 9]].concat();
    assert_eq!(
        Fixture::parse(&replaced).unwrap().serialize().unwrap(),
        [112, 9]
    );

    let empty = group_field(15, &[]);
    assert_eq!(Fixture::parse(&empty).unwrap().serialize().unwrap(), empty);
    let normal_message = len_field(1, &[8, 11, 16, 22]);
    assert_eq!(
        Fixture::parse(&normal_message)
            .unwrap()
            .serialize()
            .unwrap(),
        normal_message,
    );
}

fn varint_field(number: u32, value: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    pbrs::rt::encode_tag(&mut bytes, number, pbrs::rt::WIRE_VARINT);
    pbrs::rt::encode_varint(&mut bytes, value);
    bytes
}

#[test]
fn ordinary_unknown_fields_and_nested_groups_roundtrip() {
    let bytes = [
        len_field(1, &[8, 11, 16, 22]),
        varint_field(99, 7),
        len_field(100, &[0x7b]),
        group_field(101, &group_field(102, &varint_field(1, 33))),
    ]
    .concat();
    let message = Fixture::parse(&bytes).unwrap();
    assert_eq!(message.root.unknown.fields.as_slice().len(), 3);
    assert_eq!(message.serialize().unwrap(), bytes);
    let reparsed = Fixture::parse(&message.serialize().unwrap()).unwrap();
    assert_eq!(reparsed.root.unknown, message.root.unknown);
}

#[test]
fn unknown_fields_inside_known_groups_roundtrip_with_their_own_framing() {
    let body = [
        vec![8, 11, 16, 22],
        varint_field(99, 7),
        group_field(100, &group_field(101, &varint_field(1, 33))),
    ]
    .concat();
    let bytes = [group_field(11, &body), varint_field(14, 9)].concat();
    let message = Fixture::parse(&bytes).unwrap();
    assert!(message.root.unknown.fields.is_empty());
    assert_eq!(child(&message.root, 10).unknown.fields.as_slice().len(), 2);
    assert_eq!(message.serialize().unwrap(), bytes);
    let reparsed = Fixture::parse(&bytes).unwrap();
    assert_eq!(
        child(&reparsed.root, 10).unknown,
        child(&message.root, 10).unknown
    );
}

#[test]
fn wrong_wire_oneof_fields_roundtrip_without_changing_the_active_group() {
    let bytes = [
        group_field(13, &[8, 11, 16, 22]),
        len_field(14, &[0x7b]),
        varint_field(13, 7),
    ]
    .concat();
    let message = Fixture::parse(&bytes).unwrap();
    assert!(message.root.has(12));
    assert!(!message.root.has(13));
    assert_eq!(integer(child(&message.root, 12), 0), 11);
    assert_eq!(message.root.unknown.fields.as_slice().len(), 2);
    assert_eq!(message.serialize().unwrap(), bytes);
    assert!(Fixture::parse(&[group_field(13, &[8, 11]), len_field(14, &[0x7b])].concat()).is_err());
}

#[test]
fn malformed_group_merges_preserve_the_previous_oneof_and_complete_unknowns() {
    for malformed in [
        vec![0x6b, 8, 11, 16, 22, 0x64], // known group 13, wrong end 12
        vec![0x6b, 8, 11, 16, 22],       // known group 13, missing end
        vec![0x73, 8, 11, 0x7c],         // scalar 14 with malformed group wire
    ] {
        let mut message = Fixture::parse(&varint_field(14, 9)).unwrap();
        assert!(
            message
                .merge_from_bytes_dont_enforce_required(&malformed)
                .is_err()
        );
        assert!(!message.root.has(12));
        assert!(message.root.has(13));
        assert_eq!(integer(&message.root, 13), 9);
        assert!(message.root.unknown.fields.is_empty());
        assert_eq!(message.serialize().unwrap(), varint_field(14, 9));
    }

    let complete_unknown = varint_field(99, 7);
    let mut message = Fixture::parse(&complete_unknown).unwrap();
    let malformed = [varint_field(100, 8), vec![0x73, 8, 11, 0x7c]].concat();
    assert!(
        message
            .merge_from_bytes_dont_enforce_required(&malformed)
            .is_err()
    );
    // The completed unknown survives a later wire error. The incomplete group
    // does not publish an unknown field or an active oneof case.
    assert_eq!(message.root.unknown.fields.as_slice().len(), 2);
    assert_eq!(
        message.serialize().unwrap(),
        [complete_unknown, varint_field(100, 8)].concat()
    );
}

#[test]
fn null_group_tables_keep_payloads_inert_but_validate_group_framing() {
    let mut message = Fixture::with_group_options(false, true);
    let body = [vec![8, 11, 16, 22], group_field(99, &varint_field(1, 33))].concat();
    message.merge_from_bytes(&group_field(11, &body)).unwrap();
    let inert = child(&message.root, 10);
    assert!(inert.mt.0.is_null());
    assert!(inert.unknown.fields.is_empty());
    assert_eq!(message.serialize().unwrap(), group_field(11, &[]));
    assert!(
        message
            .merge_from_bytes_dont_enforce_required(&[0x5b, 8, 11, 0x64])
            .is_err()
    );
}

#[test]
fn decoded_strings_keep_presence_and_replaced_oneof_rules() {
    let mut message = Fixture::default();
    let fields = vec![
        MiniField {
            proto3_singular: true,
            ..field(1, FieldType::String)
        },
        field(2, FieldType::Bytes),
        MiniField {
            oneof_group: 1,
            ..field(3, FieldType::String)
        },
        MiniField {
            oneof_group: 1,
            ..field(4, FieldType::Bytes)
        },
    ];
    let schema = Rc::new(table(fields, false));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    message
        .clear_and_parse(&[10, 1, b'a', 26, 1, b'b'])
        .unwrap();
    message.merge_from_bytes(&[10, 0, 18, 0, 34, 0]).unwrap();
    assert_eq!(
        [0, 1, 2, 3].map(|i| message.root.has(i)),
        [false, true, false, true]
    );
    assert_eq!(message.serialize().unwrap(), [18, 0, 34, 0]);

    // Validate the replacement before removing the previous case.
    assert!(message.merge_from_bytes(&[26, 1, 255]).is_err());
    assert_eq!(message.serialize().unwrap(), [18, 0, 34, 0]);
    message.merge_from_bytes(&[26, 0]).unwrap();
    assert_eq!(message.serialize().unwrap(), [18, 0, 26, 0]);
}

#[test]
fn repeated_lengths_cross_varint_boundaries_and_preserve_the_valid_prefix() {
    let mut message = Fixture::default();
    let schema = Rc::new(table(
        vec![MiniField {
            repeated: true,
            ..field(1, FieldType::Bytes)
        }],
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    let mut prefix = Vec::new();
    for n in [1, 127, 128, 255, 16_383, 16_384] {
        let field = len_field(1, &vec![0xff; n]);
        let mut truncated = field.clone();
        truncated.pop();
        message.clear_and_parse(&prefix).unwrap();
        assert!(message.merge_from_bytes(&truncated).is_err());
        assert_eq!(message.serialize().unwrap(), prefix);
        message.merge_from_bytes(&field).unwrap();
        prefix.extend(field);
        assert_eq!(message.serialize().unwrap(), prefix);
    }
    for raw in [&[10, 129, 0, 42][..], &[10, 129, 128, 0, 42]] {
        message.clear_and_parse(raw).unwrap();
        assert_eq!(message.serialize().unwrap(), [10, 1, 42]);
    }
}

#[test]
fn repeated_label_collision_falls_back_to_exact_bytes() {
    let mut message = Fixture::default();
    let schema = Rc::new(table(
        vec![MiniField {
            repeated: true,
            ..field(1, FieldType::String)
        }],
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);

    // All labels select the same bucket. The newest entry matches an
    // entire block. Then the oldest entry must not read the newest value.
    let label = |i| len_field(1, &[b'<', b' ' + i, b'/', b'>']);
    let mut wire: Vec<_> = (0u8..64).flat_map(label).collect();
    wire.extend(label(63).repeat(8));
    wire.extend(label(0).repeat(16));
    message.clear_and_parse(&wire).unwrap();
    assert_eq!(message.serialize().unwrap(), wire);

    // Invalid UTF-8 in the colliding byte must still stop a merge.
    let bad = [10, 4, b'<', 255, b'/', b'>'].repeat(8);
    message.clear_and_parse(&[]).unwrap();
    let kept = &wire[..72 * 6];
    assert!(message.merge_from_bytes(&[kept, &bad].concat()).is_err());
    assert_eq!(message.serialize().unwrap(), kept);
}

#[test]
fn repeated_label_collision_learns_exact_fields_and_checks_new_utf8() {
    let mut message = Fixture::default();
    let schema = Rc::new(table(
        vec![MiniField {
            repeated: true,
            ..field(1, FieldType::String)
        }],
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);

    // The only changed byte is inside the label. Exercise both ends of
    // the short comparison and the ninth distinct exception past the probe.
    for len in [5, 6, 7, 8, 13, 14, 15, 16, 127] {
        let label = |id| {
            let mut bytes = vec![b'.'; len];
            bytes[len / 2] = id;
            len_field(1, &bytes)
        };
        let mut data = label(b'a').repeat(73);
        for _ in 0..16 {
            for id in b'b'..=b'i' {
                data.extend(label(id));
            }
        }
        data.extend(label(b'j'));
        data.extend(label(b'b').repeat(12));
        message.clear_and_parse(&data).unwrap();
        assert_eq!(message.serialize().unwrap(), data);
    }

    let label = |v| len_field(1, &[b'(', b'.', b'.', v, b'.', b'.', b'.', b')']);
    let old = len_field(1, b"old");
    for lane in 0..8 {
        let mut valid = label(b'a').repeat(65);
        valid.extend(label(b'b').repeat(7 + lane));
        let mut invalid = valid.clone();
        invalid.extend(label(255));
        invalid.extend(label(b'a').repeat(144));
        message.clear_and_parse(&old).unwrap();
        assert!(message.merge_from_bytes(&invalid).is_err());
        assert_eq!(message.serialize().unwrap(), [old.clone(), valid].concat());
    }
}

#[test]
fn repeated_strings_validate_each_merge_and_retain_complete_values() {
    let mut message = Fixture::default();
    let repeated = |number, ty| MiniField {
        repeated: true,
        ..field(number, ty)
    };
    let fields = vec![
        repeated(1, FieldType::String),
        repeated(33, FieldType::Bytes),
    ];
    let schema = Rc::new(table(fields, false));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    // Field 33 has the same low tag byte as field 1 before varint encoding.
    let switched = [len_field(33, b"first"), len_field(1, b"second")];
    message.clear_and_parse(&switched.concat()).unwrap();
    assert_eq!(
        message.serialize().unwrap(),
        [switched[1].clone(), switched[0].clone()].concat()
    );

    // Empty repeated values remain distinct entries, including across merges.
    message.clear_and_parse(&[10, 0, 10, 0]).unwrap();
    message.merge_from_bytes(&[10, 1, b'x', 10, 0]).unwrap();
    assert_eq!(
        message.serialize().unwrap(),
        [10, 0, 10, 0, 10, 1, b'x', 10, 0]
    );

    // The fast run ends before a different tag or an incomplete length.
    let empty_run = [10, 0].repeat(17);
    let next_field = len_field(33, b"other");
    let switched = [empty_run.clone(), next_field].concat();
    message.clear_and_parse(&switched).unwrap();
    assert_eq!(message.serialize().unwrap(), switched);
    message.clear_and_parse(&[]).unwrap();
    let truncated = [empty_run.clone(), vec![10, 128]].concat();
    assert!(message.merge_from_bytes(&truncated).is_err());
    assert_eq!(message.serialize().unwrap(), empty_run);

    // End the run at each position in a block, including when a
    // noncanonical zero or a nonempty field is followed by more zeros.
    for n in 1..=18 {
        let prefix = [10, 0].repeat(n);
        let tail = [10, 0].repeat(19);
        for (raw, canonical) in [
            (vec![10, 128, 0], vec![10, 0]),
            (vec![10, 1, b'z'], vec![10, 1, b'z']),
        ] {
            message
                .clear_and_parse(&[prefix.clone(), raw, tail.clone()].concat())
                .unwrap();
            assert_eq!(
                message.serialize().unwrap(),
                [prefix.clone(), canonical, tail.clone()].concat()
            );
        }
        message.clear_and_parse(&[]).unwrap();
        assert!(
            message
                .merge_from_bytes(&[prefix.clone(), vec![10, 128]].concat())
                .is_err()
        );
        assert_eq!(message.serialize().unwrap(), prefix);
    }

    // Keep exactly the validated prefix when a bad value comes just
    // before or after an empty slot. Leave enough input for lookahead.
    let empty = [10, 0];
    let suffix = [10, 1, b'z'].repeat(8);
    for n in 1..=8 {
        let run = [10, 1, b'a'].repeat(64 + n);
        for bad in [[10, 1, 255], [10, 127, 42]] {
            for (before, after) in [(&[][..], &empty[..]), (&empty[..], &[][..])] {
                let kept = [run.as_slice(), before].concat();
                let wire = [kept.as_slice(), &bad, after, &suffix].concat();
                message.clear_and_parse(&[]).unwrap();
                assert!(message.merge_from_bytes(&wire).is_err());
                assert_eq!(message.serialize().unwrap(), kept);
            }
        }
    }

    // Multiple isolated gaps, a consecutive pair and noncanonical
    // zero lengths/tags must all leave the same logical sequence.
    let prefix = [10, 1, b'p'].repeat(64);
    for zero in [vec![10, 0], vec![10, 128, 0], vec![138, 0, 0]] {
        let mut wire = prefix.clone();
        let mut canonical = prefix.clone();
        for value in b"abcdefgh" {
            wire.extend_from_slice(&[10, 1, *value]);
            canonical.extend_from_slice(&[10, 1, *value]);
            wire.extend_from_slice(&zero);
            canonical.extend_from_slice(&empty);
        }
        wire.extend_from_slice(&zero);
        canonical.extend_from_slice(&empty);
        message.clear_and_parse(&wire).unwrap();
        message.merge_from_bytes(&suffix).unwrap();
        canonical.extend_from_slice(&suffix);
        assert_eq!(message.serialize().unwrap(), canonical);
    }

    // An earlier single header must survive adding a full block.
    message.clear_and_parse(&[10, 1, b'z']).unwrap();
    let block = [10, 1, b'q'].repeat(8);
    message.merge_from_bytes(&block).unwrap();
    assert_eq!(
        message.serialize().unwrap(),
        [vec![10, 1, b'z'], block].concat()
    );

    // Leave enough input for the lookahead to attempt the invalid value.
    for n in [7, 8, 9, 15, 16, 17, 65] {
        let prefix: Vec<_> = (0..n)
            .flat_map(|i| len_field(1, &[b'a' + i % 26; 5]))
            .collect();
        for tail in [
            vec![10, 127, 1, 2, 3, 4, 5, 6],
            vec![10, 1, 255, 10, 4, 1, 2, 3, 4],
        ] {
            message.clear_and_parse(&[]).unwrap();
            let invalid = [prefix.clone(), tail].concat();
            assert!(message.merge_from_bytes(&invalid).is_err());
            assert_eq!(message.serialize().unwrap(), prefix);
            message.merge_from_bytes(&[10, 0, 10, 1, b'x']).unwrap();
            assert_eq!(
                message.serialize().unwrap(),
                [prefix.clone(), vec![10, 0, 10, 1, b'x']].concat()
            );
        }
    }

    for tail in [vec![10], vec![10, 128], vec![10, 2, 1], vec![10, 1, 255]] {
        message.clear_and_parse(&len_field(1, b"a")).unwrap();
        let broken = [len_field(1, b"b"), len_field(1, b"c"), tail].concat();
        assert!(message.merge_from_bytes(&broken).is_err());
        // SAFETY: slot 0 holds a repeated string array owned by this live
        // fixture. Read it through the same view as a generated getter.
        let strings = unsafe {
            let array = message.get_ptr(Private).get_array_at_index(0).unwrap();
            pbrs::RepeatedView::<pbrs::ProtoString>::from_raw(Private, array)
        };
        assert_eq!(strings.len(), 3);
        for (i, value) in [b"a", b"b", b"c"].into_iter().enumerate() {
            assert_eq!(strings.get(i).unwrap().as_bytes(), value);
        }
        // A later merge can resume with a nonminimal tag. A wrong wire
        // type for this known field must still survive as unknown data.
        message.merge_from_bytes(&[138, 0, 0, 8, 7]).unwrap();
        assert_eq!(
            message.serialize().unwrap(),
            [10, 1, b'a', 10, 1, b'b', 10, 1, b'c', 10, 0, 8, 7]
        );
    }
}

#[test]
fn long_repeated_labels_keep_distinct_slots_and_validate_each_suffix() {
    let mut message = Fixture::default();
    let repeated = |number, ty| MiniField {
        repeated: true,
        ..field(number, ty)
    };
    let fields = vec![
        repeated(1, FieldType::String),
        repeated(2, FieldType::Bytes),
    ];
    let schema = Rc::new(table(fields, false));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);

    // The order changes across the run. Several slots hold equal payloads.
    let labels = [b"aa00", b"ba00", b"ca00", b"da00"];
    let sequence = [0, 1, 2, 1, 3, 0, 1, 3, 2];
    let label = |i: usize| labels[sequence[i % sequence.len()]];
    let prefix: Vec<_> = (0..83).flat_map(|i| len_field(1, label(i))).collect();
    let first = len_field(1, b"old");

    for tail in [
        vec![10],
        vec![10, 128],
        vec![10, 4, b'a', b'b', b'0'],
        [10, 4, b'a', 255, b'0', b'0'].repeat(8),
    ] {
        message.clear_and_parse(&first).unwrap();
        let invalid = [prefix.clone(), tail].concat();
        assert!(message.merge_from_bytes(&invalid).is_err());
        assert_eq!(
            message.serialize().unwrap(),
            [first.clone(), prefix.clone()].concat()
        );
    }

    // The next value has the same prefix and suffix as a known value.
    // A changed length, a non-minimal tag and a different field also
    // terminate the shortcut without consuming any data.
    for (raw, canonical) in [
        (
            [10, 4, b'a', b'z', b'0', b'0'].repeat(9),
            len_field(1, b"az00").repeat(9),
        ),
        ([10, 0].repeat(25), [10, 0].repeat(25)),
        (
            [138, 0, 132, 0, b'a', b'b', b'0', b'0'].repeat(8),
            len_field(1, b"ab00").repeat(8),
        ),
        (
            len_field(2, b"ab00").repeat(8),
            len_field(2, b"ab00").repeat(8),
        ),
    ] {
        message
            .clear_and_parse(&[prefix.clone(), raw].concat())
            .unwrap();
        assert_eq!(
            message.serialize().unwrap(),
            [prefix.clone(), canonical].concat()
        );
    }

    message.clear_and_parse(&first).unwrap();
    message.merge_from_bytes(&prefix).unwrap();
    // SAFETY: this fixture exclusively owns a live repeated string
    // array. Use the same mutator as a generated repeated field setter.
    let mut names = unsafe {
        let raw = message.get_ptr_mut(Private).get_array_at_index(0).unwrap();
        pbrs::RepeatedMut::<pbrs::ProtoString>::from_raw_inner(raw)
    };
    names.set(64, "edited");
    names.set(65, "also edited");
    names.set(65, "again");
    assert_eq!(names.get(0).unwrap().as_bytes(), b"old");
    for i in 0..83 {
        if i != 63 && i != 64 {
            assert_eq!(names.get(i + 1).unwrap().as_bytes(), label(i));
        }
    }
    names.clear();
    names.push("new");
    assert_eq!(message.serialize().unwrap(), len_field(1, b"new"));
}

#[test]
fn packed_integer_merges_keep_complete_values_before_an_invalid_varint() {
    // Field 8 starts with an unpacked 1 and a packed 128. A second run
    // adds -1 followed by a truncated or overflowing varint.
    let negative = [255, 255, 255, 255, 255, 255, 255, 255, 255, 1];
    for tail in [&[128][..], &[255; 10]] {
        let mut message = Fixture::parse(&[64, 1, 66, 2, 128, 1]).unwrap();
        let broken = len_field(8, &[&negative[..], tail].concat());
        assert!(message.merge_from_bytes(&broken).is_err());
        let kept = len_field(8, &[&[1, 128, 1][..], &negative].concat());
        assert_eq!(message.serialize().unwrap(), kept);
    }
}

#[test]
fn packed_integer_runs_preserve_boundaries_when_short_values_follow_wide_ones() {
    let negative = [255, 255, 255, 255, 255, 255, 255, 255, 255, 1];
    let short = [0, 1, 63, 127, 2, 3, 4, 5, 6, 7];
    for count in [7, 8, 9, 10] {
        // Start from a nonempty field and include a nonminimal encoded zero.
        let mut message = Fixture::parse(&[64, 1]).unwrap();
        let run = [&negative[..], &short[..count]].concat();
        message.merge_from_bytes(&len_field(8, &run)).unwrap();
        let second = [&[128, 0][..], &short].concat();
        message.merge_from_bytes(&len_field(8, &second)).unwrap();
        let expected = [&[1][..], &run, &[0], &short].concat();
        assert_eq!(message.serialize().unwrap(), len_field(8, &expected));
    }
    for prefix in [&[][..], &[1, 2][..]] {
        // Nine complete trailing bytes do not validate an overflowing
        // varint before them. Merge must still keep the complete prefix.
        let mut message = Fixture::parse(&[64, 7]).unwrap();
        let invalid = [prefix, &[255; 10], &short].concat();
        assert!(message.merge_from_bytes(&len_field(8, &invalid)).is_err());
        assert_eq!(
            message.serialize().unwrap(),
            len_field(8, &[&[7][..], prefix].concat())
        );
    }
}

#[test]
fn repeated_byte_indices_are_checked_against_their_array() {
    let mut message = Fixture::default();
    let schema = Rc::new(table(
        [1, 2]
            .map(|number| MiniField {
                repeated: true,
                ..field(number, FieldType::Bytes)
            })
            .to_vec(),
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    let wire = [10, 1, 1, 10, 1, 2, 18, 1, 3, 18, 1, 4];
    message.clear_and_parse(&wire).unwrap();
    let [FieldKind::Repeated(left), FieldKind::Repeated(right)] = message.root.slots[..2] else {
        panic!("expected two arrays")
    };
    // SAFETY: the message retains both arrays throughout. Each raw write
    // completes before reading a view, and no view outlives an edit.
    unsafe {
        let foreign = (*left).items.borrow()[0];
        let valid = (*right).items.borrow()[0];
        let FieldKind::ByteIndex { owner, .. } = valid else {
            panic!("expected compact bytes")
        };
        for invalid in [
            foreign,
            FieldKind::ByteIndex {
                owner,
                index: u32::MAX,
            },
        ] {
            (*right).items.borrow_mut()[0] = invalid;
            let view = pbrs::RepeatedView::<pbrs::ProtoBytes>::from_raw_ptr(right);
            assert_eq!(view.get(0), None);
            assert_eq!(view.get(1), Some([4].as_slice()));
            assert!(message.serialize().is_err());
            assert_eq!(message.serialized_len(), usize::MAX);
        }
        (*right).items.borrow_mut()[0] = valid;
        (*right).items.borrow_mut().swap(0, 1);
    }
    assert_eq!(
        message.serialize().unwrap(),
        [10, 1, 1, 10, 1, 2, 18, 1, 4, 18, 1, 3]
    );
}

#[test]
fn repeated_byte_runs_canonicalize_wide_tags_and_retain_only_complete_values() {
    for number in [1, 16, 2048, (1 << 29) - 1] {
        let mut message = Fixture::default();
        let schema = Rc::new(table(
            vec![MiniField {
                repeated: true,
                ..field(number, FieldType::Bytes)
            }],
            false,
        ));
        message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
        message._tables.push(schema);
        let mut wire = len_field(number, b"a");
        let mut tag = Vec::new();
        pbrs::rt::encode_tag(&mut tag, number, pbrs::rt::WIRE_LEN);
        wire.extend_from_slice(&tag);
        wire.extend([0x81, 0, b'b']);
        wire.extend(len_field(number, b""));
        let mut expected = [b"a".as_slice(), b"b", b""]
            .into_iter()
            .flat_map(|v| len_field(number, v))
            .collect::<Vec<_>>();
        if number == 1 {
            wire.extend([0x8a, 0, 1, b'c']);
            expected.extend(len_field(number, b"c"));
        }
        wire.extend(tag);
        wire.extend([2, 0xff]);
        assert!(message.clear_and_parse(&wire).is_err());
        assert_eq!(message.serialize().unwrap(), expected);
        assert_eq!(message.serialized_len(), expected.len());
    }
}

#[cfg(feature = "rust-out-extensions")]
#[test]
fn unregistered_unknown_bytes_freeze_extension_policy() {
    let wire = len_field(300, &[0xff]);
    let parsed = Fixture::parse(&wire).unwrap();
    assert_eq!(parsed.serialize().unwrap(), wire);
    assert!(pbrs::RustOutUtf8Extensions::default().install().is_err());
}

#[test]
fn raw_slots_clear_implicit_defaults_and_retain_explicit_zeros() {
    let mut message = Fixture::default();
    let schema = Rc::new(table(
        vec![
            MiniField {
                proto3_singular: true,
                ..field(1, FieldType::Int32)
            },
            field(2, FieldType::Int32),
        ],
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    // SAFETY: the fixture owns the table and slots for all accesses. No
    // outstanding view or mutable borrow spans a write.
    unsafe {
        let ptr = message.get_ptr_mut(Private);
        ptr.set_base_field_i32_at_index(0, 7);
        ptr.set_base_field_i32_at_index(1, 0);
        assert!(ptr.has_field_at_index(0));
        assert!(ptr.has_field_at_index(1));
        ptr.set_base_field_i32_at_index(0, 0);
        assert!(!ptr.has_field_at_index(0));
        assert_eq!(ptr.get_i32_at_index(0, 0), 0);
        assert_eq!(ptr.get_i32_at_index(1, 41), 0);
    }
    assert!(matches!(message.root.slots[0], FieldKind::Empty));
    assert_eq!(message.serialize().unwrap(), [16, 0]);
    // SAFETY: the message and table are still live and exclusively held.
    unsafe {
        let ptr = message.get_ptr_mut(Private);
        ptr.clear_field_at_index(1);
        assert_eq!(ptr.get_i32_at_index(1, 41), 41);
        assert!(!ptr.has_field_at_index(1));
    }
    assert!(message.serialize().unwrap().is_empty());
}

fn interleaved_strings() -> Fixture {
    let mut message = Fixture::default();
    let fields = [(1, FieldType::String), (33, FieldType::Bytes)].map(|(number, ty)| MiniField {
        repeated: true,
        ..field(number, ty)
    });
    let schema = Rc::new(table(Vec::from(fields), false));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    message
}

#[test]
fn interleaved_strings_keep_the_valid_prefix_and_merge_into_existing_arrays() {
    let mut message = interleaved_strings();
    let binary = len_field(33, b"\xff");
    let lambda = len_field(1, "λ".as_bytes());
    let long = len_field(33, &[0x55; 129]);
    for bad in [
        vec![10, 1, 0xff],
        vec![10, 2, 1],
        vec![10, 0x80],
        vec![0x8a],
    ] {
        let wire = [
            len_field(1, b"a"),
            binary.clone(),
            lambda.clone(),
            len_field(1, b""),
            len_field(33, b""),
            vec![0x8a, 0, 0x81, 0, b'b'],
            long.clone(),
            bad,
        ]
        .concat();
        assert!(message.clear_and_parse(&wire).is_err());
        drop(wire);
        let labels = [
            len_field(1, b"a"),
            lambda.clone(),
            len_field(1, b""),
            len_field(1, b"b"),
        ]
        .concat();
        let bytes = [binary.clone(), len_field(33, b""), long.clone()].concat();
        let expected = [labels.as_slice(), bytes.as_slice()].concat();
        assert_eq!(message.serialize().unwrap(), expected);
        assert_eq!(message.serialized_len(), expected.len());
        let [FieldKind::Repeated(left), FieldKind::Repeated(right)] = message.root.slots[..2]
        else {
            panic!("expected two arrays")
        };
        // SAFETY: root retains both arrays with no outstanding mutable borrow.
        unsafe {
            for array in [left, right] {
                assert!(
                    (*array)
                        .items
                        .borrow()
                        .iter()
                        .all(|slot| matches!(slot, FieldKind::ByteIndex { .. }))
                );
            }
        }
        message
            .merge_from_bytes(&[binary.clone(), lambda.clone(), binary.clone()].concat())
            .unwrap();
        let [FieldKind::Repeated(a), FieldKind::Repeated(b)] = message.root.slots[..2] else {
            panic!("expected two arrays")
        };
        assert_eq!((left, right), (a, b));
        assert_eq!(
            message.serialize().unwrap(),
            [
                labels,
                lambda.clone(),
                bytes,
                binary.clone(),
                binary.clone()
            ]
            .concat()
        );
    }
}

#[test]
fn interleaved_strings_are_local_to_nested_messages_and_groups() {
    let mut message = interleaved_strings();
    let sub = message.root.mt;
    let outer = Rc::new(table(
        vec![
            MiniField {
                sub,
                ..field(1, FieldType::Message)
            },
            MiniField {
                sub,
                ..field(2, FieldType::Group)
            },
        ],
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&outer));
    message._tables.push(outer);
    let nested = |v: u8| [len_field(1, &[v]), len_field(33, &[v]), len_field(1, b"")].concat();
    let canonical = |v: u8| [len_field(1, &[v]), len_field(1, b""), len_field(33, &[v])].concat();
    let wire = [len_field(1, &nested(b'm')), group_field(2, &nested(b'g'))].concat();
    message.clear_and_parse(&wire).unwrap();
    let expected = [
        len_field(1, &canonical(b'm')),
        group_field(2, &canonical(b'g')),
    ]
    .concat();
    assert_eq!(message.serialize().unwrap(), expected);
    assert_eq!(message.serialized_len(), expected.len());
}

#[test]
fn repeated_utf8_validation_respects_each_length_boundary() {
    let mut message = interleaved_strings();
    for len in [127, 128, 192, 256, 16383, 16384] {
        let valid = len_field(1, &vec![b'a'; len]);
        message.clear_and_parse(&valid.repeat(3)).unwrap();
        assert_eq!(message.serialize().unwrap(), valid.repeat(3));

        // Adjacent invalid values must not complete one another. A high-bit
        // length byte cannot participate in either string's validation.
        let mut left = vec![b'a'; len];
        left[len - 1] = 0xc2;
        let mut right = vec![b'a'; len];
        right[0] = 0x80;
        let bad = [valid.clone(), len_field(1, &left), len_field(1, &right)].concat();
        assert!(message.clear_and_parse(&bad).is_err());
        assert_eq!(message.serialize().unwrap(), valid);

        let mixed = [
            valid.clone(),
            len_field(33, b"x"),
            valid.clone(),
            len_field(1, &right),
        ]
        .concat();
        assert!(message.clear_and_parse(&mixed).is_err());
        assert_eq!(
            message.serialize().unwrap(),
            [valid.repeat(2), len_field(33, b"x")].concat()
        );
    }
    // Nonminimal two-byte lengths are accepted, but their payloads must
    // still be checked individually.
    assert!(
        message
            .clear_and_parse(&[10, 0x81, 0, b'a', 10, 0x81, 0, 0xc2])
            .is_err()
    );
    assert_eq!(message.serialize().unwrap(), len_field(1, b"a"));
}

#[test]
fn interleaved_empty_fields_keep_separate_byte_owners() {
    let mut message = interleaved_strings();
    let pair = [len_field(1, b""), len_field(33, b"")].concat();
    message.clear_and_parse(&pair.repeat(3)).unwrap();
    let [FieldKind::Repeated(left), FieldKind::Repeated(right)] = message.root.slots[..2] else {
        panic!("expected two arrays")
    };
    // SAFETY: both compact arrays remain owned by the message. No read
    // overlaps the slot replacement.
    unsafe {
        let token = (*left).items.borrow()[0];
        (*right).items.borrow_mut()[0] = token;
    }
    assert!(message.serialize().is_err());
}

#[test]
fn singular_bytes_check_owner_and_index_before_reading_the_payload() {
    let mut a = Fixture::default();
    let mut b = Fixture::default();
    let schema = Rc::new(table(vec![field(1, FieldType::Bytes)], false));
    for (msg, value) in [(&mut a, b'a'), (&mut b, b'b')] {
        msg.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
        msg._tables.push(schema.clone());
        msg.clear_and_parse(&len_field(1, &[value; 64])).unwrap();
    }
    let saved = b.root.slots[0];
    let FieldKind::ByteIndex { owner, .. } = saved else {
        panic!("expected indexed bytes")
    };
    for invalid in [
        a.root.slots[0],
        FieldKind::ByteIndex {
            owner,
            index: u32::MAX,
        },
    ] {
        b.root.slots[0] = invalid;
        assert!(b.serialize().is_err());
        assert_eq!(b.serialized_len(), usize::MAX);
    }
    b.root.slots[0] = saved;
    assert_eq!(b.serialize().unwrap(), len_field(1, &[b'b'; 64]));
}

#[test]
fn singular_wire_replacements_release_prior_owners() {
    let mut message = Fixture::default();
    let schema = Rc::new(table(
        vec![field(1, FieldType::Bytes), field(2, FieldType::String)],
        false,
    ));
    message.root.mt = MiniTablePtr(Rc::as_ptr(&schema));
    message._tables.push(schema);
    for i in 0..32u8 {
        message.merge_from_bytes(&len_field(1, &[i; 64])).unwrap();
        message
            .merge_from_bytes(&len_field(2, &[b'a'; 32]))
            .unwrap();
        assert_eq!(message.root.strs.len(), 2);
    }
    message.merge_from_bytes(&len_field(2, b"new")).unwrap();
    assert_eq!(message.root.strs.len(), 1);
    message.merge_from_bytes(&len_field(1, b"")).unwrap();
    assert!(message.root.strs.is_empty());
    message.clear_and_parse(&len_field(1, &[b'B'; 64])).unwrap();
    assert_eq!(message.root.strs.len(), 1);
    assert_eq!(message.serialize().unwrap(), len_field(1, &[b'B'; 64]));
}
