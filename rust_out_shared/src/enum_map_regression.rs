//! Additional pbrs regressions; the original upstream test files stay intact.

use crate::map_unittest_rust_proto::{MapEnum, TestMap};
use pbrs::{AsMut, AsView, IntoMut, IntoView, Parse, Serialize};

#[test]
fn enum_map_insert_iterate_mutate_and_roundtrip_unknown_values() {
    let mut msg = TestMap::new();
    {
        let mut map = msg.map_int32_enum_mut();
        assert!(map.insert(0, MapEnum::Foo));
        assert_eq!(map.len(), 1);
        assert_eq!(
            map.as_view().iter().collect::<Vec<_>>(),
            [(0, MapEnum::Foo)]
        );
        assert_eq!(map.get(0), Some(MapEnum::Foo));
        assert!(!map.insert(0, MapEnum::Baz));
        assert_eq!(map.as_view().values().collect::<Vec<_>>(), [MapEnum::Baz]);
        for number in [i32::MIN, -1, 42, i32::MAX] {
            assert!(map.insert(number, MapEnum::from(number)));
        }
        // Every mutable reborrow/view conversion must retain the enum codec.
        assert_eq!(map.as_mut().get(-1), Some(MapEnum::from(-1)));
        assert_eq!(map.as_mut().into_mut().get(42), Some(MapEnum::from(42)));
        assert_eq!(
            map.as_mut().into_view().get(i32::MAX),
            Some(MapEnum::from(i32::MAX))
        );
        assert_eq!(
            map.as_view().into_view().get(i32::MIN),
            Some(MapEnum::from(i32::MIN))
        );
    }
    let encoded = msg.serialize().unwrap();
    let mut decoded = TestMap::parse(&encoded).unwrap();
    let expected: Vec<_> = msg.map_int32_enum().iter().collect();
    assert_eq!(
        decoded.map_int32_enum().iter().collect::<Vec<_>>(),
        expected
    );
    assert_eq!(decoded.map_int32_enum().len(), expected.len());
    for (key, value) in expected {
        assert_eq!(decoded.map_int32_enum().get(key), Some(value));
    }
    assert!(decoded.map_int32_enum_mut().remove(-1));
    assert_eq!(decoded.map_int32_enum().get(-1), None);
    decoded.map_int32_enum_mut().clear();
    assert!(decoded.map_int32_enum().is_empty());
}

#[test]
fn enum_map_field_setter_and_read_views_preserve_codec() {
    let mut owned = pbrs::Map::<i32, MapEnum>::new();
    owned.insert(9, MapEnum::from(901));
    owned.insert(-9, MapEnum::Bar);
    let mut msg = TestMap::new();
    msg.set_map_int32_enum(owned);
    let first = msg.map_int32_enum();
    let second = first;
    assert_eq!(first.get(9), Some(MapEnum::from(901)));
    assert_eq!(
        second.iter().collect::<Vec<_>>(),
        [(9, MapEnum::from(901)), (-9, MapEnum::Bar)]
    );
    let parsed = TestMap::parse(&msg.serialize().unwrap()).unwrap();
    assert_eq!(parsed.map_int32_enum().get(9), Some(MapEnum::from(901)));
}

#[test]
fn repeated_enum_views_and_replacement_preserve_unknown_values() {
    use crate::unittest_proto3_rust_proto::{test_all_types::NestedEnum, TestAllTypes};
    let mut msg = TestAllTypes::new();
    {
        let mut values = msg.repeated_nested_enum_mut();
        values.push(NestedEnum::Foo);
        values.push(NestedEnum::from(i32::MIN));
        values.set(0, NestedEnum::from(42));
        assert_eq!(values.get(0), Some(NestedEnum::from(42)));
        assert_eq!(
            values.iter().collect::<Vec<_>>(),
            [NestedEnum::from(42), NestedEnum::from(i32::MIN)]
        );
        assert_eq!(
            values.as_mut().into_mut().get(1),
            Some(NestedEnum::from(i32::MIN))
        );
        assert_eq!(
            values.as_mut().into_view().get(0),
            Some(NestedEnum::from(42))
        );
        assert_eq!(
            values.as_view().into_view().get(1),
            Some(NestedEnum::from(i32::MIN))
        );
    }
    let parsed = TestAllTypes::parse(&msg.serialize().unwrap()).unwrap();
    assert_eq!(
        parsed.repeated_nested_enum().iter().collect::<Vec<_>>(),
        msg.repeated_nested_enum().iter().collect::<Vec<_>>()
    );
    msg.set_repeated_nested_enum(pbrs::Repeated::from_vec(vec![
        NestedEnum::from(-1),
        NestedEnum::Bar,
    ]));
    assert_eq!(
        msg.repeated_nested_enum().iter().collect::<Vec<_>>(),
        [NestedEnum::from(-1), NestedEnum::Bar]
    );
}

