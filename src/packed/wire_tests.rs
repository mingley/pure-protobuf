use super::*;

fn check_wire<C: PackedCodec>(wire: &[u8])
where
    C::Elem: std::fmt::Debug,
{
    C::validate(wire).expect("valid fixture");
    let mut values = Vec::new();
    C::decode(wire, &mut values).expect("legacy decode");
    let mut expected = Vec::new();
    C::encode(&values, &mut expected);
    let mut wrapped = vec![0x80];
    wrapped.extend_from_slice(wire);
    wrapped.push(0x80);
    let backing = Wire::from_slice(&wrapped);
    let mut packed = Packed::<C>::new();
    packed
        .append_wire(backing.window(1, wire.len() + 1))
        .expect("bounded wire");
    for _ in 0..2 {
        assert_eq!(packed.packed_bytes().unwrap_or_default(), expected);
    }
    assert_eq!(packed.clone().packed_bytes().unwrap_or_default(), expected);
    assert_eq!(packed.iter().copied().collect::<Vec<_>>(), values);
    assert_eq!(packed.packed_bytes().unwrap_or_default(), expected);
    let mut clone = packed.clone();
    clone.push(C::Elem::default());
    let mut appended = values.clone();
    appended.push(C::Elem::default());
    let mut appended_wire = Vec::new();
    C::encode(&appended, &mut appended_wire);
    assert_eq!(clone.packed_bytes().unwrap_or_default(), appended_wire);
    assert_eq!(packed.packed_bytes().unwrap_or_default(), expected);
    clone.clear();
    assert!(clone.packed_bytes().is_none());
}

#[test]
fn generated_codecs_supply_bytes_exactly_when_nonempty() {
    fn check<C: PackedCodec>(wire: &[u8]) {
        let mut values = Packed::<C>::new();
        assert_eq!(values.packed_bytes(), None);
        values.append_wire(Wire::from_slice(wire)).unwrap();
        assert!(!values.packed_bytes().unwrap().is_empty());
        values.append_bytes(wire).unwrap();
        assert!(!values.packed_bytes().unwrap().is_empty());

        // An empty mutable view keeps the allocation. A single default
        // element, on the other hand, must still have a wire representation.
        values.as_mut().clear();
        assert_eq!(values.packed_bytes(), None);
        values.push(C::Elem::default());
        assert!(!values.packed_bytes().unwrap().is_empty());
    }
    let overlong_one = [0x81, 0];
    check::<VarintI32>(&overlong_one);
    check::<VarintI64>(&overlong_one);
    check::<VarintU32>(&overlong_one);
    check::<VarintU64>(&overlong_one);
    check::<ZigZag32>(&overlong_one);
    check::<ZigZag64>(&overlong_one);
    check::<Bools>(&overlong_one);
    check::<FixedU32>(&[0; 4]);
    check::<FixedI32>(&[0; 4]);
    check::<Ieee32>(&[0; 4]);
    check::<FixedU64>(&[0; 8]);
    check::<FixedI64>(&[0; 8]);
    check::<Ieee64>(&[0; 8]);
}

#[test]
fn normalization_matches_legacy_for_all_varint_codecs() {
    let mut corpus = vec![
        vec![],
        vec![0],
        vec![1],
        vec![2],
        vec![0x80, 0],
        vec![0x81, 0],
    ];
    for value in [
        0,
        1,
        127,
        128,
        255,
        i32::MAX as u64,
        1 << 31,
        u32::MAX as u64,
        1 << 32,
        1 << 40,
        i64::MAX as u64,
        1 << 63,
        u64::MAX,
    ] {
        let mut bytes = Vec::new();
        encode_varint(&mut bytes, value);
        corpus.push(bytes.clone());
        if bytes.len() < 10 {
            *bytes.last_mut().expect("nonempty varint") |= 0x80;
            bytes.push(0);
            corpus.push(bytes);
        }
    }
    let mut state = 1u64;
    for _ in 0..128 {
        let mut run = Vec::new();
        for _ in 0..17 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            encode_varint(&mut run, state);
        }
        corpus.push(run);
    }
    corpus.push([vec![1; 256], vec![0x80, 0]].concat());
    for bytes in corpus {
        check_wire::<VarintI32>(&bytes);
        check_wire::<VarintU32>(&bytes);
        check_wire::<VarintI64>(&bytes);
        check_wire::<VarintU64>(&bytes);
        check_wire::<ZigZag32>(&bytes);
        check_wire::<ZigZag64>(&bytes);
        check_wire::<Bools>(&bytes);
    }
}

