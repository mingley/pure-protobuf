use super::*;
use crate::runtime::encode::encode_slot;
use crate::runtime::{Arena, FieldType, MiniField, MiniTable, MiniTablePtr, kernel_array_push};
use crate::string::ProtoString;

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
fn raw_slot_growth_preserves_presence_and_initializes_gaps() {
    let arena = Arena::new();
    let ptr = MessagePtr::<()> {
        raw: arena.alloc_msg(MiniTablePtr::dangling()),
        _phantom: PhantomData,
    };
    // SAFETY: this raw message has no linked table. Its live arena
    // holds the slots exclusively for this test.
    unsafe {
        ptr.set_base_field_i32_at_index(0, 0);
        ptr.set_base_field_i32_at_index(INLINE_FIELDS as u32, 17);
        assert!(ptr.has_field_at_index(0));
        assert!(!ptr.has_field_at_index(1));
        assert_eq!(ptr.get_i32_at_index(INLINE_FIELDS as u32, 0), 17);
        ptr.clear();
        assert!(ptr.data().slots.iter().all(|slot| !slot.is_present()));
    }
}

#[test]
fn copying_a_message_keeps_one_owner_for_each_live_string_slot() {
    let table = MiniTable::new(vec![string_field(false)], false, false);
    let clone_arena = Arena::new();
    let copy = MessagePtr::<()> {
        raw: clone_arena.alloc_msg(MiniTablePtr(&table)),
        _phantom: PhantomData,
    };
    // SAFETY: both messages and the table stay live during the copy.
    unsafe {
        copy.set_base_field_string_at_index(0, b"old destination".into());
        let original_arena = Arena::new();
        let original = MessagePtr::<()> {
            raw: original_arena.alloc_msg(MiniTablePtr(&table)),
            _phantom: PhantomData,
        };
        original.set_base_field_string_at_index(0, b"replaced string payload".into());
        original.set_base_field_string_at_index(0, b"live message payload".into());
        assert_eq!(original.data().strs.len(), 1);
        assert!(copy.deep_copy(original, &clone_arena));
        drop(original_arena);
        assert_eq!(copy.data().strs.len(), 1);
        assert!(copy.deep_copy(copy, &clone_arena));
        assert_eq!(
            copy.get_string_at_index(0, StringView::empty()).as_ref(),
            b"live message payload"
        );
    }
}

#[test]
fn cloned_slot_blocks_keep_string_owners_through_independent_edits() {
    let fields = (1..=10)
        .map(|number| MiniField {
            number,
            ..string_field(false)
        })
        .collect();
    let table = MiniTable::new(fields, false, false);
    let destination = Arena::new();
    let copy = MessagePtr::<()> {
        raw: destination.alloc_msg(MiniTablePtr(&table)),
        _phantom: PhantomData,
    };
    for count in [1, 3, 6, 7, 9, 2] {
        let source = Arena::new();
        let original = MessagePtr::<()> {
            raw: source.alloc_msg(MiniTablePtr(&table)),
            _phantom: PhantomData,
        };
        // SAFETY: each pointer has its own live arena. Every setter
        // borrows its input only for the duration of the call.
        unsafe {
            for i in 0..count {
                original.set_base_field_string_at_index(i, (&[i as u8; 32]).into());
            }
            assert!(copy.deep_copy(original, &destination));
            original.clear_field_at_index(0);
            assert_eq!(copy.data().strs.len(), count as usize);
            copy.set_base_field_string_at_index(count - 1, b"edit".into());
            if count > 1 {
                assert_eq!(
                    original
                        .get_string_at_index(count - 1, StringView::empty())
                        .as_ref(),
                    &[(count - 1) as u8; 32]
                );
            }
            drop(source);
            assert_eq!(copy.data().strs.len(), count as usize - 1);
            assert_eq!(
                copy.get_string_at_index(count - 1, StringView::empty())
                    .as_ref(),
                b"edit"
            );
            for i in 0..count - 1 {
                assert_eq!(
                    copy.get_string_at_index(i, StringView::empty()).as_ref(),
                    &[i as u8; 32]
                );
            }
            assert!(!copy.has_field_at_index(count));
        }
    }
}