#[test]
fn closed_repeated_enum_parse_preserves_unknowns_without_holes() {
    use crate::unittest_rust_proto::{test_all_types::NestedEnum, TestAllTypes};
    // The upstream edition-2023 fixture has proto2-compatible CLOSED enums
    // and EXPANDED repeated encoding. Both wire encodings must be accepted.
    for wire in [
        &[0x98, 0x03, 1, 0x98, 0x03, 42, 0x98, 0x03, 2][..],
        &[0x9a, 0x03, 3, 1, 42, 2][..],
    ] {
        let mut msg = TestAllTypes::parse(wire).unwrap();
        let values = msg.repeated_nested_enum();
        assert_eq!(values.len(), 2);
        assert_eq!(values.get(0), Some(NestedEnum::Foo));
        assert_eq!(values.get(1), Some(NestedEnum::Bar));
        assert_eq!(values.get(2), None);
        let mut iter = values.iter();
        assert_eq!(iter.len(), 2);
        assert_eq!(iter.next(), Some(NestedEnum::Foo));
        assert_eq!(iter.size_hint(), (1, Some(1)));
        assert_eq!(iter.next(), Some(NestedEnum::Bar));
        assert_eq!(iter.len(), 0);
        assert_eq!(iter.next(), None);
        assert_eq!(iter.next(), None);
        let roundtrip = TestAllTypes::parse(&msg.serialize().unwrap()).unwrap();
        assert_eq!(
            roundtrip.repeated_nested_enum().iter().collect::<Vec<_>>(),
            [NestedEnum::Foo, NestedEnum::Bar]
        );
        {
            let mut values = msg.repeated_nested_enum_mut();
            values.set(1, NestedEnum::Neg);
            assert_eq!(values.as_mut().into_view().get(1), Some(NestedEnum::Neg));
            assert_eq!(values.len(), 2);
        }
        let with_negative = TestAllTypes::parse(&msg.serialize().unwrap()).unwrap();
        assert_eq!(
            with_negative
                .repeated_nested_enum()
                .iter()
                .collect::<Vec<_>>(),
            [NestedEnum::Foo, NestedEnum::Neg]
        );
        msg.repeated_nested_enum_mut().clear();
        // Unknown wire data belongs to the message, not the visible list;
        // clearing the list must not discard it.
        assert_eq!(msg.serialize().unwrap(), [0x98, 0x03, 42]);
        let only_unknown = TestAllTypes::parse(&msg.serialize().unwrap()).unwrap();
        assert!(only_unknown.repeated_nested_enum().is_empty());
    }
}

#[test]
fn closed_singular_enum_unknown_has_no_presence_and_survives_roundtrip() {
    use crate::unittest_rust_proto::{
        test_all_types::NestedEnum, TestAllTypes, TestRequiredEnum, TestRequiredOpenEnum,
    };
    // optional_nested_enum = 21; the second unknown has bits above i32 width.
    for unknown in [
        &[0xa8, 0x01, 42][..],
        &[0xa8, 0x01, 0xaa, 0x80, 0x80, 0x80, 0x10][..],
    ] {
        let msg = TestAllTypes::parse(unknown).unwrap();
        assert!(!msg.has_optional_nested_enum());
        assert_eq!(msg.optional_nested_enum(), NestedEnum::Foo);
        assert_eq!(msg.optional_nested_enum_opt(), None);
        assert_eq!(msg.serialize().unwrap(), unknown);
    }
    let wire = [0xa8, 0x01, 2, 0xa8, 0x01, 42];
    let msg = TestAllTypes::parse(&wire).unwrap();
    assert!(msg.has_optional_nested_enum());
    assert_eq!(msg.optional_nested_enum(), NestedEnum::Bar);
    let parsed = TestAllTypes::parse(&msg.serialize().unwrap()).unwrap();
    assert_eq!(parsed.optional_nested_enum(), NestedEnum::Bar);
    assert_eq!(parsed.serialize().unwrap(), wire);
    assert!(TestRequiredEnum::parse(&[8, 42]).is_err());
    let open = TestRequiredOpenEnum::parse(&[8, 42]).unwrap();
    assert!(open.has_required_enum());
    assert_eq!(i32::from(open.required_enum()), 42);
    assert_eq!(open.serialize().unwrap(), [8, 42]);
}