#[test]
fn uint32_forwarding_preserves_canonical_windows_and_invalidates_on_merge() {
    use crate::rt::Bytes;

    // A standalone zero after a multibyte value is already minimal.
    let payload = [0, 128, 1, 0, 255, 255, 255, 255, 15];
    for wire in [
        Wire::from_slice(&payload),
        Wire::from_bytes(Bytes::copy_from_slice(&payload)),
    ] {
        let mut field = PackedU32::new();
        field.append_wire(wire).unwrap();
        let stored = field.inner.boxed().unwrap().run.as_slice().unwrap();
        let encoded = field.packed_bytes().unwrap();
        assert_eq!(encoded, payload);
        assert_eq!(encoded.as_ptr(), stored.as_ptr());
        assert!(field.inner.boxed().unwrap().caches.decoded().is_none());
        let mut clone = field.clone();
        assert_eq!(clone.as_slice(), [0, 128, 0, u32::MAX]);
        assert_eq!(clone.packed_bytes().unwrap(), payload);
        assert!(field.append_bytes(&[0x80]).is_err());
        assert_eq!(field.packed_bytes().unwrap(), payload);
        field.append_bytes(&[0x82, 0]).unwrap();
        let mut expected = payload.to_vec();
        expected.push(2);
        assert_eq!(field.packed_bytes().unwrap(), expected);
        clone.as_mut().clear();
        assert_eq!(clone.packed_bytes(), None);
        assert_eq!(field.as_slice(), [0, 128, 0, u32::MAX, 2]);
    }
}

#[test]
fn narrowing_and_overlong_values_normalize_across_word_boundaries() {
    for prefix in (0..16).chain([16, 31, 32, 256]) {
        for value in [
            0,
            127,
            128,
            (1 << 31) - 1,
            1 << 31,
            u32::MAX as u64,
            1 << 32,
            (1 << 32) + 7,
            u64::MAX,
        ] {
            let mut run = vec![3; prefix];
            encode_varint(&mut run, value);
            run.extend_from_slice(&[0, 0x81, 0, 7]);
            encode_varint(&mut run, (1 << 32) + 1);
            check_wire::<VarintI32>(&run);
            check_wire::<VarintU32>(&run);
            check_wire::<ZigZag32>(&run);
        }
    }
}

#[test]
fn packed_int32_checks_sign_extension_across_words() {
    for prefix in 0..8 {
        for fifth in [0x07, 0x08, 0x0f, 0x10, 0xf7, 0xf8, 0xff] {
            let mut bytes = vec![1; prefix];
            bytes.extend([0x80, 0x80, 0x80, 0x80, fifth]);
            if fifth >= 0x80 {
                bytes.extend([0xff, 0xff, 0xff, 0xff, 1]);
                // Every sign-extension byte matters, including the tenth.
                for i in prefix + 5..prefix + 10 {
                    bytes[i] ^= 1;
                    check_wire::<VarintI32>(&bytes);
                    bytes[i] ^= 1;
                }
            }
            check_wire::<VarintI32>(&bytes);
            check_wire::<VarintU32>(&bytes);
        }
    }
}

#[test]
fn custom_uint32_codecs_keep_their_own_normalization() {
    struct LowByte;
    impl PackedCodec for LowByte {
        type Elem = u32;
        fn validate(buf: &[u8]) -> Result<(), ParseError> {
            VarintU32::validate(buf)
        }
        fn decode(buf: &[u8], out: &mut Vec<u32>) -> Result<(), ParseError> {
            let first = out.len();
            VarintU32::decode(buf, out)?;
            for value in &mut out[first..] {
                *value &= 0xff;
            }
            Ok(())
        }
        fn encode(elems: &[u32], out: &mut Vec<u8>) {
            VarintU32::encode(elems, out);
        }
    }
    let mut field = Packed::<LowByte>::new();
    field.append_bytes(&[0x80, 2]).unwrap();
    assert_eq!(field.packed_bytes().unwrap(), [0]);
}

#[test]
fn wide_varint_reuse_checks_block_boundaries_and_mutation() {
    for prefix in 0..16 {
        let mut bytes = vec![0; prefix];
        bytes.extend_from_slice(&[0x80, 1, 0]);
        let wire = Wire::from_slice(&bytes);
        let mut packed = PackedI64::new();
        packed.append_wire(wire).expect("canonical wire");
        // A short run moves into the field. Canonical bytes are reused there.
        let stored = packed.inner.boxed().unwrap().run.as_slice().unwrap();
        let encoded = packed.packed_bytes().expect("nonempty");
        assert_eq!(encoded, bytes);
        assert_eq!(encoded.as_ptr(), stored.as_ptr());
        assert_eq!(packed.iter().nth(prefix), Some(&128));
        assert_eq!(
            packed.packed_bytes().expect("cache hit").as_ptr(),
            stored.as_ptr()
        );
        let mut clone = packed.clone();
        clone.push(127);
        bytes.push(127);
        assert_eq!(clone.packed_bytes().expect("mutated"), bytes);
        assert_eq!(
            packed.packed_bytes().expect("original"),
            &bytes[..bytes.len() - 1]
        );

        bytes.truncate(prefix);
        bytes.extend_from_slice(&[0x80, 0]);
        check_wire::<VarintI64>(&bytes);
        check_wire::<VarintU64>(&bytes);
        check_wire::<ZigZag64>(&bytes);
    }
}

fn check_invalid<C: PackedCodec>() {
    let mut packed = Packed::<C>::new();
    packed.append_bytes(&[1]).expect("initial valid run");
    let before = packed.packed_bytes().expect("nonempty").to_vec();
    for invalid in [
        vec![0x80],
        vec![0x80; 10],
        vec![0xff; 10],
        [vec![0xff; 10], vec![2]].concat(),
        vec![1, 2, 0x80],
    ] {
        assert!(C::validate(&invalid).is_err());
        assert!(packed.append_bytes(&invalid).is_err());
        let mut parent = invalid.clone();
        parent.push(0);
        // A terminator outside the window cannot complete its final varint.
        let wire = Wire::from_slice(&parent).window(0, invalid.len());
        assert!(packed.append_wire(wire).is_err());
        assert_eq!(packed.packed_bytes().expect("unchanged"), before);
    }
}