#[test]
fn singular_owners_follow_clear_replacement_and_oneof_switches() {
    let mut left = string_field(false);
    left.oneof_group = 1;
    let right = MiniField { number: 2, ..left };
    let other = MiniField {
        number: 3,
        ..string_field(false)
    };
    let table = MiniTable::new(vec![left, right, other], false, false);
    let arena = Arena::new();
    let ptr = MessagePtr::<()> {
        raw: arena.alloc_msg(MiniTablePtr(&table)),
        _phantom: PhantomData,
    };
    // SAFETY: all setters have exclusive access. Raw views are copied
    // immediately by each setter, before its source is overwritten.
    unsafe {
        for payload in [b"short".as_slice(), b"long string payload"] {
            ptr.set_base_field_string_at_index(0, payload.into());
            let view = ptr.get_string_at_index(0, StringView::empty());
            ptr.set_base_field_string_at_index(0, view);
            assert_eq!(
                ptr.get_string_at_index(0, StringView::empty()).as_ref(),
                payload
            );
        }
        assert_eq!(ptr.data().strs.len(), 1);
        ptr.set_base_field_string_at_index(2, b"unrelated string payload".into());
        for i in 0..32u8 {
            ptr.set_base_field_string_at_index(0, (&[i; 64]).into());
            assert_eq!(ptr.data().strs.len(), 2);
        }
        ptr.set_base_field_string_at_index(1, b"new".into());
        assert!(!ptr.has_field_at_index(0));
        assert_eq!(ptr.data().strs.len(), 1);
        ptr.set_base_field_string_at_index(1, b"longer replacement".into());
        ptr.set_base_field_string_at_index(1, b"".into());
        assert!(ptr.has_field_at_index(1));
        assert_eq!(ptr.data().strs.len(), 1);
        assert_eq!(
            ptr.get_string_at_index(2, StringView::empty()).as_ref(),
            b"unrelated string payload"
        );
        ptr.clear_field_at_index(2);
        assert!(ptr.data().strs.is_empty());
    }
}

#[test]
fn cloned_repeated_strings_are_owned_by_the_new_arena() {
    let original = Arena::new();
    let raw = original.alloc_array();
    kernel_array_push(raw, ProtoString::from("beta"), Some(&original), None);
    let clone = Arena::new();
    let kind = clone_field_kind(FieldKind::Repeated(raw), &clone);
    drop(original);
    let mut encoded = Vec::new();
    encode_slot(&string_field(true), kind, &mut encoded);
    assert_eq!(encoded, [0x0a, 4, b'b', b'e', b't', b'a']);
}

fn cloned_items(src: &Arena, dst: &Arena, items: Vec<FieldKind>) -> Vec<FieldKind> {
    let raw = src.alloc_array();
    let len = items.len();
    // SAFETY: the fresh array is exclusively held and src owns all live handles.
    unsafe { *(*raw).items.borrow_mut() = items.into() };
    let FieldKind::Repeated(copy) = clone_field_kind(FieldKind::Repeated(raw), dst) else {
        panic!("expected a cloned array");
    };
    assert_ne!(copy, raw);
    // SAFETY: the destination owns this array and its copied handles.
    let array = unsafe { copy.as_ref() }.unwrap();
    assert!(Rc::ptr_eq(&array.owner().unwrap(), &dst.storage()));
    let slots = array.items.borrow();
    assert_eq!(slots.len(), len);
    slots.to_vec()
}

#[test]
fn long_byte_clones_preserve_null_mixed_and_empty_groups() {
    use FieldKind::{Bytes, U64};

    let data = (0..=MIN_BYTE_RUN)
        .map(|i| vec![i as u8])
        .collect::<Vec<_>>();
    let mut slots = data.iter().map(|s| Bytes(s)).collect::<Vec<_>>();
    let arena = Arena::new();
    let last = MIN_BYTE_RUN;
    for stop in [Bytes(std::ptr::null()), U64(42)] {
        slots[last] = stop;
        assert!(ArrayItems::from_headers(&slots).is_none());
        let copy = clone_array_items(&slots, &arena);
        assert_eq!(copy.len(), slots.len());
        assert!(
            matches!((stop, copy[last]),
                (Bytes(_), Bytes(p)) if p.is_null()
            ) || matches!((stop, copy[last]), (U64(42), U64(42)))
        );
    }
    slots[last] = Bytes(&data[last]);
    slots[8..16].fill(Bytes(&EMPTY_BYTES));
    let copy = clone_array_items(&slots, &arena);
    assert!(
        copy[8..16]
            .iter()
            .all(|s| matches!(s, Bytes(p) if std::ptr::eq(*p, &EMPTY_BYTES)))
    );
    assert!(matches!(copy[last], Bytes(p) if !std::ptr::eq(p, &data[last])));
}

