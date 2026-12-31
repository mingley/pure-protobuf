use super::maps::MapFields;
use super::*;
use crate::runtime::encode::encode_slot;
use crate::runtime::{Arena, FieldType, MiniField, MiniTablePtr};
use crate::wire::WIRE_LEN;

fn string_field(repeated: bool) -> MiniField {
    MiniField {
        number: 1,
        ty: FieldType::String,
        repeated,
        packed: false,
        proto3_singular: false,
        required: false,
        is_map: false,
        sub: MiniTablePtr::dangling(),
        closed_enum: None,
        oneof_group: 0,
    }
}

#[test]
fn recursion_descent_checks_the_limit_before_incrementing() {
    assert_eq!(descend(crate::RECURSION_LIMIT - 1).unwrap(), 100);
    assert!(descend(crate::RECURSION_LIMIT).is_err());
    assert!(descend(crate::RECURSION_LIMIT + 1).is_err());
    assert!(descend(u32::MAX).is_err());
}

#[test]
fn message_value_at_the_limit_is_rejected_before_null_table_access() {
    let arena = Arena::new();
    let mut context = DecodeContext::new(&arena, true);
    let field = MiniField {
        ty: FieldType::Message,
        ..string_field(false)
    };
    assert!(field.sub.0.is_null());
    let mut pos = 0;
    // A present empty LEN message would otherwise allocate and enter the
    // null-MiniTable no-op parser. At entry depth 100, value depth 101 must
    // fail before either action, even though the payload is empty.
    assert!(
        decode_one(
            &field,
            &[0],
            &mut pos,
            WIRE_LEN,
            &mut context,
            crate::RECURSION_LIMIT,
            false,
        )
        .is_err()
    );
    assert_eq!(pos, 1);
}

#[test]
fn generated_utf8_policies_validate_each_string_in_its_own_table() {
    use crate::runtime::{MiniTable, build_mini_table, link_mini_table};

    fn table(descriptor: &'static str) -> Box<MiniTable> {
        // SAFETY: valid upb 35.1 MiniDescriptors. This test owns
        // each fresh Box, keeping all linked tables live through parsing.
        unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) }
    }
    fn accepts(table: &MiniTable, wire: &[u8]) -> bool {
        let arena = Arena::new();
        let message = arena.alloc_msg(MiniTablePtr(table));
        parse_into(message, wire, &arena, true, 0).is_ok()
    }

    let pairs = table("%1T1T"); // map<string, string>, both VERIFY
    let blobs = table("%1T0"); // map<string, bytes>, key VERIFY
    let mut uniform = table("$1TETGG0"); // string, repeated string, maps, bytes
    unsafe {
        link_mini_table(
            MiniTablePtr(&raw mut *uniform),
            &[MiniTablePtr(&*pairs), MiniTablePtr(&*blobs)],
            &[],
        );
    }
    for wire in [
        &[0x0a, 1, 0xff][..],            // singular
        &[0x12, 1, b'x', 0x12, 1, 0xff], // second repeated element
        &[0x1a, 3, 0x0a, 1, 0xff],       // map key
        &[0x1a, 3, 0x12, 1, 0xff],       // map value
        &[0x22, 3, 0x0a, 1, 0xff],       // map<string, bytes> key
    ] {
        assert!(!accepts(&uniform, wire), "{wire:x?}");
    }
    assert!(accepts(&uniform, &[0x22, 3, 0x12, 1, 0xff])); // bytes value
    assert!(accepts(&uniform, &[0x2a, 1, 0xff])); // singular bytes
    assert!(accepts(&uniform, &[0x12, 2, 0xc2, 0xa3])); // valid UTF-8
    assert!(!accepts(&table("$M1E"), &[0x12, 1, 0xff])); // message-wide VERIFY
    assert!(accepts(&table("$1E"), &[0x12, 1, 0xff])); // NONE

    // Edition 2023, protoc 35.1. Swap VERIFY and NONE on a singular
    // string and a repeated sibling without changing either field type.
    for (descriptor, first_strict) in [("$1TE", true), ("$1ET", false)] {
        let mixed = table(descriptor);
        assert_eq!(accepts(&mixed, &[0x0a, 1, 0xff]), !first_strict);
        assert_eq!(
            accepts(&mixed, &[0x12, 1, b'x', 0x12, 1, 0xff]),
            first_strict
        );
        assert!(accepts(&mixed, &[0x0a, 0, 0x12, 2, 0xc2, 0xa3]));
    }

    // Retain the linked entry's per-field policy for both key and value.
    for (descriptor, key_strict) in [("%1T1", true), ("%11T", false)] {
        let entry = table(descriptor);
        let mut parent = table("$G");
        parent.fields[0].sub = MiniTablePtr(&*entry);
        parent.fields[0].is_map = true;
        assert_eq!(accepts(&parent, &[0x0a, 3, 0x0a, 1, 0xff]), !key_strict);
        assert_eq!(accepts(&parent, &[0x0a, 3, 0x12, 1, 0xff]), key_strict);
    }
}