#[test]
fn malformed_and_truncated_windows_keep_prior_state() {
    check_invalid::<VarintI32>();
    check_invalid::<VarintU32>();
    check_invalid::<VarintI64>();
    check_invalid::<VarintU64>();
    check_invalid::<ZigZag32>();
    check_invalid::<ZigZag64>();
    check_invalid::<Bools>();
}

#[test]
fn packed_bools_append_canonical_bytes() {
    let mut out = vec![0xa5];
    Bools::encode(&[], &mut out);
    assert_eq!(out, [0xa5]);
    Bools::encode(&[false, true, true, false], &mut out);
    assert_eq!(out, [0xa5, 0, 1, 1, 0]);

    let mut packed = PackedBool::new();
    packed
        .append_bytes(&[0x80, 0, 2, 0x81, 0, 0])
        .expect("valid bool varints");
    assert_eq!(packed.packed_bytes(), Some([0, 1, 1, 0].as_slice()));
    assert_eq!(
        packed.iter().copied().collect::<Vec<_>>(),
        [false, true, true, false]
    );
}

#[test]
fn appending_and_mutation_preserve_combined_values() {
    let mut packed = PackedI32::new();
    packed.append_bytes(&[1, 2]).expect("first");
    assert_eq!(packed.packed_bytes(), Some([1, 2].as_slice()));
    packed.append_bytes(&[0x83, 0]).expect("overlong three");
    assert_eq!(packed.packed_bytes(), Some([1, 2, 3].as_slice()));
    packed.reserve(32);
    packed.as_mut().set(1, 129);
    let mut expected = Vec::new();
    VarintI32::encode(&[1, 129, 3], &mut expected);
    assert_eq!(packed.packed_bytes().unwrap_or_default(), expected);
    assert_eq!(packed.iter().copied().collect::<Vec<_>>(), [1, 129, 3]);
    let owned = PackedI32::from_repeated(Repeated::from_vec(vec![1, 129, 3]));
    assert_eq!(owned.packed_bytes(), packed.packed_bytes());
}

#[test]
fn fixed_appends_replace_cached_bytes_only_after_validation() {
    let mut packed = PackedFx32::new();
    packed.append_bytes(&[1, 0, 0, 0]).expect("first");
    assert_eq!(packed.packed_bytes(), Some([1, 0, 0, 0].as_slice()));
    packed.append_bytes(&[2, 0, 0, 0]).expect("second");
    let combined = [1, 0, 0, 0, 2, 0, 0, 0];
    assert_eq!(packed.packed_bytes(), Some(combined.as_slice()));
    assert!(packed.append_bytes(&[3, 0, 0]).is_err());
    assert_eq!(packed.packed_bytes(), Some(combined.as_slice()));
    assert_eq!(packed.as_slice(), [1, 2]);
}

#[test]
fn lazy_packed_runs_apply_the_root_frame_sharing_policy() {
    for (root_len, len, share) in [
        // A payload that fits inline never holds on to its frame.
        (1024, 1, false),
        (1024, Run::INLINE, false),
        (1024, Run::INLINE + 1, true),
        (1025, Run::INLINE + 1, false),
        (4096, 1023, false),
        (4096, 1024, true),
        (65536, 4095, false),
        (65536, 4096, true),
    ] {
        let root = Wire::from_bytes(crate::rt::Bytes::from(vec![1; root_len]));
        // The intermediate window must not hide the enclosing frame size.
        let nested = root.window(1, len + 3);
        let mut direct = PackedI64::new();
        direct.append_wire(nested.window(1, len + 1)).unwrap();
        let mut parsed = PackedI64::new();
        parsed
            .append_varint_run(&mut Some(nested.clone()), nested.as_slice(), 1, len + 1)
            .unwrap();
        for ids in [direct, parsed] {
            let inner = ids.inner.boxed().unwrap();
            assert!(inner.caches.decoded().is_none());
            let shared = matches!(&inner.run, Run::Wire(wire) if wire.is_shared());
            assert_eq!(shared, share, "root={root_len}, len={len}");
            assert_eq!(inner.run.as_slice().unwrap(), &root.as_slice()[2..len + 2]);
            assert!(ids.iter().copied().eq(std::iter::repeat_n(1, len)));
        }
    }

    let private = Wire::from_slice(&[1; 4096]);
    let mut ids = PackedI64::new();
    ids.append_wire(private.window(5, 105)).unwrap();
    let retained = ids.inner.boxed().unwrap().run.as_slice().unwrap();
    assert_eq!(retained.as_ptr(), private.as_slice()[5..].as_ptr());
}