#[test]
fn byte_run_copies_short_widths_and_validates_the_entire_last_block() {
    use FieldKind::{Bytes, Repeated, U64};

    // Exercise every width in complete blocks and in three partial tails.
    for tail in [0..0, 0..6, 6..12, 12..18] {
        let src = Arena::new();
        let dst = Arena::new();
        let mut slots = Vec::new();
        let mut expected = Vec::new();
        for len in (0..=17u8).cycle().take(MIN_BYTE_RUN).chain(tail) {
            slots.push(Bytes(src.alloc_bytes((0..len).collect())));
            expected.extend([10, len]);
            expected.extend(0..len);
        }
        let copy = ArrayItems::from_headers(&slots).unwrap();
        // Earlier nonempty values must not hide an invalid last slot.
        let last = slots.len() - 1;
        for stop in [Bytes(std::ptr::null()), U64(42)] {
            slots[last] = stop;
            assert!(ArrayItems::from_headers(&slots).is_none());
        }
        let start = last / BYTE_BLOCK * BYTE_BLOCK;
        slots[start..].fill(Bytes(&EMPTY_BYTES));
        let empty = ArrayItems::from_headers(&slots).unwrap();
        let empty = empty.untouched().unwrap();
        assert!((start..slots.len()).all(|i| empty.get(i) == Some(b"".as_slice())));

        drop(src);
        let kind = Repeated(dst.alloc_array_storage(copy));
        let mut encoded = Vec::new();
        encode_slot(&string_field(true), kind, &mut encoded);
        assert_eq!(encoded, expected);
    }
}

#[test]
fn neighboring_byte_groups_compare_every_byte_and_the_length() {
    use FieldKind::{Bytes, Repeated};

    let src = Arena::new();
    let dst = Arena::new();
    let mut slots = Vec::new();
    let mut expected = Vec::new();
    let mut push = |bytes: &[u8]| {
        slots.push(Bytes(src.alloc_bytes(bytes.to_vec())));
        expected.extend([10, bytes.len() as u8]);
        expected.extend_from_slice(bytes);
    };
    // Vary individual bytes and lengths after many identical pairs.
    for i in 0..2 * MIN_BYTE_RUN {
        push(&[((i / 2) % 127) as u8; 8]);
    }
    for len in 0..=17 {
        let mut value = vec![1; len];
        push(&value);
        push(&value);
        for i in 0..len {
            value[i] = 2;
            push(&value);
            value[i] = 1;
            push(&value);
        }
    }
    let copy = clone_field_kind(Repeated(src.alloc_array_with_items(slots)), &dst);
    drop(src);
    let next = Arena::new();
    let kind = clone_field_kind(copy, &next);
    drop(dst);
    let mut encoded = Vec::new();
    encode_slot(&string_field(true), kind, &mut encoded);
    assert_eq!(encoded, expected);
}

#[test]
fn cloning_neighbor_groups_twice_shares_only_the_immutable_payload() {
    use FieldKind::{Bytes, Repeated};
    let src = Arena::new();
    let items = (0..MIN_BYTE_RUN)
        .map(|i| Bytes(src.alloc_bytes(vec![i.div_ceil(2) as u8])))
        .collect::<Vec<_>>();
    let dst = Arena::new();
    let first = clone_field_kind(Repeated(src.alloc_array_with_items(items)), &dst);
    drop(src);
    let next = Arena::new();
    let second = clone_field_kind(first, &next);
    let (Repeated(a), Repeated(b)) = (first, second) else {
        panic!("expected arrays")
    };
    assert_ne!(a, b);
    // SAFETY: the arrays live in dst and next respectively. The second
    // keeps its own reference to the immutable payload after dst drops.
    let left = unsafe { (*a).items.untouched() }.unwrap();
    let right = unsafe { (*b).items.untouched() }.unwrap();
    assert_eq!(left.owner(), right.owner());
    drop(dst);
    for i in 0..MIN_BYTE_RUN {
        assert_eq!(right.get(i), Some([i.div_ceil(2) as u8].as_slice()));
    }
    assert_eq!(right.get(usize::MAX), None);
}