#[test]
fn byte_runs_share_only_immutable_headers_across_edits_and_fusion() {
    use crate::runtime::{MiniTable, kernel_clone_msg, kernel_repeated_set};
    use crate::string::ProtoBytes;

    let mut field = string_field(true);
    field.ty = FieldType::Bytes;
    let table = MiniTable::new(vec![field], false, true);
    let original = Arena::new();
    let raw = original.alloc_msg(MiniTablePtr(&table));
    let mut wire = Vec::new();
    for i in 0..MIN_BYTE_RUN {
        let len = i % 17 + 1;
        wire.extend([10, len as u8]);
        wire.extend(std::iter::repeat_n(0xff - i as u8, len));
        if i % 7 == 6 {
            wire.extend([10, 0]);
        }
    }
    parse_into(raw, &wire, &original, true, 0).unwrap();
    let first = Arena::new();
    let second = Arena::new();
    let a = kernel_clone_msg(raw, &first);
    let b = kernel_clone_msg(a, &second);
    // SAFETY: each pointer comes from a live arena containing a repeated
    // bytes field. No views span replacement or dropping that arena.
    let array = |message: *mut MsgData| {
        let FieldKind::Repeated(array) = (unsafe { &*message }).slots[0] else {
            panic!("expected a repeated field")
        };
        array
    };
    let encode = |message| {
        let mut out = Vec::new();
        encode_slot(&field, FieldKind::Repeated(array(message)), &mut out);
        out
    };
    let parent = Arena::new();
    // SAFETY: parent owns the transferred pointers for all subsequent uses.
    unsafe { parent.fuse(&first) };
    drop(first);
    let edited = Arena::new();
    let mut expected = wire.clone();
    expected[2] = 42;
    // SAFETY: each live array has its own slots and edit storage.
    unsafe {
        let bytes = (*array(raw)).items.untouched().unwrap();
        assert_eq!(
            bytes.owner(),
            (*array(a)).items.untouched().unwrap().owner()
        );
        assert_eq!(
            bytes.owner(),
            (*array(b)).items.untouched().unwrap().owner()
        );
        let mut original = crate::RepeatedMut::<ProtoBytes>::from_raw_inner(array(raw));
        original.set(0, ProtoBytes::from(b"x"));
        original.clear();
        original.push(ProtoBytes::from(b"y"));
        kernel_repeated_set(array(a), 0, ProtoBytes::from(&[42]), None);
    }
    assert_eq!(encode(raw), [10, 1, b'y']);
    drop(original);
    let c = kernel_clone_msg(a, &edited);
    drop(parent);
    assert_eq!(encode(c), expected);
    assert_eq!(encode(b), wire);
    parse_into(b, &[10, 1, 7], &second, true, 0).unwrap();
    wire.extend([10, 1, 7]);
    let last = Arena::new();
    let d = kernel_clone_msg(b, &last);
    drop(second);
    assert_eq!(encode(d), wire);
}