#[test]
fn cloning_a_normalized_run_keeps_values_and_resets_output() {
    let mut ids = PackedI64::new();
    ids.append_bytes(&[0x81, 0]).unwrap();
    assert_eq!(ids.packed_bytes(), Some([1].as_slice()));
    let cold = ids.clone();
    assert!(cold.inner.boxed().unwrap().caches.decoded().is_none());
    assert_eq!(cold.as_slice(), [1]);
    assert_eq!(ids.as_slice(), [1]);

    // All three representations can be live after reading an overlong run.
    let source = ids.inner.boxed().unwrap();
    assert_eq!(source.run.as_slice().unwrap(), [0x81, 0]);
    assert_eq!(source.caches.encoded().unwrap(), &[1]);
    assert_eq!(source.caches.decoded().unwrap(), &[1]);
    // Every populated field pays for this box, so keep it in one place.
    #[cfg(target_pointer_width = "64")]
    assert_eq!((size_of_val(source), Run::INLINE), (104, 46));

    let copy = ids.clone();
    let inner = copy.inner.boxed().unwrap();
    assert!(inner.caches.encoded().is_none());
    assert_eq!(inner.caches.decoded().unwrap(), &[1]);
    ids.push(2);
    assert_eq!(copy.packed_bytes(), Some([1].as_slice()));
    assert_eq!(ids.packed_bytes(), Some([1, 2].as_slice()));
}

#[test]
fn short_borrowed_runs_keep_lazy_storage_and_merge_only_after_validation() {
    assert_eq!(size_of::<PackedI64>(), 4 * size_of::<usize>());
    for len in [1, 2, 15, 16, 17] {
        let mut data = vec![1; len];
        let mut ids = PackedI64::new();
        ids.append_bytes(&data).unwrap();
        data.fill(0);
        assert!(ids.append_bytes(&[0x80]).is_err());
        let inner = ids.inner.boxed().unwrap();
        assert!(inner.caches.decoded().is_none());
        let snapshot = ids.clone();
        ids.append_bytes(&[0x82, 0]).unwrap();
        assert!(
            ids.iter()
                .copied()
                .eq(std::iter::repeat_n(1, len).chain([2]))
        );
        assert!(snapshot.iter().copied().eq(std::iter::repeat_n(1, len)));
    }
}

#[test]
fn single_byte_storage_preserves_custom_payloads_and_checks_builtin_varints() {
    for byte in u8::MIN..=u8::MAX {
        let mut custom = Packed::<Custom>::new();
        custom.append_bytes(&[byte]).unwrap();
        let inner = custom.inner.boxed().unwrap();
        assert!(inner.caches.decoded().is_none());
        assert_eq!(inner.run.as_slice().unwrap(), &[byte]);
        assert_eq!(custom.as_slice(), &[byte % 2]);

        let mut ids = PackedI64::new();
        if byte < 0x80 {
            ids.append_bytes(&[byte]).unwrap();
            assert_eq!(ids.packed_bytes(), Some([byte].as_slice()));
            assert_eq!(ids.as_slice(), &[i64::from(byte)]);
        } else {
            assert!(ids.append_bytes(&[byte]).is_err());
            assert!(ids.is_empty());
        }
    }
}

#[test]
fn nonfinal_single_byte_runs_validate_and_preserve_the_caller_wire() {
    for byte in u8::MIN..=u8::MAX {
        let data = [1, byte, 0];
        let mut custom = Packed::<Custom>::new();
        custom.append_varint_run(&mut None, &data, 1, 2).unwrap();
        let inner = custom.inner.boxed().unwrap();
        assert!(inner.caches.decoded().is_none());
        assert_eq!(inner.run.as_slice().unwrap(), &[byte]);

        for mut slot in [
            None,
            Some(Wire::from_slice(&data)),
            Some(Wire::from_bytes(crate::rt::Bytes::copy_from_slice(&data))),
        ] {
            let ptr = slot.as_ref().map(|w| w.as_slice().as_ptr());
            let mut ids = PackedI64::new();
            let result = ids.append_varint_run(&mut slot, &data, 1, 2);
            assert_eq!(slot.as_ref().map(|w| w.as_slice().as_ptr()), ptr);
            if byte < 0x80 {
                result.unwrap();
                assert!(ids.inner.boxed().unwrap().caches.decoded().is_none());
                assert_eq!(ids.as_slice(), &[i64::from(byte)]);
            } else {
                assert!(result.is_err());
                assert!(ids.is_empty());
            }
        }
    }
}

#[test]
fn short_nonfinal_runs_preserve_width_and_normalize_only_on_write() {
    let mut slot = None;
    let mut custom = Packed::<Custom>::new();
    COUNTERS.with(|counts| counts.set((0, 0, 0)));
    let data = [3, 0xff, 0, 9];
    custom.append_varint_run(&mut slot, &data, 1, 1).unwrap();
    assert!(slot.is_none() && custom.inner.is_empty_slot());
    custom.append_varint_run(&mut slot, &data, 1, 3).unwrap();
    assert!(slot.is_none());
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (2, 0, 0));
    let wire = custom.inner.boxed().unwrap().run.as_slice().unwrap();
    assert_eq!(wire, &[0xff, 0]);

    for (payload, values, canonical) in [
        ([0xac, 2], &[300_i64][..], &[0xac, 2][..]),
        ([7, 0], &[7, 0], &[7, 0]),
        ([0x81, 0], &[1], &[1]),
    ] {
        let mut ids = PackedI64::new();
        let data = [2, payload[0], payload[1], 8, 1];
        ids.append_varint_run(&mut slot, &data, 1, 3).unwrap();
        assert!(slot.is_none());
        assert!(ids.inner.boxed().unwrap().caches.decoded().is_none());
        let mut copy = ids.clone();
        assert_eq!(ids.packed_bytes(), Some(canonical));
        assert_eq!(copy.as_slice(), values);
        copy.push(42);
        assert_eq!(ids.as_slice(), values);
        assert_eq!(ids.packed_bytes(), Some(canonical));
    }
    let mut flags = PackedBool::new();
    flags
        .append_varint_run(&mut slot, &[2, 3, 8, 1], 0, 2)
        .unwrap();
    assert_eq!(flags.packed_bytes(), Some([1, 1].as_slice()));

    // A following field cannot finish a truncated packed payload.
    let mut ids = PackedI64::new();
    assert!(
        ids.append_varint_run(&mut slot, &[7, 0x80, 8, 1], 0, 2)
            .is_err()
    );
    assert!(slot.is_none() && ids.inner.is_empty_slot());
}