#[test]
#[cfg(not(miri))]
fn cumulative_payload_width_cannot_wrap_the_byte_index() {
    // A single small allocation can alias more than 4 GiB of logical data.
    let payload = vec![7; 65_536];
    let items = vec![FieldKind::Bytes(&payload); 65_536];
    assert!(ArrayItems::from_headers(&items).is_none());
}

#[test]
fn cloned_empty_blocks_share_one_header_across_arenas() {
    let src = Arena::new();
    let first = Arena::new();
    let second = Arena::new();
    let empty = src.alloc_bytes(Vec::new());
    for n in 1..=crate::runtime::arena::BYTE_BLOCK {
        let items = vec![FieldKind::Bytes(empty); n];
        let a = cloned_items(&src, &first, items.clone());
        let b = cloned_items(&src, &second, items);
        let FieldKind::Bytes(header) = a[0] else {
            panic!("expected bytes");
        };
        assert_ne!(header, empty);
        // SAFETY: the first destination remains live.
        assert!(unsafe { header.as_ref() }.unwrap().is_empty());
        for item in a.iter().chain(&b) {
            assert!(matches!(item, FieldKind::Bytes(p) if *p == header));
        }
    }
}

#[test]
fn cloning_an_incomplete_byte_block_preserves_the_whole_suffix() {
    use crate::runtime::arena::BYTE_BLOCK as N;
    use FieldKind::{Bytes, Repeated, U64};

    for stop in [Bytes(std::ptr::null()), U64(u64::MAX)] {
        let src = Arena::new();
        let dst = Arena::new();
        let child = src.alloc_array();
        let payload = |i| if i == 0 { vec![] } else { vec![i as u8] };
        let mut items: Vec<_> = (0..2 * N)
            .map(|i| Bytes(src.alloc_bytes(payload(i))))
            .collect();
        items[N + 2] = stop;
        items.push(Repeated(child));
        let copy = cloned_items(&src, &dst, items);
        assert!(matches!(copy[2 * N], Repeated(p) if p != child && !p.is_null()));
        drop(src);
        for (i, &slot) in copy[..2 * N].iter().enumerate() {
            if i == N + 2 {
                match stop {
                    Bytes(_) => assert!(matches!(slot, Bytes(p) if p.is_null())),
                    _ => assert!(matches!(slot, U64(u64::MAX))),
                }
            } else {
                let Bytes(p) = slot else {
                    panic!("lost slot {i}")
                };
                // SAFETY: each header is static or owned by the live dst.
                assert_eq!(unsafe { p.as_ref() }.unwrap(), &payload(i));
            }
        }
    }
}

#[test]
fn cloned_scalar_slots_preserve_float_bits() {
    use FieldKind::{Empty, F32, F64, I32};
    let nan = 0x7ff8_0000_0000_0042;
    let slots = vec![F32(-0.0), F64(f64::from_bits(nan)), I32(-7), Empty];
    let copy = cloned_items(&Arena::new(), &Arena::new(), slots);
    let [F32(zero), F64(value), I32(-7), Empty] = copy.as_slice() else {
        panic!("unexpected scalar slots");
    };
    assert_eq!(zero.to_bits(), (-0.0f32).to_bits());
    assert_eq!(value.to_bits(), nan);
}

#[test]
fn mixed_scalar_and_static_empty_runs_deep_copy_each_nonempty_slot() {
    use FieldKind::{Bytes, I32};

    for fill in [I32(42), Bytes(&EMPTY_BYTES)] {
        // Exercise every lane, the second group and the tail. A
        // nonempty value anywhere must belong to the new arena.
        for pos in 0..19 {
            let dst = Arena::new();
            let src = Arena::new();
            let original = src.alloc_bytes(vec![123]);
            let mut source = vec![fill; 19];
            source[pos] = Bytes(original);
            let raw = src.alloc_array_with_items(source);
            let FieldKind::Repeated(copy) = clone_field_kind(FieldKind::Repeated(raw), &dst) else {
                panic!("expected array")
            };
            drop(src);
            // SAFETY: dst owns the cloned array and every retained payload.
            let copied = unsafe { &(*copy).items };
            for (i, &item) in copied.borrow().iter().enumerate() {
                match (item, fill) {
                    (FieldKind::ByteIndex { owner, index }, Bytes(_)) => {
                        let expected = if i == pos { &[123][..] } else { &[] };
                        assert_eq!(copied.indexed(owner, index), Some(expected));
                    }
                    (Bytes(p), _) if i == pos => {
                        assert_ne!(p, original);
                        // SAFETY: dst owns the header after src drops.
                        assert_eq!(unsafe { p.as_ref() }.unwrap(), &[123]);
                    }
                    (I32(42), I32(42)) if i != pos => {}
                    (Bytes(p), Bytes(_)) if i != pos => {
                        // SAFETY: this header is static or owned by dst.
                        assert!(unsafe { p.as_ref() }.unwrap().is_empty());
                    }
                    _ => panic!("wrong clone at {i} after replacing {pos}"),
                }
            }
        }
    }
}