#[test]
fn byte_runs_preserve_valid_prefixes_and_verify_string_tails() {
    use crate::runtime::MiniTable;
    let field = string_field(true);
    let table = MiniTable::new(vec![field], false, true);
    let mut valid = Vec::new();
    for i in 0..MIN_BYTE_RUN {
        valid.extend([10, 2, (i / 128) as u8, (i % 128) as u8]);
    }
    for tail in [&[10, 1, 255][..], &[10, 2, 3], &[10], &[10, 128]] {
        let arena = Arena::new();
        let raw = arena.alloc_msg(MiniTablePtr(&table));
        let input = [valid.as_slice(), tail].concat();
        assert!(parse_into(raw, &input, &arena, true, 0).is_err());
        let mut out = Vec::new();
        // SAFETY: the arena owns this message and every retained slot.
        encode_slot(&field, (unsafe { &*raw }).slots[0], &mut out);
        assert_eq!(out, valid);
    }
}

#[test]
fn parsed_string_storage_is_owned_by_the_arena() {
    let arena = Arena::new();
    let mut context = DecodeContext::new(&arena, true);
    let mut pos = 0;
    let field = string_field(false);
    let kind = decode_one(
        &field,
        &[1, b'a'],
        &mut pos,
        WIRE_LEN,
        &mut context,
        0,
        false,
    )
    .expect("decode");
    let mut encoded = Vec::new();
    encode_slot(&field, kind, &mut encoded);
    assert_eq!(encoded, [0x0a, 1, b'a']);
}

#[test]
fn omitted_map_messages_get_independent_arena_children_at_the_wire_depth_limit() {
    use crate::runtime::{MiniTable, build_mini_table, link_mini_table};

    fn table(descriptor: &'static str) -> Box<MiniTable> {
        // SAFETY: these are generated descriptors. Each fresh Box remains
        // exclusively owned by the test and outlives its linked messages.
        unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) }
    }
    let child = table("$(");
    let mut entry = table("%(3");
    let mut parent = table("$G");
    unsafe {
        link_mini_table(MiniTablePtr(&raw mut *entry), &[MiniTablePtr(&*child)], &[]);
        link_mini_table(
            MiniTablePtr(&raw mut *parent),
            &[MiniTablePtr(&*entry)],
            &[],
        );
    }
    let arena = Arena::new();
    let data = arena.alloc_msg(MiniTablePtr(&*parent));
    let depth = crate::RECURSION_LIMIT - 1;
    parse_into(data, &[10, 2, 8, 1, 10, 2, 8, 2], &arena, true, depth).unwrap();
    // SAFETY: parsing produced both entries in this live arena.
    let FieldKind::Map(raw) = (unsafe { &*data }).slots[0] else {
        panic!("missing map")
    };
    let stored = unsafe { &*raw }.entries.borrow();
    let [(_, FieldKind::Msg(a)), (_, FieldKind::Msg(b))] = stored.as_slice() else {
        panic!("each omitted value must have a typed message");
    };
    assert!(!a.is_null() && !b.is_null());
    assert_ne!(a, b);
    assert!(!(unsafe { &**a }).slots.iter().any(FieldKind::is_present));
    drop(stored);
    // Encoding a child on the wire introduces another recursion level.
    let other = arena.alloc_msg(MiniTablePtr(&*parent));
    assert!(parse_into(other, &[10, 2, 18, 0], &arena, true, depth).is_err());
}