#[test]
fn varint_runs_keep_the_first_payload_lazy_and_detach_short_input() {
    let data = [0x0a, 2, 0x81, 0];
    let mut root = None;
    let mut ids = PackedI64::new();
    ids.append_varint_run(&mut root, &data, 2, data.len())
        .unwrap();
    assert!(root.is_none());
    assert!(ids.inner.boxed().unwrap().caches.decoded().is_none());
    assert_eq!(ids.packed_bytes(), Some([1].as_slice()));

    let shared = crate::rt::Bytes::copy_from_slice(&data);
    let mut root = Some(Wire::from_bytes(shared.clone()));
    let mut ids = PackedI64::new();
    ids.append_varint_run(&mut root, &shared, 2, shared.len())
        .unwrap();
    let inner = ids.inner.boxed().unwrap();
    assert!(inner.caches.decoded().is_none());
    assert_eq!(inner.run.as_slice().unwrap(), &shared[2..]);
    assert_ne!(inner.run.as_slice().unwrap().as_ptr(), shared[2..].as_ptr());
    assert_eq!(ids.packed_bytes(), Some([1].as_slice()));

    // A later run has its own input and needs no parent backing.
    let mut next = None;
    assert!(ids.append_varint_run(&mut next, &[0x80, 0], 0, 1).is_err());
    assert_eq!(ids.packed_bytes(), Some([1].as_slice()));
    ids.append_varint_run(&mut next, &[2, 3], 0, 1).unwrap();
    assert!(next.is_none());
    assert_eq!(ids.packed_bytes(), Some([1, 2].as_slice()));
}

#[test]
fn fixed_runs_preserve_lazy_bytes_and_invalidate_caches_on_merge() {
    let mut field = Packed::<Ieee64>::new();
    let first = 0x7ff8_0000_0000_0001u64.to_le_bytes();
    let second = (-0.0f64).to_le_bytes();
    let pair = [first, second].concat();
    field.append_fixed_run(&[]).unwrap();
    assert!(field.inner.is_empty_slot());
    field.append_fixed_run(&first).unwrap();
    assert!(field.append_fixed_run(&second[..7]).is_err());
    assert_eq!(field.packed_bytes(), Some(first.as_slice()));
    assert_eq!(
        matches!(field.inner, Field::Values(_)),
        cfg!(target_endian = "little")
    );

    // Merge into the first wire run both before and after a getter.
    for read in [false, true] {
        let mut values = field.clone();
        if read {
            assert_eq!(
                values.iter().next().unwrap().to_bits(),
                u64::from_le_bytes(first)
            );
        }
        values.append_fixed_run(&second).unwrap();
        assert_eq!(values.packed_bytes(), Some(pair.as_slice()));
        assert!(values.append_fixed_run(&[1]).is_err());
        assert_eq!(values.packed_bytes(), Some(pair.as_slice()));
        values.append_fixed_run(&pair).unwrap();
        assert_eq!(values.packed_bytes().unwrap(), pair.repeat(2));
        assert_eq!(values.iter().len(), 4);
    }
}

#[test]
fn fixed_run_bytes_borrow_wire_or_initialized_values() {
    let mut field = Packed::<Ieee64>::new();
    let nan = 0x7ff8_0000_0000_0042u64.to_le_bytes();
    let minus_zero = (-0.0f64).to_le_bytes();
    assert_eq!(field.fixed_run_bytes(), None);
    field.append_fixed_run(&nan).unwrap();
    assert_eq!(field.fixed_run_bytes(), Some(nan.as_slice()));
    assert_eq!(
        matches!(field.inner, Field::Values(_)),
        cfg!(target_endian = "little")
    );

    field.append_fixed_run(&minus_zero).unwrap();
    let bytes = field.fixed_run_bytes().unwrap();
    assert_eq!(bytes, [nan, minus_zero].concat());
    #[cfg(target_endian = "little")]
    {
        assert_eq!(bytes.as_ptr(), field.as_slice().as_ptr().cast::<u8>());
        assert_eq!(
            matches!(field.inner, Field::Values(_)),
            cfg!(target_endian = "little")
        );
    }
    field.as_mut().set(1, 1.0);
    assert_eq!(
        field.fixed_run_bytes().unwrap(),
        [nan, 1f64.to_le_bytes()].concat()
    );
    field.as_mut().clear();
    assert_eq!(field.fixed_run_bytes(), None);
}