#[test]
fn compact_clone_survives_fusion_and_individual_replacement() {
    use crate::runtime::{kernel_repeated_get, kernel_repeated_set};
    use FieldKind::{Bytes, Repeated};

    // Independent headers with identical bytes, followed by aliases.
    let src = Arena::new();
    let mut slots = (0..64)
        .map(|_| Bytes(src.alloc_bytes(b"same".to_vec())))
        .collect::<Vec<_>>();
    let Bytes(original) = slots[63] else {
        panic!("expected bytes")
    };
    slots.resize(256, Bytes(original));
    let raw = src.alloc_array_with_items(slots);
    let dst = Arena::new();
    let Repeated(copy) = clone_field_kind(Repeated(raw), &dst) else {
        panic!("expected a cloned array");
    };
    // SAFETY: the live destination owns the new array.
    let array = unsafe { copy.as_ref() }.unwrap();
    let run = array.items.untouched().unwrap();
    assert_eq!(run.get(128), Some(b"same".as_slice()));
    assert_eq!(run.get(129), run.get(128));
    assert!(array.strs.borrow().is_empty());
    drop(src);

    let parent = Arena::new();
    // SAFETY: parent owns the transferred pointers for all subsequent uses.
    unsafe { parent.fuse(&dst) };
    drop(dst);
    assert!(Rc::ptr_eq(&array.owner().unwrap(), &parent.storage()));
    // SAFETY: parent owns the array. No view spans either write.
    unsafe {
        for value in [
            "one",
            "a longer value",
            "too long for a slot",
            "and one more like it",
        ] {
            kernel_repeated_set(copy, 128, ProtoString::from(value), None);
            let owned = usize::from(value.len() > INLINE_BYTES);
            assert_eq!(array.strs.borrow().len(), owned);
            let get = |i| kernel_repeated_get::<ProtoString>(copy, i, None).unwrap();
            assert_eq!(get(128).as_bytes(), value.as_bytes());
            assert_eq!(get(129).as_bytes(), b"same");
        }
        kernel_repeated_set(copy, 128, ProtoString::from("short"), None);
    }
    assert!(array.strs.borrow().is_empty());
}

#[test]
fn cloned_headers_preserve_distinct_values_between_aliases() {
    use FieldKind::Bytes;
    let copy = {
        let headers = [vec![1, 0], vec![2, 0]];
        let mut source = vec![Bytes(&headers[0]); 72];
        source[63] = Bytes(&headers[1]);
        ArrayItems::from_headers(&source).unwrap()
    };
    let run = copy.untouched().unwrap();
    for i in 0..72 {
        assert_eq!(
            run.get(i),
            Some([if i == 63 { 2 } else { 1 }, 0].as_slice())
        );
    }
}

#[test]
fn cloned_aliases_resume_after_new_headers_and_survive_a_second_copy() {
    use FieldKind::{Bytes, Repeated};

    for count in [1, BYTE_BLOCK, BYTE_BLOCK + 1] {
        let src = Arena::new();
        let first = Arena::new();
        let second = Arena::new();
        let mut slots = vec![Bytes(src.alloc_bytes(vec![0])); 161];
        let mut expected = vec![0; slots.len()];
        // Refer to the same headers after several intervening values.
        for i in 0..count {
            let value = u8::try_from(i + 1).unwrap();
            let slot = Bytes(src.alloc_bytes(vec![value]));
            for pos in [79 + i, 151 + i] {
                slots[pos] = slot;
                expected[pos] = value;
            }
        }
        let a = clone_field_kind(Repeated(src.alloc_array_with_items(slots)), &first);
        drop(src);
        let Repeated(raw) = clone_field_kind(a, &second) else {
            panic!("expected array")
        };
        drop(first);
        let owner = Arena::new();
        // SAFETY: owner owns the transferred pointers for all subsequent uses.
        unsafe { owner.fuse(&second) };
        drop(second);
        let mut encoded = Vec::new();
        encode_slot(&string_field(true), Repeated(raw), &mut encoded);
        let wire = expected.into_iter().flat_map(|v| [10, 1, v]);
        assert!(encoded.into_iter().eq(wire));
    }
}