#[test]
fn closed_sparse_enum_descriptor_accepts_all_named_signed_numbers() {
    use crate::unittest_rust_proto::{SparseEnumMessage, TestSparseEnum};
    let enum_wire = |number: i32| {
        let mut wire = vec![8];
        let mut value = number as i64 as u64;
        while value >= 128 {
            wire.push((value as u8 & 127) | 128);
            value >>= 7;
        }
        wire.push(value as u8);
        wire
    };
    for number in [123i32, 62374, 12589234, -15, -53452, 0, 2] {
        let wire = enum_wire(number);
        let msg = SparseEnumMessage::parse(&wire).unwrap();
        assert!(msg.has_sparse_enum());
        assert_eq!(msg.sparse_enum(), TestSparseEnum::try_from(number).unwrap());
        assert_eq!(msg.serialize().unwrap(), wire);
    }
    for number in [1i32, -1, i32::MIN, i32::MAX] {
        let wire = enum_wire(number);
        let msg = SparseEnumMessage::parse(&wire).unwrap();
        assert!(!msg.has_sparse_enum());
        assert_eq!(msg.sparse_enum(), TestSparseEnum::SparseA);
        assert_eq!(msg.serialize().unwrap(), wire);
    }
}

#[test]
fn repeated_message_replacement_follows_the_array_after_fusion() {
    use crate::unittest_rust_proto::{
        test_all_types::NestedMessage, NestedTestAllTypes, TestAllTypes,
    };

    let mut donor = TestAllTypes::new();
    donor.repeated_nested_message_mut().push_default().set_bb(1);
    let mut root = NestedTestAllTypes::new();
    root.set_payload(donor);

    // The donor is gone. A raw repeated mutator must adopt the replacement
    // into the arena that now owns the array.
    let mut child = NestedMessage::new();
    child.set_bb(42);
    root.payload_mut()
        .repeated_nested_message_mut()
        .set(0, child);
    let bytes = root.serialize().unwrap();
    drop(root);
    let restored = NestedTestAllTypes::parse(&bytes).unwrap();
    assert_eq!(
        restored
            .payload()
            .repeated_nested_message()
            .get(0)
            .unwrap()
            .bb(),
        42
    );
}

#[test]
fn repeated_set_keeps_neighbors_and_owns_replacements() {
    use crate::unittest_rust_proto::{
        test_all_types::{NestedEnum as E, NestedMessage},
        TestAllTypes,
    };

    let mut seed = TestAllTypes::new();
    for (index, name) in ["", "b", "c", "d", "e"].into_iter().enumerate() {
        seed.repeated_fixed64_mut().push(index as u64);
        seed.repeated_nested_enum_mut().push(E::Foo);
        seed.repeated_string_mut().push(name);
        seed.repeated_bytes_mut().push(name.as_bytes());
        seed.repeated_nested_message_mut()
            .push_default()
            .set_bb(index as i32);
    }

    // Start with parsed slots, including the shared empty byte header.
    let mut edited = TestAllTypes::parse(&seed.serialize().unwrap()).unwrap();
    for (index, name) in [(0, "α"), (2, "γ"), (4, "ε")] {
        let mut child = NestedMessage::new();
        child.set_bb(10 + index as i32);
        edited.repeated_fixed64_mut().set(index, 10 + index as u64);
        edited.repeated_nested_enum_mut().set(index, E::Neg);
        edited.repeated_string_mut().set(index, name);
        edited.repeated_bytes_mut().set(index, name.as_bytes());
        edited.repeated_nested_message_mut().set(index, child);
    }

    let wire = edited.serialize().unwrap();
    let copy = edited.clone();
    drop(edited);
    let parsed = TestAllTypes::parse(&wire).unwrap();
    for msg in [&copy, &parsed] {
        let words = [10_u64, 1, 12, 3, 14];
        assert!(msg.repeated_fixed64().iter().eq(words));
        assert!(msg
            .repeated_nested_message()
            .iter()
            .map(|m| m.bb())
            .eq(words.map(|n| n as i32)));
        assert!(msg
            .repeated_nested_enum()
            .iter()
            .eq([E::Neg, E::Foo, E::Neg, E::Foo, E::Neg]));
        let names = ["α", "b", "γ", "d", "ε"].map(str::as_bytes);
        assert!(msg.repeated_string().iter().map(|s| s.as_bytes()).eq(names));
        assert!(msg.repeated_bytes().iter().eq(names));
    }
}