#[test]
fn fixed_width_wire_and_float_payload_bits_are_unchanged() {
    check_wire::<FixedU32>(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    check_wire::<FixedI64>(&[0xff; 16]);
    let mut floats = PackedF32::new();
    let bytes = [0x01, 0x00, 0xc0, 0x7f, 0x00, 0x00, 0x00, 0x80];
    floats.append_bytes(&bytes).expect("NaN and negative zero");
    assert_eq!(floats.packed_bytes(), Some(bytes.as_slice()));
    assert_eq!(
        floats
            .iter()
            .map(|value| value.to_bits())
            .collect::<Vec<_>>(),
        [0x7fc00001, 0x80000000]
    );
    assert_eq!(floats.clone().packed_bytes(), Some(bytes.as_slice()));
}

std::thread_local! {
    static COUNTERS: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
    static PANIC_DECODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static ERROR_DECODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PANIC_ENCODE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
enum Custom {}
impl PackedCodec for Custom {
    type Elem = u8;
    fn validate(_buf: &[u8]) -> Result<(), ParseError> {
        COUNTERS.with(|counts| {
            let (v, d, e) = counts.get();
            counts.set((v + 1, d, e));
        });
        Ok(())
    }
    fn decode(buf: &[u8], out: &mut Vec<u8>) -> Result<(), ParseError> {
        // A decoder can add a valid prefix before it discovers a failure.
        let panic = PANIC_DECODE.with(|flag| flag.replace(false));
        let fail = ERROR_DECODE.with(|flag| flag.replace(false));
        if panic || fail {
            out.push(1);
            assert!(!panic, "custom decode panic");
            return Err(ParseError::new("custom decode error"));
        }
        COUNTERS.with(|counts| {
            let (v, d, e) = counts.get();
            counts.set((v, d + 1, e));
        });
        out.extend(buf.iter().map(|value| value % 2));
        Ok(())
    }
    fn encode(elems: &[u8], out: &mut Vec<u8>) {
        assert!(
            !PANIC_ENCODE.with(|flag| flag.replace(false)),
            "custom encode panic"
        );
        COUNTERS.with(|counts| {
            let (v, d, e) = counts.get();
            counts.set((v, d, e + 1));
        });
        out.extend_from_slice(elems);
    }
}

#[test]
fn slice_append_validates_once_and_keeps_the_first_run_lazy() {
    COUNTERS.with(|counts| counts.set((0, 0, 0)));
    let mut packed = Packed::<Custom>::new();
    packed.append_bytes(&[2, 3]).expect("first run");
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (1, 0, 0));
    packed.append_bytes(&[]).expect("empty run");
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (2, 0, 0));
    packed.append_bytes(&[5]).expect("merge both runs");
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (3, 2, 0));
    assert_eq!(packed.packed_bytes(), Some([0, 1, 1].as_slice()));
}

#[test]
fn custom_codec_default_keeps_validation_and_normalization() {
    COUNTERS.with(|counts| counts.set((0, 0, 0)));
    let mut packed = Packed::<Custom>::new();
    packed
        .append_wire(Wire::from_slice(&[2, 3]))
        .expect("custom validated");
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (1, 0, 0));
    for _ in 0..3 {
        assert_eq!(packed.packed_bytes(), Some([0, 1].as_slice()));
    }
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (1, 1, 1));
    assert_eq!(packed.clone().packed_bytes(), Some([0, 1].as_slice()));
    assert_eq!(COUNTERS.with(std::cell::Cell::get), (1, 1, 2));
}

#[test]
fn custom_codec_panics_do_not_publish_partial_caches() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for decode in [false, true] {
        let mut packed = Packed::<Custom>::new();
        packed
            .append_wire(Wire::from_slice(&[2, 3]))
            .expect("custom validated");
        if decode {
            PANIC_DECODE.with(|flag| flag.set(true));
        } else {
            PANIC_ENCODE.with(|flag| flag.set(true));
        }
        assert!(catch_unwind(AssertUnwindSafe(|| packed.packed_bytes())).is_err());
        assert_eq!(packed.packed_bytes(), Some([0, 1].as_slice()));
        packed.push(7);
        assert_eq!(packed.packed_bytes(), Some([0, 1, 7].as_slice()));
    }
}

#[test]
fn unknown_fields_remain_alongside_canonical_packed_wire() {
    use crate::wire::{UnknownField, UnknownFields, encode_len_field};
    let mut packed = PackedI32::new();
    packed.append_bytes(&[1, 2, 3]).expect("packed run");
    let mut unknown = UnknownFields::default();
    unknown.fields.push(UnknownField::Varint {
        number: 9,
        value: 129,
    });
    unknown.fields.push(UnknownField::LengthDelimited {
        number: 10,
        value: vec![0xff, 0x80],
    });
    let mut out = Vec::new();
    encode_len_field(&mut out, 1, packed.packed_bytes().expect("packed"));
    unknown.encode(&mut out);
    let expected = [0x0a, 3, 1, 2, 3, 0x48, 0x81, 1, 0x52, 2, 0xff, 0x80];
    assert_eq!(out, expected);
    assert_eq!(unknown.encoded_len(), 7);
}