#[test]
fn omitted_scalar_map_values_encode_the_explicit_zero_for_their_wire_type() {
    use crate::runtime::build_mini_table;

    // protoc 35.1 proto3 map<int32, T> mini descriptors. Compare both
    // paths including their wire representation; an Empty slot emits
    // nothing, whereas a typed zero must re-encode field 2.
    for (descriptor, explicit) in [
        ("%(P P", &[17, 0, 0, 0, 0, 0, 0, 0, 0][..]), // double
        ("%(P!P", &[21, 0, 0, 0, 0]),                 // float
        ("%(P#P", &[21, 0, 0, 0, 0]),                 // fixed32
        ("%(P$P", &[17, 0, 0, 0, 0, 0, 0, 0, 0]),     // fixed64
        ("%(P%P", &[21, 0, 0, 0, 0]),                 // sfixed32
        ("%(P&P", &[17, 0, 0, 0, 0, 0, 0, 0, 0]),     // sfixed64
        ("%(P(P", &[16, 0]),
        ("%(P)P", &[16, 0]), // int32, uint32
        ("%(P*P", &[16, 0]),
        ("%(P+P", &[16, 0]), // sint32, int64
        ("%(P,P", &[16, 0]),
        ("%(P-P", &[16, 0]), // uint64, sint64
        ("%(P/P", &[16, 0]), // bool
        ("%(P0P", &[18, 0]),
        ("%(P1X", &[18, 0]), // bytes, string
    ] {
        // SAFETY: the generated entry table is exclusively owned by this
        // test, stays live through encoding, and has no linked children.
        let table = unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) };
        let arena = Arena::new();
        let mut context = DecodeContext::new(&arena, true);
        for payload in [&[][..], explicit] {
            let (_, value) = MapFields::new(Some(&table))
                .decode(payload, &mut context, 1)
                .unwrap()
                .unwrap();
            let mut bytes = Vec::new();
            encode_slot(&table.fields[1], value, &mut bytes);
            assert_eq!(bytes, explicit, "{descriptor}");
        }
    }
}

#[test]
fn ordered_scalar_maps_match_reordered_and_duplicate_fields() {
    use crate::runtime::MiniTable;
    use FieldType::*;

    fn payload(number: u8, ty: FieldType) -> Vec<u8> {
        let wire = field_wire_type(ty);
        let mut data = vec![(number << 3) | wire as u8];
        match wire {
            WIRE_VARINT => data.extend([129, 1]),
            WIRE_I32 => data.extend([1, 2, 3, 4]),
            WIRE_I64 => data.extend([0, 1, 2, 3, 4, 5, 6, 7]),
            _ => data.extend([2, b'a', b'b']),
        }
        data
    }

    let numeric = [
        Bool, Int32, Int64, UInt32, UInt64, SInt32, SInt64, Fixed32, Fixed64, SFixed32, SFixed64,
    ];
    for key in numeric.into_iter().chain([String]) {
        for value in numeric.into_iter().chain([Enum, Float, Double]) {
            let key_field = MiniField {
                ty: key,
                ..string_field(false)
            };
            let value_field = MiniField {
                ty: value,
                number: 2,
                ..key_field
            };
            let table = MiniTable::new(vec![key_field, value_field], true, true);
            let fields = MapFields::new(Some(&table));
            let arena = Arena::new();
            let mut context = DecodeContext::new(&arena, true);
            let mut decode = |buf: &[u8]| {
                fields
                    .decode(buf, &mut context, 1)
                    .unwrap()
                    .map(|(key, slot)| {
                        let mut bytes = Vec::new();
                        encode_slot(&value_field, slot, &mut bytes);
                        (key, bytes)
                    })
            };
            let k = payload(1, key);
            let v = payload(2, value);
            let expected = decode(&[v.as_slice(), &k].concat());
            assert!(expected.is_some());
            assert_eq!(decode(&[k.as_slice(), &v].concat()), expected);
            assert_eq!(decode(&[k.as_slice(), &v, &k, &v].concat()), expected);
            assert_eq!(decode(&[k.as_slice(), &v, &[24, 1]].concat()), None);
        }
    }
}