#[test]
fn cloned_repeated_bytes_and_strings_keep_edits_local() {
    use crate::unittest_rust_proto::TestRepeatedString;

    // The single-byte tags of fields 1 and 11 permit long-run reuse.
    // Include a partial final block and an opaque bytes payload.
    let mut wire = [10, 2, b'a', b'b'].repeat(145);
    wire.extend([90u8, 2, 0xff, 0].repeat(145));
    let mut source = TestRepeatedString::parse(&wire).unwrap();
    drop(wire);
    // Replace the original sampled header for strings and one alias for bytes.
    source.repeated_string1_mut().set(63, "source");
    source.repeated_bytes11_mut().set(117, b"source".as_slice());
    let mut copy = source.clone();
    let expected = source.serialize().unwrap();
    source.repeated_bytes11_mut().set(117, b"later".as_slice());
    drop(source);
    assert_eq!(copy.serialize().unwrap(), expected);

    for text in ["first", "again"] {
        copy.repeated_string1_mut().set(64, text);
        copy.repeated_bytes11_mut().set(63, text.as_bytes());
    }
    let parsed = TestRepeatedString::parse(&copy.serialize().unwrap()).unwrap();
    for msg in [&copy, &parsed] {
        for i in 0..145 {
            let label = match i {
                63 => "source",
                64 => "again",
                _ => "ab",
            };
            let bytes: &[u8] = match i {
                63 => b"again",
                117 => b"source",
                _ => &[0xff, 0],
            };
            assert_eq!(
                msg.repeated_string1().get(i).unwrap().as_bytes(),
                label.as_bytes()
            );
            assert_eq!(msg.repeated_bytes11().get(i).unwrap(), bytes);
        }
    }
}

// Joins arenas by hand, which only the default kernel offers.
#[cfg(not(feature = "fixed-kernel"))]
#[test]
fn empty_slots_in_long_runs_survive_fusion_and_edits() {
    use crate::unittest_rust_proto::{TestRepeatedString, TestRepeatedStringMut};
    use pbrs::__internal::Private;
    use pbrs::runtime::{Arena, MessageMutInner, UpbGetArena, UpbGetMessagePtrMut};

    // Interrupt the run 1–8 values after the first 64 entries.
    // Continue with seven nonempty values per block and a partial tail.
    for split in 65..=72 {
        let mut expected = TestRepeatedString::new();
        for i in 0..97 {
            let empty = i >= split && (i - split) % 8 == 0;
            let label = if empty {
                String::new()
            } else {
                format!("λ{i:06}")
            };
            let bytes = [0xff, i as u8];
            expected.repeated_string1_mut().push(label);
            expected
                .repeated_bytes11_mut()
                .push(if empty { &[][..] } else { &bytes[..] });
        }

        let copy = {
            let owner = Arena::new();
            let mut donor = TestRepeatedString::parse(&expected.serialize().unwrap()).unwrap();
            // The fixture has no generated parent. Transfer its arena and
            // bind the only remaining mutator to the owner of the pointer.
            let ptr = donor.get_ptr_mut(Private);
            // SAFETY: the donor is consumed and owner outlives the exclusive mutator.
            let mut fused = unsafe {
                owner.fuse(donor.get_arena(Private));
                drop(donor);
                TestRepeatedStringMut::from(MessageMutInner::wrap(ptr, &owner))
            };
            let label = fused.repeated_string1().get(split).unwrap();
            assert_eq!(label.as_bytes(), b"");
            assert!(fused.repeated_bytes11().get(split).unwrap().is_empty());
            fused.repeated_string1_mut().set(split, "edit");
            fused.repeated_bytes11_mut().set(split, b"edit".as_slice());
            let copy = fused.to_owned();
            fused.repeated_string1_mut().set(split, "later");
            fused.repeated_bytes11_mut().set(split, b"later".as_slice());
            copy
        };
        expected.repeated_string1_mut().set(split, "edit");
        expected
            .repeated_bytes11_mut()
            .set(split, b"edit".as_slice());
        assert_eq!(copy.serialize().unwrap(), expected.serialize().unwrap());
    }
}

// Joins arenas by hand, which only the default kernel offers.
#[cfg(not(feature = "fixed-kernel"))]
#[test]
fn distinct_and_paired_bytes_share_immutable_backing_until_edited() {
    check_cloned_buffers(false);
    check_cloned_buffers(true);
}