fn check_append_decode_failure(panic: bool, cached: bool) {
    check_append_recovery(panic, cached, Packed::append_bytes);
    check_append_recovery(panic, cached, |field, buf| {
        field.append_wire(Wire::from_slice(buf))
    });
}

fn check_append_recovery(
    panic: bool,
    cached: bool,
    append: impl Fn(&mut Packed<Custom>, &[u8]) -> Result<(), ParseError>,
) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut packed = Packed::<Custom>::new();
    append(&mut packed, &[1]).expect("first run");
    if cached {
        assert_eq!(packed.packed_bytes(), Some([1].as_slice()));
    }
    if panic {
        PANIC_DECODE.with(|flag| flag.set(true));
    } else {
        ERROR_DECODE.with(|flag| flag.set(true));
    }
    let result = catch_unwind(AssertUnwindSafe(|| append(&mut packed, &[3])));
    if panic {
        assert!(result.is_err());
    } else {
        assert!(matches!(result, Ok(Err(_))));
    }
    assert!(packed.is_empty());
    assert_eq!(packed.packed_bytes(), None);
    append(&mut packed, &[2]).expect("new valid run");
    assert_eq!(packed.packed_bytes(), Some([0].as_slice()));
    assert_eq!(packed.iter().copied().collect::<Vec<_>>(), [0]);
}

#[test]
fn recovered_packed_field_detaches_a_short_shared_run() {
    let mut packed = Packed::<Custom>::new();
    packed.push(7);
    ERROR_DECODE.with(|flag| flag.set(true));
    assert!(packed.append_wire(Wire::from_slice(&[3])).is_err());

    let root = Wire::from_bytes(crate::rt::Bytes::from(vec![1; 4096]));
    packed.append_wire(root.window(5, 6)).unwrap();
    let inner = packed.inner.boxed().unwrap();
    assert!(inner.caches.decoded().is_none());
    assert!(matches!(inner.run, Run::Inline { .. }));
    assert_eq!(packed.as_slice(), &[1]);
}

#[test]
fn push_after_failed_append_starts_with_an_empty_vector() {
    let mut packed = Packed::<Custom>::new();
    packed.push(7);
    assert_eq!(packed.packed_bytes(), Some([7].as_slice()));
    ERROR_DECODE.with(|flag| flag.set(true));
    assert!(packed.append_wire(Wire::from_slice(&[3])).is_err());
    // Write immediately, before a read or another append can initialize the vector.
    packed.push(9);
    assert_eq!(packed.packed_bytes(), Some([9].as_slice()));
}

#[test]
fn append_decode_failure_error_does_not_reuse_previous_encoded_bytes() {
    check_append_decode_failure(false, true);
}

#[test]
fn append_decode_failure_panic_does_not_reuse_previous_encoded_bytes() {
    check_append_decode_failure(true, true);
}

#[test]
fn append_propagates_a_decode_error_in_the_first_lazy_segment() {
    check_append_decode_failure(false, false);
}

#[test]
fn append_recovers_after_a_panic_in_the_first_lazy_segment() {
    check_append_decode_failure(true, false);
}

#[test]
fn fixed_byte_append_does_not_publish_a_failed_decode() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    enum Fixed {}
    impl PackedCodec for Fixed {
        type Elem = u8;
        const MEMCPY_SAFE: bool = true;
        fn validate(_: &[u8]) -> Result<(), ParseError> {
            Ok(())
        }
        fn decode(buf: &[u8], out: &mut Vec<u8>) -> Result<(), ParseError> {
            out.extend_from_slice(buf);
            match buf {
                [2] => Err(ParseError::new("decode failed")),
                [3] => panic!("decode panicked"),
                _ => Ok(()),
            }
        }
        fn encode(values: &[u8], out: &mut Vec<u8>) {
            out.extend_from_slice(values);
        }
    }

    fn check(append: impl Fn(&mut Packed<Fixed>, &[u8]) -> Result<(), ParseError>) {
        for value in [2, 3] {
            let mut field = Packed::<Fixed>::new();
            append(&mut field, &[1]).expect("first run");
            assert_eq!(field.packed_bytes(), Some([1].as_slice()));
            let result = catch_unwind(AssertUnwindSafe(|| append(&mut field, &[value])));
            if value == 2 {
                assert!(matches!(result, Ok(Err(_))));
            } else {
                assert!(result.is_err());
            }
            assert_eq!(field.packed_bytes(), None);
            append(&mut field, &[4]).expect("new run");
            assert_eq!(field.as_slice(), [4]);
            assert_eq!(field.packed_bytes(), Some([4].as_slice()));
        }
    }

    check(Packed::append_bytes);
    // The first wire run stays lazy. Its decode succeeds before the next fails.
    check(|field, buf| field.append_wire(Wire::from_slice(buf)));
}

