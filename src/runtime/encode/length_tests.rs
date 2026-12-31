use super::*;
use crate::runtime::{Arena, MiniTable};

fn field(ty: FieldType) -> MiniField {
    MiniField {
        number: 16384,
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

fn check(field: MiniField, slot: FieldKind) {
    let mut encoded = Vec::new();
    encode_slot(&field, slot, &mut encoded);
    assert_eq!(
        slot_len(&field, slot, ROOT_BUDGET).unwrap(),
        encoded.len() as u64,
        "{field:?} {slot:?}"
    );
}

#[cfg(feature = "copy-counts")]
fn assert_emitted(bytes: usize, write: impl FnOnce()) {
    use crate::copy_counts::copy_counts;

    // Other tests can contribute to these process-wide counters.
    let before = copy_counts();
    write();
    let after = copy_counts();
    assert!(after.emit_calls > before.emit_calls);
    assert!(after.emit_bytes - before.emit_bytes >= bytes as u64);
}

#[cfg(feature = "copy-counts")]
#[test]
fn packed_fixed_emissions_count_payload_bytes() {
    // A short tag and length use push, so only the payload contributes.
    for (width, item) in [
        (FixedPacking::Bits32, FieldKind::U32(1)),
        (FixedPacking::Bits64, FieldKind::U64(1)),
    ] {
        for count in [1, 3] {
            let mut out = Vec::new();
            assert_emitted(width as usize * count, || {
                encode_fixed_packed(width, 1, &[item; 3][..count], &mut out);
            });
            assert_eq!(out.len(), 2 + width as usize * count);
        }
    }
}

#[cfg(feature = "copy-counts")]
#[test]
fn canonical_byte_runs_count_headers_and_payloads() {
    use crate::runtime::{ByteRun, RawArrayInner, byte_run::ArrayItems};

    fn check_replay(run: ByteRun, wire: &[u8]) {
        let array = RawArrayInner {
            items: ArrayItems::parsed(run),
            strs: Default::default(),
            owner: Default::default(),
        };
        let bytes = MiniField {
            number: 1,
            repeated: true,
            ..field(FieldType::Bytes)
        };
        let mut out = Vec::new();
        assert_emitted(wire.len(), || {
            encode_slot(&bytes, FieldKind::Repeated(&array), &mut out);
        });
        assert_eq!(out, wire);
    }

    let fixed = [10, 2, 1, 2].repeat(6);
    check_replay(ByteRun::fixed(&fixed, 2, 4, 6), &fixed);

    let wire = [10, 0, 10, 1, 1, 10, 2, 2, 3, 10, 3, 4, 5, 6];
    let ranges = vec![2..2, 4..5, 7..9, 11..14];
    let variable = ByteRun::variable(&wire, ranges, std::num::NonZeroU32::new(1)).unwrap();
    check_replay(variable, &wire);
}

#[cfg(feature = "copy-counts")]
#[test]
fn length_growth_counts_immediate_and_deferred_moves() {
    let payload = [8, 1].repeat(8_192);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out);

    // Write directly to the Vec so only length growth can count a copy.
    assert_emitted(128, || {
        encoder
            .delimited(1, |child| {
                child.out.extend_from_slice(&payload[..128]);
                Ok(())
            })
            .unwrap();
    });

    encoder
        .delimited(2, |parent| {
            parent.delimited(1, |child| {
                child.out.extend_from_slice(&payload);
                Ok(())
            })
        })
        .unwrap();
    // The suffix moves with the final child when its length expands.
    encoder.out.extend_from_slice(&[24, 1]);
    assert_emitted(payload.len() + 2, || encoder.finish());
}

#[test]
fn gathered_bytes_keep_canonical_tags_and_lengths() {
    let values = [0, 1, 127, 128, 16_383, 16_384].map(|n| vec![42; n]);
    let run = crate::runtime::ByteRun::gathered(values.iter().map(Vec::as_slice));
    for number in [1, 15, 16, 2047, 2048] {
        let mut expected = vec![8, 1];
        for value in &values {
            encode_len_field(&mut expected, number, value);
        }
        let mut actual = vec![8, 1];
        encode_variable_run(&mut actual, number, &run).unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn child_prefixes_widen_without_disturbing_adjacent_fields() {
    for len in [0, 1, 122, 123, 127, 128, 16_377, 16_378, 16_383, 16_384] {
        let payload: Vec<_> = (0..len).map(|n| n as u8).collect();
        let mut expected = vec![8, 42];
        let mut entry = vec![10, 1, b'k'];
        encode_len_field(&mut entry, 2, &payload);
        encode_len_field(&mut expected, 16_384, &entry);
        encode_len_field(&mut expected, 16_384, &[]);

        let mut actual = vec![8, 42];
        let mut encoder = Encoder::new(&mut actual);
        encoder
            .delimited(16_384, |entry| {
                encode_map_key(FieldType::String, b"k", entry.out);
                entry.delimited(2, |body| {
                    body.out.extend_from_slice(&payload);
                    Ok(())
                })
            })
            .unwrap();
        encoder.delimited(16_384, |_| Ok(())).unwrap();
        encoder.finish();
        assert_eq!(actual, expected, "payload length {len}");
    }
}

#[test]
fn long_children_and_siblings_expand_in_wire_order() {
    let mut actual = vec![8, 1];
    let mut expected = actual.clone();
    let mut encoder = Encoder::new(&mut actual);
    // At the last size, two widened children plus the middle field
    // put the parent exactly at the four-byte length boundary.
    for n in [16_383, 16_384, 16_385, (1 << 20) - 8] {
        let bytes = vec![n as u8; n];
        let mut body = Vec::new();
        encode_len_field(&mut body, 1, &bytes);
        encode_len_field(&mut body, 2, b"middle");
        encode_len_field(&mut body, 3, &bytes);
        encode_len_field(&mut expected, 128, &body);
        encoder
            .delimited(128, |parent| {
                for (number, data) in [(1, bytes.as_slice()), (2, b"middle"), (3, &bytes)] {
                    parent.delimited(number, |child| {
                        child.out.extend_from_slice(data);
                        Ok(())
                    })?;
                }
                Ok(())
            })
            .unwrap();
    }
    encode_len_field(&mut expected, 129, b"tail");
    encode_len_field(encoder.out, 129, b"tail");
    encoder.finish();
    assert_eq!(actual, expected);
}

#[test]
fn sizing_and_writing_bound_a_live_chain_even_when_the_leaf_is_empty() {
    let table = MiniTable::new(vec![field(FieldType::Message)], false, false);
    let arena = Arena::new();
    let mut root = arena.alloc_msg(MiniTablePtr(&table));
    for edges in 0..=crate::RECURSION_LIMIT {
        let mut encoded = Vec::new();
        let written = encode_msg(root, &mut encoded, ROOT_BUDGET);
        let length = message_len(root, ROOT_BUDGET);
        if edges < crate::RECURSION_LIMIT {
            written.unwrap();
            assert_eq!(length.unwrap(), encoded.len() as u64);
        } else {
            assert_eq!(written.unwrap_err(), length.unwrap_err());
        }
        let parent = arena.alloc_msg(MiniTablePtr(&table));
        // SAFETY: a fresh arena node is exclusively borrowed for linking;
        // all previously allocated descendants remain stable in the arena.
        let node = unsafe { &mut *parent };
        node.slots[0] = FieldKind::Msg(root);
        root = parent;
    }
}

#[test]
fn sparse_slots_preserve_repeated_unknown_and_explicit_default_values() {
    let words = MiniField {
        number: 1,
        repeated: true,
        packed: true,
        ..field(FieldType::Fixed32)
    };
    let table = MiniTable::new(
        vec![
            words,
            MiniField {
                number: 2,
                ..field(FieldType::Int32)
            },
            MiniField { number: 3, ..words },
            MiniField { number: 4, ..words },
        ],
        false,
        false,
    );
    let arena = Arena::new();
    let raw = arena.alloc_array();
    crate::runtime::kernel_array_push(raw, 0x0403_0201u32, Some(&arena), None);
    let mut message = MsgData {
        mt: MiniTablePtr(&table),
        slots: vec![FieldKind::Repeated(raw), FieldKind::Empty, FieldKind::Empty].into(),
        strs: Default::default(),
        unknown: Default::default(),
    };
    message
        .unknown
        .fields
        .push(crate::wire::UnknownField::Varint {
            number: 5,
            value: 7,
        });
    let mut encoded = Vec::new();
    encode_msg(&message, &mut encoded, ROOT_BUDGET).unwrap();
    assert_eq!(encoded, [10, 4, 1, 2, 3, 4, 40, 7]);
    assert_eq!(
        message_len(&message, ROOT_BUDGET).unwrap(),
        encoded.len() as u64
    );

    // An explicitly present scalar still contributes its default value.
    message.slots[1] = FieldKind::I32(0);
    encoded.clear();
    encode_msg(&message, &mut encoded, ROOT_BUDGET).unwrap();
    assert_eq!(encoded, [10, 4, 1, 2, 3, 4, 16, 0, 40, 7]);
    assert_eq!(
        message_len(&message, ROOT_BUDGET).unwrap(),
        encoded.len() as u64
    );
}

#[test]
fn uint32_map_keys_use_unsigned_varints() {
    let mut encoded = Vec::new();
    encode_map_key(FieldType::UInt32, &u32::MAX.to_le_bytes(), &mut encoded);
    assert_eq!(encoded, [8, 255, 255, 255, 255, 15]);
    assert_eq!(map_key_len(FieldType::UInt32, &u32::MAX.to_le_bytes()), 6);
}

#[test]
fn packed_int64_size_matches_writing_decoded_and_edited_slots() {
    use FieldKind::{I32, I64, U32, U64};
    let f = MiniField {
        number: 16,
        repeated: true,
        packed: true,
        ..field(FieldType::Int64)
    };
    let arena = Arena::new();
    let raw = arena.alloc_array();
    // SAFETY: the arena retains this array until the end of the test.
    let items = unsafe { &(*raw).items };
    for n in [0, 1, 127, 128, 16_383, 16_384] {
        *items.borrow_mut() = vec![I64(1); n].into();
        for extra in [
            None,
            Some(I64(i64::MIN)),
            Some(I64(128)),
            Some(U64(u64::MAX)),
            Some(I32(-1)),
            Some(U32(u32::MAX)),
        ] {
            items.borrow_mut().extend(extra);
            let mut encoded = Vec::new();
            encode_packed(&f, &items.borrow(), &mut encoded);
            assert_eq!(
                slot_len(&f, FieldKind::Repeated(raw), ROOT_BUDGET).unwrap(),
                encoded.len() as u64
            );
        }
    }
}

#[test]
fn packed_signed_fixed_fields_mix_decoded_and_edited_slots() {
    let cases: &[(FieldType, &[FieldKind], &[u8])] = &[
        (
            FieldType::SFixed32,
            &[
                FieldKind::U32(0x1234_5678),
                FieldKind::I32(-1),
                FieldKind::U32(0),
            ],
            &[0x78, 0x56, 0x34, 0x12, 255, 255, 255, 255, 0, 0, 0, 0],
        ),
        (
            FieldType::SFixed64,
            &[
                FieldKind::I64(i64::MIN),
                FieldKind::U64(0x0102_0304_0506_0708),
            ],
            &[0, 0, 0, 0, 0, 0, 0, 0x80, 8, 7, 6, 5, 4, 3, 2, 1],
        ),
    ];
    for &(ty, items, payload) in cases {
        let f = MiniField {
            repeated: true,
            packed: true,
            ..field(ty)
        };
        let mut expected = Vec::new();
        encode_len_field(&mut expected, f.number, payload);
        let mut encoded = Vec::new();
        encode_packed(&f, items, &mut encoded);
        assert_eq!(encoded, expected, "{ty:?}");
    }
}

#[test]
fn packed_varints_keep_the_growth_of_a_single_payload_append() {
    use FieldKind::{I32, I64, U32, U64};
    let cases = [
        (FieldType::Int32, U32(u32::MAX), u64::MAX),
        (FieldType::Enum, I32(-1), u64::MAX),
        (FieldType::Int64, I64(i64::MIN), 1 << 63),
        (FieldType::UInt32, I32(-1), u64::from(u32::MAX)),
        (FieldType::UInt64, U64(u64::MAX), u64::MAX),
        (FieldType::SInt32, I32(i32::MIN), u64::from(u32::MAX)),
        (FieldType::SInt64, I64(i64::MIN), u64::MAX),
    ];
    for (ty, wide, value) in cases {
        let f = MiniField {
            number: 7,
            repeated: true,
            packed: true,
            ..field(ty)
        };
        let mut payload = vec![0];
        encode_varint(&mut payload, value);
        payload.push(0);
        for (capacity, used) in [(0, 0), (8, 6), (8, 7), (8, 8), (16, 8), (64, 15)] {
            let prefix = || {
                let mut bytes = Vec::with_capacity(capacity);
                bytes.resize(used, 42);
                bytes
            };
            let mut expected = prefix();
            reserve_packed(&mut expected, f.number, payload.len() as u64);
            encode_len_field(&mut expected, f.number, &payload);
            let mut actual = prefix();
            encode_packed(&f, &[I32(0), wide, I32(0)], &mut actual);
            assert_eq!(actual, expected, "{ty:?}");
            assert_eq!(
                actual.capacity(),
                expected.capacity(),
                "{ty:?} {used}/{capacity}"
            );
        }
    }
}

#[test]
fn packed_fields_preserve_wire_bits_at_length_boundaries() {
    let cases: &[(FieldType, FieldKind, &[u8])] = &[
        (
            FieldType::Fixed32,
            FieldKind::U32(0x1234_5678),
            &[0x78, 0x56, 0x34, 0x12],
        ),
        (
            FieldType::SFixed32,
            FieldKind::I32(i32::MIN),
            &[0, 0, 0, 0x80],
        ),
        (
            FieldType::Float,
            FieldKind::F32(f32::from_bits(0x7fa1_2345)),
            &[0x45, 0x23, 0xa1, 0x7f],
        ),
        (
            FieldType::Fixed64,
            FieldKind::U64(0x0102_0304_0506_0708),
            &[8, 7, 6, 5, 4, 3, 2, 1],
        ),
        (FieldType::SFixed64, FieldKind::I64(-1), &[0xff; 8]),
        (
            FieldType::Double,
            FieldKind::F64(-0.0),
            &[0, 0, 0, 0, 0, 0, 0, 0x80],
        ),
        (FieldType::Bool, FieldKind::Bool(false), &[0]),
        (FieldType::Bool, FieldKind::Bool(true), &[1]),
        (FieldType::SInt32, FieldKind::I32(-1), &[1]),
        (FieldType::SInt64, FieldKind::I64(-65), &[129, 1]),
        (FieldType::Int32, FieldKind::I32(128), &[128, 1]),
        (FieldType::Int64, FieldKind::I64(129), &[129, 1]),
        (FieldType::UInt32, FieldKind::U32(1), &[1]),
        (FieldType::UInt64, FieldKind::U64(255), &[255, 1]),
        (FieldType::Enum, FieldKind::I32(0), &[0]),
    ];
    for &(ty, value, bytes) in cases {
        let f = MiniField {
            repeated: true,
            packed: true,
            ..field(ty)
        };
        for n in [0, 1, 127 / bytes.len(), 128 / bytes.len()] {
            let array = crate::runtime::RawArrayInner {
                items: vec![value; n].into(),
                strs: Default::default(),
                owner: Default::default(),
            };
            let slot = FieldKind::Repeated(&array);
            let mut expected = vec![8, 1];
            if n != 0 {
                encode_len_field(&mut expected, f.number, &bytes.repeat(n));
            }
            let mut actual = vec![8, 1];
            encode_slot(&f, slot, &mut actual);
            assert_eq!(actual, expected, "{ty:?} {n}");
            assert_eq!(
                slot_len(&f, slot, ROOT_BUDGET).unwrap(),
                (expected.len() - 2) as u64
            );
        }
    }
}

#[test]
fn scalar_and_packed_lengths_cover_varint_boundaries_and_bit_patterns() {
    let arena = Arena::new();
    let types = [
        FieldType::Double,
        FieldType::Float,
        FieldType::Int32,
        FieldType::Int64,
        FieldType::UInt32,
        FieldType::UInt64,
        FieldType::SInt32,
        FieldType::SInt64,
        FieldType::Fixed32,
        FieldType::Fixed64,
        FieldType::SFixed32,
        FieldType::SFixed64,
        FieldType::Bool,
        FieldType::Enum,
    ];
    let values = [
        FieldKind::I32(-1),
        FieldKind::I32(i32::MIN),
        FieldKind::I64(i64::MIN),
        FieldKind::U64(u64::MAX),
        FieldKind::U32(127),
        FieldKind::U32(128),
        FieldKind::F32(f32::NAN),
        FieldKind::F64(f64::NEG_INFINITY),
        FieldKind::Bool(true),
    ];
    let array = arena.alloc_array();
    // SAFETY: the arena owns this live array and no other borrow exists.
    unsafe { (*array).items.borrow_mut().extend(values) };
    for ty in types {
        for value in values {
            check(field(ty), value);
        }
        for packed in [false, true] {
            check(
                MiniField {
                    repeated: true,
                    packed,
                    ..field(ty)
                },
                FieldKind::Repeated(array),
            );
        }
    }
}

#[test]
fn nested_group_map_bytes_and_unknown_lengths_match_wire_output() {
    let arena = Arena::new();
    let table = MiniTable::new(vec![field(FieldType::Int32)], false, true);
    let child = arena.alloc_msg(MiniTablePtr(&table));
    // SAFETY: the child and its table live for this entire test.
    unsafe {
        let data = &mut *child;
        data.slots[0] = FieldKind::I32(-1);
        data.unknown
            .fields
            .push(crate::wire::UnknownField::LengthDelimited {
                number: 20,
                value: vec![1; 128],
            });
    }
    for ty in [FieldType::Group, FieldType::Message] {
        check(field(ty), FieldKind::Msg(child));
    }
    let bytes = arena.alloc_bytes(vec![1; 128]);
    check(field(FieldType::Bytes), FieldKind::Bytes(bytes));
    let map = arena.alloc_map();
    // SAFETY: both map values refer to live arena-owned storage.
    unsafe {
        (*map).entries.borrow_mut().extend([
            (vec![0xff; 8], FieldKind::Msg(child)),
            (vec![], FieldKind::Msg(child)),
        ])
    };
    for ty in [
        FieldType::String,
        FieldType::Bool,
        FieldType::SInt32,
        FieldType::SInt64,
        FieldType::Int32,
        FieldType::UInt32,
        FieldType::Int64,
        FieldType::UInt64,
        FieldType::Fixed32,
        FieldType::Fixed64,
    ] {
        let entry = MiniTable::new(
            vec![
                MiniField {
                    number: 1,
                    ..field(ty)
                },
                MiniField {
                    number: 2,
                    ..field(FieldType::Message)
                },
            ],
            true,
            true,
        );
        check(
            MiniField {
                is_map: true,
                sub: MiniTablePtr(&entry),
                ..field(FieldType::Message)
            },
            FieldKind::Map(map),
        );
    }
    let mut encoded = Vec::new();
    encode_msg(child, &mut encoded, ROOT_BUDGET).unwrap();
    assert_eq!(
        message_len(child, ROOT_BUDGET).unwrap(),
        encoded.len() as u64
    );
}

#[test]
fn spans_of_a_frame_are_copied_exactly() {
    let bytes: Vec<u8> = (1..=40).collect();
    for len in (0..=18).chain([40]) {
        // With just enough room, and with room for a whole block.
        for room in [len, len + 15, 64] {
            let mut out = Vec::with_capacity(1 + room);
            out.push(0);
            put_part(&mut out, &bytes[..len]);
            put_part(&mut out, &bytes[..1]);
            assert_eq!(out, [&[0], &bytes[..len], &[1]].concat());
        }
    }
}