#[cfg(not(feature = "fixed-kernel"))]
fn check_cloned_buffers(paired: bool) {
    use crate::unittest_rust_proto::{TestRepeatedString, TestRepeatedStringMut};
    use pbrs::__internal::Private;
    use pbrs::runtime::{Arena, MessageMutInner, UpbGetArena, UpbGetMessagePtrMut};

    // Distinct values and offset pairs share both endpoints. The pairs
    // cross block boundaries, followed by mixed lengths and a single tail.
    let mut expected = TestRepeatedString::new();
    for i in 0..64u8 {
        let mut value = [0xff_u8; 8];
        value[3] = if paired { i.div_ceil(2) } else { i };
        expected.repeated_bytes11_mut().push(value.as_slice());
    }
    for len in [1, 7, 8, 9, 15, 16, 127, 128] {
        let pair = vec![0xfe_u8; len];
        expected.repeated_bytes11_mut().push(pair.as_slice());
        expected.repeated_bytes11_mut().push(pair.as_slice());
    }
    for i in 0..=255u8 {
        expected.repeated_bytes11_mut().push([0xfd, i].as_slice());
    }
    expected.repeated_bytes11_mut().push(b"tail".as_slice());
    if paired {
        for i in 168..176 {
            expected
                .repeated_bytes11_mut()
                .set(i, &[0xfc, (i / 2) as u8][..]);
        }
        for i in [255, 256] {
            expected.repeated_bytes11_mut().set(i, b"edge".as_slice());
        }
        for i in [260, 261] {
            expected.repeated_bytes11_mut().set(i, b"".as_slice());
        }
    }

    let mut copy = {
        let mut donor = TestRepeatedString::parse(&expected.serialize().unwrap()).unwrap();
        let mut copy = donor.clone();
        for i in 0..expected.repeated_bytes11().len() {
            let old = donor.repeated_bytes11().get(i).unwrap();
            let new = copy.repeated_bytes11().get(i).unwrap();
            assert_eq!(old, new);
            if !old.is_empty() {
                assert_eq!(old.as_ptr(), new.as_ptr());
            }
        }
        if paired {
            let bytes = copy.repeated_bytes11();
            for i in [1, 7, 61, 64, 70, 74, 168, 174, 255] {
                let first = bytes.get(i).unwrap();
                let second = bytes.get(i + 1).unwrap();
                assert_eq!(first, second);
            }
        }
        donor.repeated_bytes11_mut().set(63, b"donor".as_slice());
        assert_eq!(copy.serialize().unwrap(), expected.serialize().unwrap());
        copy.repeated_bytes11_mut().set(64, b"first".as_slice());
        assert_eq!(donor.repeated_bytes11().get(64).unwrap(), &[0xfe_u8]);
        assert_eq!(copy.repeated_bytes11().get(65).unwrap(), &[0xfe_u8]);
        copy
    };

    expected.repeated_bytes11_mut().set(64, b"first".as_slice());
    // Transfer ownership before applying further independent edits.
    let parent = Arena::new();
    let ptr = copy.get_ptr_mut(Private);
    // SAFETY: each donor is dropped immediately, leaving parent as sole owner.
    unsafe { parent.fuse(copy.get_arena(Private)) };
    drop(copy);
    for _ in 0..5 {
        let mut sibling = TestRepeatedString::parse(b"\x5a\x01z").unwrap();
        // SAFETY: this sibling has no other handles and drops here.
        unsafe { parent.fuse(sibling.get_arena(Private)) };
    }
    // SAFETY: ptr is exclusively borrowed from parent after the transfer.
    let mut copy = TestRepeatedStringMut::from(unsafe { MessageMutInner::wrap(ptr, &parent) });
    for i in [0, 7, 8, 63, 79, 80, 255, 256, 336] {
        copy.repeated_bytes11_mut().set(i, b"edited".as_slice());
        expected.repeated_bytes11_mut().set(i, b"edited".as_slice());
    }
    assert_eq!(copy.serialize().unwrap(), expected.serialize().unwrap());
}