#[test]
fn cloned_alias_run_stops_before_a_mixed_block() {
    use FieldKind::{Bytes, Repeated};
    let src = Arena::new();
    let dst = Arena::new();
    let value = src.alloc_bytes(vec![1]);
    let child = src.alloc_array();
    let mut items = vec![Bytes(value); 112];
    items[74] = Bytes(std::ptr::null());
    items[75] = Repeated(child);
    items[76] = Bytes(src.alloc_bytes(vec![2]));
    let copy = cloned_items(&src, &dst, items);
    assert!(matches!(copy[74], Bytes(p) if p.is_null()));
    assert!(matches!(copy[75], Repeated(p) if p != child && !p.is_null()));
    drop(src);
    for i in [71, 72, 73, 76, 79] {
        let Bytes(header) = copy[i] else {
            panic!("lost slot {i}")
        };
        // SAFETY: the destination owns every cloned nonempty header.
        assert_eq!(
            unsafe { header.as_ref() }.unwrap(),
            &[if i == 76 { 2 } else { 1 }]
        );
    }
}

fn two_strings() -> MsgData {
    MsgData {
        slots: FieldSlots::new(2),
        strs: StringOwners::default(),
        unknown: UnknownFields::default(),
        mt: MiniTablePtr::dangling(),
    }
}

#[test]
fn shared_windows_survive_independent_writes_and_release_on_the_last_edit() {
    let mut encoded = vec![10, 16];
    encoded.extend([b'a'; 16]);
    encoded.extend([18, 0x80, 1]);
    encoded.extend([b'b'; 128]);
    let bytes: Arc<[u8]> = encoded.into();
    let owner = Arc::downgrade(&bytes);
    let mut message = two_strings();
    for (index, value) in [&bytes[2..18], &bytes[21..]].into_iter().enumerate() {
        let record = [&bytes[1..18], &bytes[19..]][index];
        let slot = message.strs.window(&bytes, record, value.len()).unwrap();
        message.assign(index, slot);
        assert_eq!(message.string_bytes(&message.slots[index]), Some(value));
    }
    assert_eq!(message.indexed(bytes.as_ptr().addr(), u32::MAX), None);
    assert_eq!(message.indexed(0, 1), None);
    drop(bytes);
    assert_eq!(owner.strong_count(), 1);
    let mut copy = two_strings();
    copy.strs = message.strs.clone();
    copy.slots = message.slots.clone();
    let replacement = message
        .strs
        .insert(0, Arc::from(&b"another long value"[..]));
    message.assign(0, replacement);
    assert_eq!(message.strs.len(), 2);
    assert_eq!(
        message.string_bytes(&message.slots[1]),
        Some(&[b'b'; 128][..])
    );
    message.assign(1, FieldKind::Empty);
    assert_eq!(owner.strong_count(), 1);
    assert_eq!(copy.string_bytes(&copy.slots[0]), Some(&[b'a'; 16][..]));
    copy.clear();
    assert!(owner.upgrade().is_none());
    assert_eq!(
        message.string_bytes(&message.slots[0]),
        Some(&b"another long value"[..])
    );
}

#[test]
fn small_surviving_value_does_not_pin_a_large_frame() {
    let mut encoded = vec![10, 16];
    encoded.extend([b'a'; 16]);
    encoded.extend([18, 0x80, 32]);
    encoded.extend([b'b'; 4096]);
    let bytes: Arc<[u8]> = encoded.into();
    let owner = Arc::downgrade(&bytes);
    let mut message = two_strings();
    let small = &bytes[2..18];
    assert!(
        message
            .strs
            .window(&bytes, &bytes[1..18], small.len())
            .is_none()
    );
    let owned = message.strs.insert(0, Arc::from(small));
    message.assign(0, owned);
    let window = message.strs.window(&bytes, &bytes[19..], 4096).unwrap();
    message.assign(1, window);
    drop(bytes);
    message.assign(1, FieldKind::Empty);
    assert!(owner.upgrade().is_none());
    assert_eq!(
        message.string_bytes(&message.slots[0]),
        Some(&[b'a'; 16][..])
    );
}