#[test]
fn closed_enum_map_unknown_entries_do_not_replace_valid_keys() {
    use crate::runtime::{build_enum_mini_table, build_mini_table, link_mini_table};
    // Real linked mini descriptors: enum {0,1}, map<int32,closed enum>,
    // and a message containing that map at field 1. No generated output
    // is patched to provide metadata that the actual generator omits.
    let enumeration = unsafe { build_enum_mini_table("!$") };
    let entry = unsafe { build_mini_table("%(4") };
    let parent = unsafe { build_mini_table("$G") };
    unsafe {
        link_mini_table(entry, &[], &[enumeration]);
        link_mini_table(parent, &[entry], &[]);
    }
    {
        let arena = Arena::new();
        let data = arena.alloc_msg(parent);
        let known = [0x0a, 4, 8, 5, 16, 1];
        let rejected_same_key = [0x0a, 4, 8, 5, 16, 42];
        let rejected_then_valid = [0x0a, 6, 8, 7, 16, 42, 16, 1];
        let rejected_wrong_wire = [0x0a, 4, 8, 9, 18, 0];
        let missing_value = [0x0a, 2, 8, 8];
        let input = [
            known.as_slice(),
            &rejected_same_key,
            &rejected_then_valid,
            &rejected_wrong_wire,
            &missing_value,
        ]
        .concat();
        parse_into(data, &input, &arena, true, 0).unwrap();
        let FieldKind::Map(raw) = (unsafe { (&(*data).slots)[0] }) else {
            panic!("missing map");
        };
        {
            // SAFETY: this live arena contains validated I32 wire values;
            // primitive views let this test inspect the stored numbers.
            let view = unsafe { crate::MapView::<i32, i32>::from_raw_ptr(raw) };
            assert_eq!(view.len(), 2);
            assert_eq!(view.get(5), Some(1));
            assert_eq!(view.get(7), None);
            assert_eq!(view.get(8), Some(0));
            assert_eq!(view.iter().collect::<Vec<_>>(), [(5, 1), (8, 0)]);
        }
        let mut unknown = Vec::new();
        unsafe { (*data).unknown.encode(&mut unknown) };
        assert_eq!(
            unknown,
            [
                &rejected_same_key[..],
                &rejected_then_valid[..],
                &rejected_wrong_wire[..]
            ]
            .concat()
        );
        let mut encoded = Vec::new();
        // Serialize this single-field message exactly as encode_msg does.
        unsafe { encode_slot(&(&(*parent.0).fields)[0], (&(*data).slots)[0], &mut encoded) };
        encoded.extend_from_slice(&unknown);
        let decoded = arena.alloc_msg(parent);
        parse_into(decoded, &encoded, &arena, true, 0).unwrap();
        let mut roundtrip_unknown = Vec::new();
        unsafe { (*decoded).unknown.encode(&mut roundtrip_unknown) };
        assert_eq!(roundtrip_unknown, unknown);
        let FieldKind::Map(roundtrip) = (unsafe { (&(*decoded).slots)[0] }) else {
            panic!("missing roundtrip map");
        };
        let view = unsafe { crate::MapView::<i32, i32>::from_raw_ptr(roundtrip) };
        assert_eq!(view.iter().collect::<Vec<_>>(), [(5, 1), (8, 0)]);
    }
    // SAFETY: arenas and all views have dropped. Each builder allocated a
    // fresh Box; none was installed in a global/generated OnceLock.
    unsafe {
        drop(Box::from_raw(parent.0.cast_mut()));
        drop(Box::from_raw(entry.0.cast_mut()));
        drop(Box::from_raw(enumeration.cast_mut()));
    }
}

#[test]
fn short_text_is_always_valid_text() {
    let pieces: [&[u8]; 9] = [
        b"",
        b"a",
        b"plain",
        "λ".as_bytes(),
        "日".as_bytes(),
        &[0x80],
        &[0xc0, 0x80],
        &[0xc3],
        &[0xff],
    ];
    for a in pieces {
        for b in pieces {
            for c in pieces {
                let bytes = [a, b, c].concat();
                let valid = std::str::from_utf8(&bytes).is_ok();
                assert!(valid || !super::is_short_text(&bytes), "{bytes:?}");
                if bytes.is_ascii() {
                    assert!(super::is_short_text(&bytes));
                }
            }
        }
    }
    assert!(super::is_short_text("λλ000000".as_bytes()));
    assert!(!super::is_short_text(&[b'a'; 17]));
}