#[test]
fn wide_varint_batches_match_scalar_output_across_growth_boundaries() {
    for len in [0, 1, 8, 9, 15, 16, 17, 18, 63, 64, 65, 129, 256, 1025] {
        // The long runs are too slow in Miri. These cross one 16-value block.
        if cfg!(miri) && len > 18 {
            continue;
        }
        for first in [0, 127, 128, 1 << 56, i64::MAX, -1, i64::MIN] {
            // Moving the first wide value changes the initial buffer growth.
            for offset in 0..=9 {
                let mut values = vec![first; len];
                for (i, value) in values.iter_mut().enumerate().skip(offset) {
                    *value = [i64::MIN, 127, 128, -1, i64::MAX][i % 5];
                }
                for mut out in [Vec::new(), vec![9, 8, 7], Vec::with_capacity(64)] {
                    let mut expected = out.clone();
                    for &value in &values {
                        encode_varint(&mut expected, value as u64);
                    }
                    VarintI64::encode(&values, &mut out);
                    assert_eq!(out, expected, "len {len}, first {first}, offset {offset}");
                }
            }
        }
    }
}

#[test]
fn short_int64_reservation_matches_scalar_growth() {
    // Eight single-byte IDs followed by a nine- or ten-byte value grow
    // directly to 17 or 18 bytes. Reserving 16 would overshoot to 32.
    let values = [0, 127, 128, (1 << 56) - 1, 1 << 56, i64::MAX, -1, i64::MIN];
    for len in 8..=17 {
        for split in 0..=len {
            for first in values {
                for last in values {
                    let mut ids = vec![first; len];
                    ids[split..].fill(last);
                    let mut expected = Vec::new();
                    for &v in &ids {
                        encode_varint(&mut expected, v as u64);
                    }
                    let mut actual = Vec::new();
                    VarintI64::encode(&ids, &mut actual);
                    assert_eq!(actual, expected, "{ids:?}");
                    assert_eq!(actual.capacity(), expected.capacity(), "{ids:?}");
                }
            }
        }
    }
}

#[test]
fn short_uint32_runs_match_scalar_growth_and_partial_errors() {
    // All short-run continuation patterns, including a lone continuation
    // at the eight-byte boundary and non-minimal trailing zeros.
    for len in 0..16 {
        for mask in 0..(1_u16 << len) {
            let mut input = [0u8; 15];
            let wire = &mut input[..len];
            for (i, byte) in wire.iter_mut().enumerate() {
                *byte = if mask & (1 << i) != 0 { 0x81 } else { 0 };
            }
            let mut expected = Vec::new();
            let mut pos = 0;
            let scalar = loop {
                if pos == len {
                    break Ok(());
                }
                match decode_varint(wire, &mut pos) {
                    Ok(v) => expected.push(v as u32),
                    Err(e) => break Err(e),
                }
            };
            let mut actual = Vec::new();
            assert_eq!(VarintU32::decode(wire, &mut actual), scalar);
            assert_eq!(actual, expected, "{wire:?}");
            assert_eq!(actual.capacity(), expected.capacity(), "{wire:?}");
        }
    }
}

#[test]
fn uint32_runs_preserve_supplied_storage() {
    for len in (0..=16).chain([32, 1024]) {
        let values: Vec<u32> = (0..len).map(|i| 128 + i).collect();
        let mut payload = Vec::new();
        VarintU32::encode(&values, &mut payload);
        let mut out = Vec::with_capacity(values.len() + 1);
        out.push(17);
        let capacity = out.capacity();
        VarintU32::decode(&payload, &mut out).unwrap();
        assert_eq!(out[0], 17);
        assert_eq!(&out[1..], values);
        assert_eq!(out.capacity(), capacity);
    }
}

#[test]
fn inline_runs_hold_every_length_and_reject_the_first_that_does_not_fit() {
    let input: Vec<u8> = (1..=Run::INLINE as u8 + 1).collect();
    for len in 1..=Run::INLINE {
        for split in 0..=len {
            let mut run = Run::None;
            assert!(run.append_inline(&input[..split]));
            assert!(run.append_inline(&input[split..len]));
            assert_eq!(run.as_slice(), Some(&input[..len]));
            assert!(!run.append_inline(&vec![9; Run::INLINE - len + 1]));
            assert_eq!(run.as_slice(), Some(&input[..len]));
        }
    }
    assert!(matches!(Run::detached(&input), Run::Wire(_)));
}

#[test]
#[cfg(pbrs_std)]
fn concurrent_first_reads_agree_on_one_vector() {
    // Overlong encodings make both caches race. Every thread must see the
    // same finished buffers, whichever one published them.
    let rounds = if cfg!(miri) { 20 } else { 2_000 };
    for round in 0..rounds {
        let mut ids = PackedI64::new();
        ids.append_bytes(&[0x81, 0, 0xac, 2, round as u8 & 0x7f])
            .unwrap();
        let expected = [1, 300, i64::from(round as u8 & 0x7f)];
        let barrier = std::sync::Barrier::new(3);
        let seen: Vec<_> = std::thread::scope(|scope| {
            let readers: Vec<_> = (0..3)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        let values = ids.as_slice();
                        assert_eq!(values, expected);
                        let bytes = ids.packed_bytes().unwrap();
                        assert_eq!(bytes[..3], [1, 0xac, 2]);
                        (values.as_ptr() as usize, bytes.as_ptr() as usize)
                    })
                })
                .collect();
            readers.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(seen.iter().all(|pointers| *pointers == seen[0]));
    }
}

#[test]
fn packed_fields_stay_shareable_and_unwind_safe() {
    fn check<T: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    check::<PackedI64>();
    check::<PackedF32>();
    check::<PackedBool>();
}