#[test]
fn short_slots_hold_every_length_that_fits() {
    let bytes: Vec<u8> = (1..=40).collect();
    for len in 0..=INLINE_BYTES {
        let slot = FieldKind::short(&bytes[..len]).unwrap();
        assert!(matches!(slot, FieldKind::Inline(_)));
        assert_eq!(slot.string_bytes(), Some(&bytes[..len]));
    }
    for len in INLINE_BYTES + 1..bytes.len() {
        assert!(FieldKind::short(&bytes[..len]).is_none());
    }
}

/// A message with one list of strings, on a table that every test thread
/// has to itself, so that the guess for the type starts afresh.
struct Strings;

// SAFETY: the table is linked and never freed.
unsafe impl AssociatedMiniTable for Strings {
    fn mini_table() -> MiniTablePtr {
        thread_local! {
            static TABLE: MiniTable = MiniTable::new(vec![string_field(true)], false, true).planned();
        }
        TABLE.with(|table| MiniTablePtr(table))
    }
}

fn wire(values: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for value in values {
        out.extend([10, value.len() as u8]);
        out.extend(value);
    }
    out
}

fn list(message: &mut OwnedMessageInner<Strings>) -> &RawArrayInner {
    match message.ptr_mut().local().slots[0] {
        // SAFETY: the array lives as long as its message.
        FieldKind::Repeated(raw) => unsafe { &*raw },
        other => panic!("unexpected {other:?}"),
    }
}

fn values(array: &RawArrayInner) -> Vec<Vec<u8>> {
    let items = array.items.borrow();
    let bytes = |slot| super::super::array::slot_bytes(&array.items, slot);
    items.iter().map(|s| bytes(s).unwrap().to_vec()).collect()
}

#[test]
fn parsed_lists_take_edits_whether_or_not_they_got_slots() {
    let text = |n: usize, len: usize| vec![b'a' + n as u8; len];
    let mut message = OwnedMessageInner::<Strings>::new();
    for len in [0, 1, INLINE_BYTES - 1, INLINE_BYTES, INLINE_BYTES + 1] {
        for count in [1, 2, 7, 8, 9, 10, 11] {
            // Enough rounds for the type to get its slots during the parse.
            for round in 0..12 {
                let mut expected: Vec<_> = (0..count).map(|n| text(n, len)).collect();
                if round % 2 == 1 {
                    // Different lengths do not make a run of equal records.
                    expected[0] = text(20, len / 2);
                }
                assert!(message.try_load_fresh(&wire(&expected)));
                let array = list(&mut message);
                assert_eq!(values(array), expected);

                let last = count - 1;
                expected[last] = text(21, 3);
                // SAFETY: the index is in range and nothing borrows a value.
                unsafe {
                    super::super::array::kernel_repeated_set(
                        array,
                        last,
                        ProtoString::from("vvv"),
                        None,
                    );
                }
                for n in 0..4 {
                    let value = text(n, 5 * n);
                    let new = String::from_utf8(value.clone()).unwrap();
                    kernel_array_push(array, ProtoString::from(new), None, None);
                    expected.push(value);
                }
                assert_eq!(values(array), expected);
            }
        }
    }
}

#[test]
fn both_ways_to_read_a_list_refuse_the_same_input() {
    let long = [vec![10, 15], vec![b'x'; 15]].concat();
    for (input, valid) in [
        (&b"\x0a\x01a\x0a\x01b"[..], true),
        (b"\x0a\x01a\x0a\x02\xc3\xa4", true),
        (b"\x0a\x01a\x0a\x01\xff", false),
        (b"\x0a\x01a\x0a\x02b", false),
        (b"\x0a\x01a\x0a", false),
        (b"\x0a", false),
        (b"\x0a\x01a\x12\x01b", false),
        (b"\x08\x01", false),
        (&long, true),
    ] {
        let mut message = OwnedMessageInner::<Strings>::new();
        let table = Strings::mini_table();
        assert_eq!(message.try_load_fresh(input), valid, "{input:?}");
        let built = super::super::decode::build_checked(table, input);
        assert_eq!(built.is_some(), valid, "{input:?}");
    }
}