// Generated messages and views implement Sync. Under Miri, even two reads
// catch a data race if the kernel uses RefCell for a collection's slots.
#[test]
fn scoped_collection_readers() {
    use crate::unittest_rust_proto::TestAllTypes;

    let mut values = TestAllTypes::new();
    values.repeated_int32_mut().push(7);
    values.repeated_bytes_mut().push(b"hello".as_slice());
    let wire = values.serialize().unwrap();
    let values = TestAllTypes::parse(&wire).unwrap();
    let mut map = TestMap::new();
    map.map_int32_int32_mut().insert(3, 5);
    let view = values.as_view();
    let entries = map.as_view();
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                assert_eq!(view.repeated_int32().get(0), Some(7));
                assert_eq!(view.repeated_bytes().get(0), Some(b"hello".as_slice()));
                assert_eq!(entries.map_int32_int32().get(3), Some(5));
                assert_eq!(values.clone().serialize().unwrap(), wire);
                assert_eq!(map.clone().map_int32_int32().len(), 1);
            });
        }
    });
}

#[test]
fn repeated_iterators_track_remaining_values_across_clones_and_edits() {
    use crate::unittest_rust_proto::TestRepeatedString;

    let mut wire = [10, 2, b'h', b'i'].repeat(64);
    for i in 0..32u8 {
        wire.extend([90, 1, i, 90, 0]);
    }
    let original = TestRepeatedString::parse(&wire).unwrap();
    drop(wire);
    let mut copy = original.clone();
    let mut strings = original.repeated_string1().iter();
    assert_eq!(strings.len(), 64);
    assert_eq!(strings.nth(62).unwrap().as_bytes(), b"hi");
    assert_eq!(strings.size_hint(), (1, Some(1)));
    assert_eq!(strings.next().unwrap().as_bytes(), b"hi");
    assert_eq!(strings.len(), 0);
    assert!(strings.next().is_none());
    assert!(strings.next().is_none());

    let mut bytes = original.repeated_bytes11().iter();
    copy.repeated_bytes11_mut().set(62, b"changed".as_slice());
    assert_eq!(bytes.nth(62).unwrap(), &[31]);
    assert_eq!(bytes.len(), 1);
    assert_eq!(bytes.next().unwrap(), b"");
    assert_eq!(bytes.len(), 0);
    assert!(bytes.next().is_none());
    let mut changed = copy.repeated_bytes11_mut().into_iter();
    assert_eq!(changed.nth(62), Some(b"changed".as_slice()));
    assert_eq!(changed.len(), 1);
    assert_eq!(changed.last().unwrap(), b"");
    copy.repeated_bytes11_mut().clear();
    assert!(copy.repeated_bytes11().iter().next().is_none());
    assert_eq!(original.repeated_bytes11().iter().count(), 64);
}

#[test]
fn repeated_byte_iteration_matches_indexed_reads_across_record_widths() {
    use crate::unittest_rust_proto::TestRepeatedString;

    // Include zero-length payloads, mixed lengths, inline storage, and the
    // boundary between one- and two-byte protobuf length prefixes.
    for lengths in [
        &[0; 16][..],
        &[3, 3],
        &[2, 0, 5],
        &[127; 5],
        &[128; 5],
        &[0, 127, 128, 1, 0],
    ] {
        let mut source = TestRepeatedString::new();
        for (i, &len) in lengths.iter().enumerate() {
            source
                .repeated_bytes11_mut()
                .push(vec![i as u8; len].as_slice());
        }
        let parsed = TestRepeatedString::parse(&source.serialize().unwrap()).unwrap();
        let mut copy = parsed.clone();
        drop(parsed);
        let mut iter = copy.repeated_bytes11().iter();
        for i in 0..lengths.len() {
            let remaining = lengths.len() - i;
            assert_eq!(iter.size_hint(), (remaining, Some(remaining)));
            assert_eq!(iter.next(), source.repeated_bytes11().get(i));
        }
        assert_eq!(iter.len(), 0);
        assert_eq!(iter.next(), None);
        assert_eq!(iter.next(), None);

        let values = copy.repeated_bytes11();
        let mid = lengths.len() / 2;
        let mut iter = values.iter();
        assert_eq!(iter.nth(mid), values.get(mid));
        assert_eq!(iter.count(), lengths.len() - mid - 1);
        assert_eq!(values.iter().last(), values.get(lengths.len() - 1));
        let mut iter = values.iter();
        assert_eq!(iter.nth(usize::MAX), None);
        assert_eq!(iter.len(), 0);
        assert_eq!(iter.next(), None);

        copy.repeated_bytes11_mut().set(1, b"edit".as_slice());
        assert_eq!(
            copy.repeated_bytes11().iter().nth(1),
            Some(b"edit".as_slice())
        );
    }
}
