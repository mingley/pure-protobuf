//! MessageSet, generated WKT accessors, and view reads.

#![allow(
    unsafe_code,
    clippy::disallowed_methods,
    clippy::let_underscore_must_use,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::unimplemented,
    unreachable_pub,
    reason = "integration tests are sync; generated fixtures live in the test crate"
)]
use pbrs::gencode::TestAllTypesProto2;
use pbrs::gencode::TestAllTypesProto3;
use pbrs::gencode::{
    Any, BoolValue, Duration, Empty, FieldMask, ListValue, Struct, Timestamp, Value,
};
use pbrs::prelude::*;
use pbrs::{Parse, Serialize};

#[test]
fn tat_default_is_empty_and_zeroed() {
    let a = TestAllTypesProto3::new();
    let b = TestAllTypesProto3::default();
    assert_eq!(a, b);
    assert!(Serialize::serialize(&a).unwrap().is_empty());
    assert!(std::mem::size_of::<TestAllTypesProto3>() < 4096);
}

#[test]
fn typed_serialization_preflights_the_wire_size_before_allocating() {
    // Probe the same macro used by generated bindings. With usize::MAX
    // capacity the unchecked path panics before allocating on both 32-
    // and 64-bit hosts. No large messages or allocations are needed.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct SizeProbe(u64);

    impl SizeProbe {
        const FULL_NAME: &'static str = "test.SizeProbe";
        const EMPTY_PARSE_OK: bool = true;

        fn compute_size(&self) -> u64 {
            self.0
        }
        fn write_to(&self, out: &mut impl pbrs::rt::WireOut) {
            assert!(matches!(self.0, 2 | 5), "unexpected write");
            out.push(10);
            out.push(3);
            out.extend_from_slice(b"abc");
        }
        fn check_required(&self) -> Result<(), pbrs::ParseError> {
            Ok(())
        }
        fn merge_bytes(&mut self, _: &[u8], _: u32) -> Result<(), pbrs::ParseError> {
            Err(pbrs::ParseError)
        }
        fn merge_bytes_dont_enforce(&mut self, _: &[u8], _: u32) -> Result<(), pbrs::ParseError> {
            Err(pbrs::ParseError)
        }
        fn merge_inner(
            &mut self,
            _: &[u8],
            _: &mut Option<pbrs::rt::Wire>,
            _: &mut usize,
            _: u32,
            _: bool,
            _: Option<u32>,
        ) -> Result<(), pbrs::ParseError> {
            Err(pbrs::ParseError)
        }
    }
    pbrs::impl_typed_message!(SizeProbe, SizeProbeView, SizeProbeMut);

    let mut large = SizeProbe(u64::MAX);
    assert!(large.serialize().is_err());
    assert!(large.as_view().serialize().is_err());
    assert!(large.as_mut().serialize().is_err());
    assert!(SizeProbe::default().serialize().unwrap().is_empty());

    // A handwritten writer can underestimate its size. The slice still
    // has to fit even if the two header bytes used the entire reservation.
    for size in [2, 5] {
        #[cfg(feature = "copy-counts")]
        let before = pbrs::copy_counts::copy_counts();
        assert_eq!(SizeProbe(size).serialize().unwrap(), b"\x0a\x03abc");
        #[cfg(feature = "copy-counts")]
        {
            let after = pbrs::copy_counts::copy_counts();
            assert!(after.emit_calls > before.emit_calls);
            assert!(after.emit_bytes - before.emit_bytes >= 3);
        }
    }
}

#[test]
fn generated_empty_output_tracks_mutation_and_unknown_fields() {
    use pbrs::gencode::{Int64Value, StringValue};

    let mut empty = Empty::new();
    assert!(empty.serialize().unwrap().is_empty());
    // A message with no known fields can still carry unknown values.
    let wire = [8, 0, 18, 0];
    empty.merge_from_bytes(&wire).unwrap();
    assert_eq!(empty.as_view().serialize().unwrap(), wire);
    empty.clear();
    assert!(empty.as_mut().serialize().unwrap().is_empty());

    let mut id = Int64Value::parse(&[8, 0]).unwrap();
    assert!(id.serialize().unwrap().is_empty());
    id.set_value(7);
    assert_eq!(id.serialize().unwrap(), [8, 7]);
    id.set_value(0);
    assert!(id.serialize().unwrap().is_empty());

    let mut name = StringValue::parse(&[10, 0]).unwrap();
    assert!(name.serialize().unwrap().is_empty());
    name.set_value("ada");
    assert_eq!(name.serialize().unwrap(), b"\x0a\x03ada");
    name.set_value("");
    assert!(name.serialize().unwrap().is_empty());
}

#[test]
fn generated_integer_encode_and_merge_reuse_storage_across_widths() {
    use pbrs::gencode::Int64Value;

    let mut src = Int64Value::new();
    let mut dst = Int64Value::new();
    let mut buf = Vec::with_capacity(11);
    for width in [4, 10, 1, 8, 3, 9, 2, 6, 5, 7] {
        // Use the smallest unsigned payload of each width. At
        // width ten this sets the sign bit and encodes i64::MIN.
        let value = 1_i64 << (7 * (width - 1));
        let mut expected = vec![8];
        expected.extend(std::iter::repeat_n(0x80, width - 1));
        expected.push(1);
        src.set_value(value);
        assert_eq!(src.serialized_len(), expected.len());
        buf.clear();
        src.encode(&mut buf).unwrap();
        assert_eq!(buf, expected);
        dst.merge_from_bytes(&buf).unwrap();
        assert_eq!(dst.value(), value);
        assert_eq!(dst.serialized_len(), expected.len());

        // An omitted proto3 default must leave the last value and its size intact.
        src.set_value(0);
        buf.clear();
        src.encode(&mut buf).unwrap();
        assert!(buf.is_empty());
        dst.merge_from_bytes(&buf).unwrap();
        assert_eq!(dst.value(), value);
        assert_eq!(dst.serialized_len(), expected.len());
        assert_eq!(dst.serialize().unwrap(), expected);
    }
}

#[test]
fn single_scalar_merge_observes_depth_and_trailing_fields() {
    use pbrs::RECURSION_LIMIT;
    use pbrs::gencode::Int64Value;

    let mut value = Int64Value::parse(&[8, 1, 16, 7]).unwrap();
    assert_eq!(value.serialized_len(), 4);
    value.merge_bytes(&[8, 128, 1], RECURSION_LIMIT).unwrap();
    assert!(value.merge_bytes(&[8, 2], RECURSION_LIMIT + 1).is_err());
    assert_eq!(value.serialize().unwrap(), [8, 128, 1, 16, 7]);

    // A second value wins, even with a nonminimal tag. Completed fields
    // survive a later error, and unknown fields retain their order.
    value.merge_from_bytes(&[8, 3, 136, 0, 4, 16, 9]).unwrap();
    assert_eq!(value.serialize().unwrap(), [8, 4, 16, 7, 16, 9]);
    assert!(value.merge_from_bytes(&[8, 5, 8, 128]).is_err());
    assert_eq!(value.serialize().unwrap(), [8, 5, 16, 7, 16, 9]);
}

#[test]
fn scalar_varint_merge_preserves_adjacent_payload_bits() {
    // Each shifted continuation bit overlaps the next group's low bit.
    // Toggle those payload bits independently, including bit 63 and
    // nonminimal encodings whose last group is zero.
    for width in 3..=10 {
        let mut wire = vec![0x80; width + 3];
        wire[0] = 8; // seconds
        wire[1] = 0x85;
        wire[width + 1..].copy_from_slice(&[16, 7]); // nanos follows immediately
        let mut dst = Timestamp::new();
        for bits in 0..(1u16 << (width - 1)) {
            let mut seconds = 5i64;
            for group in 1..width {
                let bit = ((bits >> (group - 1)) & 1) as u8;
                wire[group + 1] = 0x80 | bit;
                seconds |= i64::from(bit) << (7 * group);
            }
            wire[width] &= 0x7f;
            dst.set_nanos(0);
            dst.merge_from_bytes(&wire).unwrap();
            assert_eq!((dst.seconds(), dst.nanos()), (seconds, 7), "{wire:x?}");
        }
    }
}

#[test]
fn scalar_varint_merge_retains_completed_fields_on_truncated_and_overflowing_values() {
    // A nonminimal 300 followed by a duplicate. Only a complete second
    // value replaces the first, even when it encodes the default value.
    let first = [8, 0xac, 0x82, 0];
    for width in 1..=10 {
        let mut bytes = first.to_vec();
        bytes.push(8);
        bytes.extend(std::iter::repeat_n(0x80, width - 1));
        let mut dst = Timestamp::new();
        dst.set_seconds(1);
        assert_eq!(dst.serialized_len(), 2);
        assert!(dst.merge_from_bytes(&bytes).is_err());
        assert_eq!(dst.seconds(), 300);
        assert_eq!(dst.serialize().unwrap(), [8, 0xac, 2]);

        bytes.push(0);
        dst.merge_from_bytes(&bytes).unwrap();
        assert_eq!(dst.seconds(), 0);
        assert_eq!(dst.serialized_len(), 0);
    }

    for last in [0x80, 0xff] {
        let mut bytes = first.to_vec();
        bytes.push(8);
        bytes.extend([0xff; 9]);
        bytes.extend([last, 16, 9]);
        let mut dst = Timestamp::new();
        assert!(dst.merge_from_bytes(&bytes).is_err());
        assert_eq!((dst.seconds(), dst.nanos()), (300, 0));
    }
}

#[test]
fn scalar_merge_preserves_destination_unknowns_and_appends_source_unknowns() {
    // Field 3 is unknown to Timestamp. Preserve both occurrences in order.
    let mut dst = Timestamp::parse(&[8, 1, 16, 2, 24, 3]).unwrap();
    let mut src = Timestamp::new();
    src.set_seconds(300);
    let _ = dst.serialized_len();
    dst.as_mut().merge_from(src.as_view());
    assert_eq!(dst.serialize().unwrap(), [8, 172, 2, 16, 2, 24, 3]);
    let other = Timestamp::parse(&[16, 4, 24, 5]).unwrap();
    dst.merge_from(other.as_view());
    let expected = [8, 172, 2, 16, 4, 24, 3, 24, 5];
    assert_eq!(dst.serialized_len(), expected.len());
    assert_eq!(dst.serialize().unwrap(), expected);
}

#[test]
fn scalar_merge_uses_wire_presence_for_float_bits_and_bools() {
    use pbrs::gencode::{DoubleValue, FloatValue};

    let mut dst = BoolValue::new();
    dst.set_value(true);
    dst.merge_from(BoolValue::new());
    assert!(dst.value());

    macro_rules! check_float {
        ($wrapper:ty, $nan:expr) => {{
            let mut dst = <$wrapper>::new();
            dst.set_value(1.5);
            let mut src = <$wrapper>::new();
            for value in [0.0, -0.0, $nan, 0.0] {
                src.set_value(value);
                let mut expected = dst.clone();
                expected
                    .merge_from_bytes(&src.serialize().unwrap())
                    .unwrap();
                let _ = dst.serialized_len();
                dst.merge_from(src.as_view());
                assert_eq!(dst.value().to_bits(), expected.value().to_bits());
                assert_eq!(dst.serialize().unwrap(), expected.serialize().unwrap());
            }
        }};
    }
    check_float!(FloatValue, f32::from_bits(0x7fc0_1234));
    check_float!(DoubleValue, f64::from_bits(0x7ff8_0000_0000_1234));
}

#[test]
fn generated_wkt_timestamp_roundtrip() {
    let mut t = Timestamp::new();
    t.set_seconds(1);
    t.set_nanos(2);
    let b = Serialize::serialize(&t).unwrap();
    let q = Timestamp::parse(&b).unwrap();
    assert_eq!(q.seconds(), 1);
    assert_eq!(q.nanos(), 2);
    assert_eq!(
        <Timestamp as pbrs::MessageName>::FULL_NAME,
        "google.protobuf.Timestamp"
    );
}

#[test]
fn generated_wkt_duration_any_empty_mask() {
    let mut d = Duration::new();
    d.set_seconds(3);
    d.set_nanos(4);
    assert_eq!(
        Duration::parse(&Serialize::serialize(&d).unwrap())
            .unwrap()
            .seconds(),
        3
    );

    let mut a = Any::new();
    a.set_type_url("type.googleapis.com/google.protobuf.Empty");
    assert_eq!(
        Any::parse(&Serialize::serialize(&a).unwrap())
            .unwrap()
            .type_url(),
        "type.googleapis.com/google.protobuf.Empty"
    );

    let e = Empty::new();
    assert!(Serialize::serialize(&e).unwrap().is_empty());

    let mut m = FieldMask::new();
    m.paths_mut().push("foo");
    assert_eq!(
        FieldMask::parse(&Serialize::serialize(&m).unwrap())
            .unwrap()
            .paths()
            .len(),
        1
    );

    let mut w = BoolValue::new();
    w.set_value(true);
    assert!(
        BoolValue::parse(&Serialize::serialize(&w).unwrap())
            .unwrap()
            .value()
    );

    let s = Struct::new();
    let _ = ListValue::new();
    let _ = Value::new();
    assert_eq!(s.fields().len(), 0);
}

#[test]
fn unknown_group_accepts_non_minimal_keys_and_checks_the_end_number() {
    // Group 2000 wraps field 1 with value 7. Field 1 outside the group
    // confirms that the end tag consumed exactly its own bytes.
    let mut wire = [0x83, 0xfd, 0, 0x88, 0, 0x87, 0, 0x84, 0xfd, 0, 8, 9];
    let message = TestAllTypesProto3::parse(&wire).unwrap();
    assert_eq!(message.optional_int32(), 9);
    assert_eq!(
        Serialize::serialize(&message).unwrap(),
        [8, 9, 0x83, 0x7d, 8, 7, 0x84, 0x7d]
    );
    wire[7] = 0x8c; // end group 2001
    assert!(TestAllTypesProto3::parse(&wire).is_err());
}

#[test]
fn packed_truncated_is_err() {
    // repeated_int32 (field 31), packed on the wire with no final terminator.
    let buf = vec![0xFA, 0x01, 0x02, 0x80, 0x80];
    assert!(pbrs::gencode::TestAllTypesProto3::parse(&buf).is_err());
}

#[test]
fn packed_runs_and_unpacked_values_keep_order_through_replacement() {
    // Field 76, packed_int64. The first run uses an overlong encoding of one.
    let input = [
        0xe2, 4, 2, 0x81, 0, 0xe2, 4, 1, 2, 0xe0, 4, 3, 0xe2, 4, 2, 0x80, 1,
    ];
    let mut message = TestAllTypesProto3::parse(&input).unwrap();
    let canonical = [0xe2, 4, 5, 1, 2, 3, 0x80, 1];
    assert_eq!(Serialize::serialize(&message).unwrap(), canonical);
    assert_eq!(
        message.packed_int64().iter().collect::<Vec<_>>(),
        [1, 2, 3, 128]
    );

    let original = message.clone();
    message.set_packed_int64([-1, 128]);
    let bytes = Serialize::serialize(&message).unwrap();
    let mut parsed = TestAllTypesProto3::parse(&bytes).unwrap();
    parsed.packed_int64_mut().push(3);
    assert_eq!(
        parsed.packed_int64().iter().collect::<Vec<_>>(),
        [-1, 128, 3]
    );
    message.set_packed_int64([0_i64; 0]);
    assert!(Serialize::serialize(&message).unwrap().is_empty());
    assert_eq!(Serialize::serialize(&original).unwrap(), canonical);
}

#[test]
fn varint_output_matches_base_128_digits_and_fits_exact_sinks() {
    use pbrs::rt::{WireOut, encode_varint, varint_len};

    #[derive(Default)]
    struct RecordingSink {
        bytes: Vec<u8>,
        slices: usize,
        singles: usize,
    }

    impl WireOut for RecordingSink {
        fn put_u8(&mut self, byte: u8) {
            self.singles += 1;
            self.bytes.push(byte);
        }

        fn put_slice(&mut self, bytes: &[u8]) {
            self.slices += 1;
            self.bytes.extend_from_slice(bytes);
        }
    }

    fn check(value: u64) {
        // Independent base-128 reference, including the final digit of zero.
        let mut remaining = value;
        let mut expected = Vec::new();
        loop {
            let digit = (remaining % 128) as u8;
            remaining /= 128;
            if remaining == 0 {
                expected.push(digit);
                break;
            }
            expected.push(digit | 0x80);
        }

        assert_eq!(varint_len(value), expected.len() as u64, "{value:#x}");
        let mut sink = RecordingSink::default();
        encode_varint(&mut sink, value);
        assert_eq!(sink.bytes, expected, "{value:#x}");
        assert_eq!(sink.slices, usize::from(expected.len() > 1));
        assert_eq!(sink.singles, usize::from(expected.len() == 1));

        let mut bytes = [0xa5; 12];
        let mut window = &mut bytes[1..=expected.len()];
        encode_varint(&mut window, value);
        assert!(window.is_empty());
        assert_eq!(&bytes[1..=expected.len()], expected);
        assert_eq!(bytes[0], 0xa5);
        assert_eq!(bytes[expected.len() + 1], 0xa5);
    }

    check(0);
    check(u64::MAX);
    for bit in 0..64 {
        let boundary = 1u64 << bit;
        check(boundary - 1);
        check(boundary);
        check(boundary + 1);
        check(!boundary);
    }
    // Exercise every digit with nonzero neighbors on both sides of the
    // three- and four-byte boundary, including digits that shorten the value.
    for shift in [0, 7, 14, 21] {
        for digit in 0..128 {
            let value = (0x0aaa_aaaa & !(0x7f << shift)) | (digit << shift);
            check(value);
            check(value & 0x1f_ffff);
        }
    }
    let mut bits = 0x61f8_32b9_40dc_e7a5u64;
    for _ in 0..4096 {
        bits ^= bits << 13;
        bits ^= bits >> 7;
        bits ^= bits << 17;
        check(bits);
        check(bits | 1 << 63);
        check(bits >> (bits % 64));
    }
}

#[test]
fn generated_size_tracks_varints_and_length_prefixes_after_edits() {
    let mut msg = TestAllTypesProto3::new();
    for (value, width) in [
        (0, 0),
        (127, 1),
        (128, 2),
        (i64::MAX, 9),
        (-1, 10),
        (1, 1),
        (i64::MIN, 10),
        (0, 0),
    ] {
        msg.set_optional_int64(value);
        let size = width + usize::from(value != 0);
        assert_eq!(msg.serialized_len(), size);
        assert_eq!(msg.serialize().unwrap().len(), size);
    }

    // Field 15 has a one-byte tag. Empty proto3 bytes are omitted.
    for (len, prefix) in [(127, 1), (128, 2), (16_383, 2), (16_384, 3), (1, 1), (0, 0)] {
        msg.set_optional_bytes(vec![0x81; len]);
        let size = len + prefix + usize::from(len != 0);
        assert_eq!(msg.serialized_len(), size);
        let mut bytes = vec![0; size];
        let mut window = bytes.as_mut_slice();
        msg.encode(&mut window).unwrap();
        assert!(window.is_empty());
        assert_eq!(msg.serialize().unwrap(), bytes);
    }
}

#[test]
fn unknown_varint_size_includes_the_full_tag() {
    // Three low bits of a field key are reserved for its wire type.
    for (number, tag_len) in [
        (15_u64, 1),
        (16, 2),
        (2_047, 2),
        (2_048, 3),
        (262_143, 3),
        (262_144, 4),
        (33_554_431, 4),
        (33_554_432, 5),
        (536_870_911, 5),
    ] {
        let mut wire = Vec::new();
        pbrs::rt::encode_varint(&mut wire, number << 3);
        pbrs::rt::encode_varint(&mut wire, u64::MAX);
        let parsed = Empty::parse(&wire).unwrap();
        assert_eq!(parsed.serialized_len(), tag_len + 10);
        assert_eq!(parsed.serialize().unwrap(), wire);
    }
}

#[test]
fn unknown_fields_follow_the_edited_scalar_and_keep_their_order() {
    // Two occurrences of field 3 surround a group containing field 1.
    let suffix = [0x18, 0xac, 2, 0x23, 8, 7, 0x24, 0x18, 1];
    let mut timestamp = Timestamp::parse(&suffix).unwrap();
    for (seconds, prefix) in [(1, &[8, 1][..]), (16_384, &[8, 0x80, 0x80, 1]), (0, &[])] {
        timestamp.set_seconds(seconds);
        let expected = [prefix, &suffix].concat();
        assert_eq!(timestamp.serialized_len(), expected.len());
        let mut out = vec![0; expected.len()];
        let mut remaining = out.as_mut_slice();
        timestamp.encode(&mut remaining).unwrap();
        assert!(remaining.is_empty());
        assert_eq!(out, expected);
        assert_eq!(timestamp.serialize().unwrap(), expected);
    }
    assert!(Timestamp::parse(&suffix[..6]).is_err()); // missing end group
}

#[test]
fn failed_merge_keeps_complete_unknowns_and_discards_the_incomplete_field() {
    // Timestamp.seconds expects a varint. Preserve the length-delimited field
    // with the same number, then a group containing a nested nanos tag.
    let update = [8, 0xac, 2, 10, 2, 8, 7, 35, 16, 9, 36, 24, 2];
    let expected = [8, 0xac, 2, 24, 1, 10, 2, 8, 7, 35, 16, 9, 36, 24, 2];
    for tail in [
        &[10, 2, 7][..], // Truncated length-delimited field.
        &[29, 1, 2, 3],  // Truncated fixed32.
        &[35, 8, 7, 44], // End tag for a different group.
    ] {
        let bytes = [update.as_slice(), tail].concat();
        for shared in [false, true] {
            let mut dst = Timestamp::parse(&[8, 1, 24, 1]).unwrap();
            assert_eq!(dst.serialized_len(), 4);
            let result = if shared {
                dst.merge_from_bytes_shared(pbrs::rt::Bytes::copy_from_slice(&bytes))
            } else {
                dst.merge_from_bytes(&bytes)
            };
            assert!(result.is_err());
            assert_eq!((dst.seconds(), dst.nanos()), (300, 0));
            assert_eq!(dst.serialized_len(), expected.len());
            assert_eq!(dst.serialize().unwrap(), expected);

            dst.merge_from_bytes(&[24, 3]).unwrap();
            assert_eq!(
                dst.serialize().unwrap(),
                [expected.as_slice(), &[24, 3]].concat()
            );
        }
    }
}

#[test]
fn retaining_no_unknown_fields_is_equivalent_to_clearing() {
    let mut unknown = pbrs::UnknownFields::default();
    for (value, expected) in [(300, &[0x18, 0xac, 2][..]), (1, &[0x18, 1])] {
        unknown
            .fields
            .push(pbrs::rt::UnknownField::Varint { number: 3, value });
        let mut bytes = Vec::new();
        unknown.encode(&mut bytes);
        assert_eq!(unknown.encoded_len(), expected.len() as u64);
        assert_eq!(bytes, expected);
        unknown.fields.retain(|_| false);
        assert_eq!(unknown.encoded_len(), 0);
        unknown.encode(&mut bytes);
        assert_eq!(bytes, expected);
    }
}

#[test]
fn generated_fields_preserve_full_width_varints() {
    let mut msg = TestAllTypesProto3::new();
    msg.set_optional_int32(-1);
    msg.set_optional_int64(i64::MIN);
    msg.set_optional_uint64(1 << 63);
    msg.set_optional_sint64(i64::MIN);

    // Negative int32 sign-extends. Zigzag maps i64::MIN to u64::MAX.
    let mut expected = Vec::new();
    for (tag, digit) in [(8, 0xff), (16, 0x80), (32, 0x80), (48, 0xff)] {
        expected.push(tag);
        expected.extend_from_slice(&[digit; 9]);
        expected.push(1);
    }
    assert_eq!(msg.serialize().unwrap(), expected);
    assert_eq!(TestAllTypesProto3::parse(&expected).unwrap(), msg);
}

#[test]
fn generated_packed_fields_canonicalize_split_runs_for_every_scalar() {
    let mut input = Vec::new();
    let mut expected = Vec::new();
    // Proto2 TestAllTypes fields 75 through 88 include all packable types,
    // including bool and a closed enum. Each receives an empty run, a packed
    // value with low bit set and a separate unpacked zero.
    for field in 75u8..=88 {
        let (wire_type, width) = match field {
            81 | 83 | 85 => (5, 4),
            82 | 84 | 86 => (1, 8),
            _ => (0, 1),
        };
        let tag = |kind| [0x80 | ((field & 15) << 3) | kind, field >> 4];
        input.extend(tag(2));
        input.push(0);
        input.extend(tag(2));
        if width == 1 {
            input.extend([2, 0x81, 0]); // Non-minimal encoding of one.
        } else {
            input.push(width);
            input.push(1);
            input.extend(std::iter::repeat_n(0, usize::from(width - 1)));
        }
        input.extend(tag(wire_type));
        input.extend(std::iter::repeat_n(0, usize::from(width)));

        expected.extend(tag(2));
        expected.extend([width * 2, 1]);
        expected.extend(std::iter::repeat_n(0, usize::from(width * 2 - 1)));
    }
    let message = TestAllTypesProto2::parse(&input).unwrap();
    assert_eq!(message.serialized_len(), expected.len());
    let mut output = Vec::with_capacity(expected.len());
    message.encode(&mut output).unwrap();
    assert_eq!(output, expected);
    assert_eq!(message.serialize().unwrap(), expected);
}

#[test]
fn packed_clear_omits_empty_runs_and_reuses_only_new_values() {
    fn check_empty(message: &TestAllTypesProto3) {
        assert_eq!(message.serialized_len(), 0);
        let mut out = vec![0x55];
        message.encode(&mut out).unwrap();
        assert_eq!(out, [0x55]);
        assert!(message.serialize().unwrap().is_empty());
    }

    // Fields 76 (int64) and 81 (fixed32) may be absent or explicitly empty.
    check_empty(&TestAllTypesProto3::new());
    check_empty(&TestAllTypesProto3::parse(&[0xe2, 4, 0, 0x8a, 5, 0]).unwrap());

    let wire = [0xe2, 4, 1, 9, 0x8a, 5, 4, 42, 0, 0, 0];
    let mut message = TestAllTypesProto3::parse(&wire).unwrap();
    assert_eq!(message.serialize().unwrap(), wire);
    message.packed_int64_mut().clear();
    message.packed_fixed32_mut().clear();
    check_empty(&message);

    message.packed_fixed32_mut().push(7);
    assert_eq!(message.serialize().unwrap(), [0x8a, 5, 4, 7, 0, 0, 0]);
    message.set_packed_fixed32([0_u32; 0]);
    message.packed_int64_mut().push(128);
    assert_eq!(message.serialize().unwrap(), [0xe2, 4, 2, 0x80, 1]);
    message.packed_int64_mut().clear();
    check_empty(&message);
}

#[cfg(panic = "unwind")]
#[test]
fn packed_setter_preserves_the_previous_batch_if_collection_panics() {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let mut message = TestAllTypesProto3::new();
    message.set_packed_int64([9]);
    message.set_packed_fixed32(vec![42, 43]);
    let original = [0xe2, 4, 1, 9, 0x8a, 5, 8, 42, 0, 0, 0, 43, 0, 0, 0];
    assert_eq!(message.serialize().unwrap(), original);

    // A setter must finish collecting before it discards the cached field.
    let interrupted = std::iter::once(7).chain(std::iter::once_with(|| panic!("interrupted")));
    let result = catch_unwind(AssertUnwindSafe(|| message.set_packed_fixed32(interrupted)));
    assert!(result.is_err());
    assert!(message.packed_fixed32().iter().eq([42, 43]));
    assert_eq!(message.serialized_len(), original.len());
    assert_eq!(message.serialize().unwrap(), original);

    message.set_packed_fixed32([7]);
    assert_eq!(
        message.serialize().unwrap(),
        [0xe2, 4, 1, 9, 0x8a, 5, 4, 7, 0, 0, 0]
    );
}

#[test]
fn editing_fixed32_after_clearing_a_sibling_matches_an_absent_field() {
    // Sizing the second message caches the canonical form of an overlong
    // int64. Clearing that field must leave only the edited fixed32 value.
    let wire = [0x8a, 5, 4, 1, 0, 0, 0];
    let mut absent = TestAllTypesProto3::parse(&wire).unwrap();
    let mut retained = absent.clone();
    retained.set_packed_int32([1]);
    retained.packed_int32_mut().clear();
    let mut cleared =
        TestAllTypesProto3::parse(&[0xe2, 4, 2, 0x81, 0, 0x8a, 5, 4, 1, 0, 0, 0]).unwrap();
    assert_eq!(cleared.serialized_len(), wire.len() + 4);
    cleared.packed_int64_mut().clear();

    for value in [u32::MAX, 0, 128] {
        let mut expected = vec![0x8a, 5, 4];
        expected.extend(value.to_le_bytes());
        for message in [&mut absent, &mut retained, &mut cleared] {
            message.packed_fixed32_mut().set(0, value);
            let mut output = Vec::new();
            message.write_to(&mut output);
            assert_eq!(output, expected);
            assert_eq!(message.serialized_len(), expected.len());
            assert_eq!(message.serialize().unwrap(), expected);
        }
    }
}

#[test]
fn packed_fixed32_edits_cross_length_and_sink_boundaries() {
    use bytes::BufMut;

    // Field 81, with the last one-byte and two-byte payload lengths and
    // the first length of each next width. Split inside the edited word.
    for (words, prefix) in [
        (31, &[124][..]),
        (32, &[0x80, 1]),
        (4095, &[0xfc, 0x7f]),
        (4096, &[0x80, 0x80, 1]),
    ] {
        let mut expected = vec![0x8a, 5];
        expected.extend_from_slice(prefix);
        expected.extend((0..words).flat_map(u32::to_le_bytes));
        let mut msg = TestAllTypesProto3::parse(&expected).unwrap();
        assert_eq!(msg.serialize().unwrap(), expected);

        let start = expected.len() - 4;
        for value in [0x0123_4567_u32, 0xfedc_ba98] {
            msg.packed_fixed32_mut().set(words as usize - 1, value);
            expected[start..].copy_from_slice(&value.to_le_bytes());
            let mut out = vec![0x55; expected.len()];
            let (head, tail) = out.split_at_mut(start + 1);
            let mut sink = head.chain_mut(tail);
            // A raw write must also work without a preceding size query.
            msg.write_to(&mut sink);
            assert_eq!(sink.remaining_mut(), 0);
            assert_eq!(out, expected);
            assert_eq!(msg.serialized_len(), expected.len());
            assert_eq!(msg.serialize().unwrap(), expected);
        }
    }
}

#[test]
fn packed_fixed_generated_writes_preserve_bits_through_edits() {
    let mut message = TestAllTypesProto3::new();
    message.set_packed_fixed32([0x1234_5678]);
    message.set_packed_fixed64([0x0102_0304_0506_0708]);
    message.set_packed_sfixed32([i32::MIN]);
    message.set_packed_sfixed64([-2]);
    message.set_packed_float([f32::from_bits(0x7fc0_0001), -0.0]);
    message.set_packed_double([f64::from_bits(0xfff8_0000_0000_0002), -0.0]);

    // Fields 81 through 86. Compare bytes because NaN != NaN and -0.0 == 0.0.
    let mut wire = vec![0x8a, 5, 4, 0x78, 0x56, 0x34, 0x12];
    wire.extend([0x92, 5, 8, 8, 7, 6, 5, 4, 3, 2, 1]);
    wire.extend([0x9a, 5, 4, 0, 0, 0, 0x80]);
    wire.extend([0xa2, 5, 8, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    wire.extend([0xaa, 5, 8, 1, 0, 0xc0, 0x7f, 0, 0, 0, 0x80]);
    wire.extend([
        0xb2, 5, 16, 2, 0, 0, 0, 0, 0, 0xf8, 0xff, 0, 0, 0, 0, 0, 0, 0, 0x80,
    ]);

    for mut current in [message, TestAllTypesProto3::parse(&wire).unwrap()] {
        assert_eq!(current.serialize().unwrap(), wire);
        let original = current.clone();
        current.packed_double_mut().set(1, 0.0f64);
        let mut edited = wire.clone();
        *edited.last_mut().unwrap() = 0;
        let mut out = vec![0x55];
        current.encode(&mut out).unwrap();
        assert_eq!(out[0], 0x55);
        assert_eq!(&out[1..], edited);
        assert_eq!(current.serialized_len(), edited.len());
        assert_eq!(original.serialize().unwrap(), wire);
    }
}

#[test]
fn packed_fixed_custom_codec_controls_its_element_layout() {
    use pbrs::rt::{Packed, PackedCodec, ParseError};

    // A unique fixed-width encoding may differ from the Rust representation.
    enum Inverted {}
    impl PackedCodec for Inverted {
        type Elem = u8;
        const MEMCPY_SAFE: bool = true;
        fn validate(_: &[u8]) -> Result<(), ParseError> {
            Ok(())
        }
        fn decode(buf: &[u8], out: &mut Vec<u8>) -> Result<(), ParseError> {
            out.extend(buf.iter().map(|b| !b));
            Ok(())
        }
        fn encode(values: &[u8], out: &mut Vec<u8>) {
            out.extend(values.iter().map(|b| !b));
        }
    }

    let mut field = Packed::<Inverted>::new();
    field.push(0x12);
    assert_eq!(field.packed_bytes(), Some([0xed].as_slice()));
    field.append_bytes(&[0x34]).unwrap();
    assert!(field.iter().copied().eq([0x12, 0xcb]));
    assert_eq!(field.packed_bytes(), Some([0xed, 0x34].as_slice()));
}

#[test]
fn packed_edits_replace_both_lazy_and_cached_bytes() {
    // A single run of field 76 stores one non-minimal varint followed by 2.
    let input = [0xe2, 4, 3, 0x81, 0, 2];
    for read_first in [false, true] {
        let mut message = TestAllTypesProto3::parse(&input).unwrap();
        if read_first {
            assert_eq!(message.packed_int64().get(0), Some(1));
        }
        assert_eq!(message.serialize().unwrap(), [0xe2, 4, 2, 1, 2]);
        let original = message.clone();
        message.packed_int64_mut().set(0, 128i64);
        assert_eq!(message.serialize().unwrap(), [0xe2, 4, 3, 0x80, 1, 2]);
        message.packed_int64_mut().set(1, 3i64);
        message.packed_int64_mut().set(0, 4i64);
        assert_eq!(message.serialize().unwrap(), [0xe2, 4, 2, 4, 3]);
        assert_eq!(original.serialize().unwrap(), [0xe2, 4, 2, 1, 2]);
    }
}

#[test]
fn packed_varint_edits_change_both_value_and_length_width() {
    // Field 76 has 16,381 one-byte values after the edited first element.
    // Growing that element from two bytes to three grows the prefix too.
    let mut message = TestAllTypesProto3::new();
    message.set_packed_int64(std::iter::repeat_n(1i64, 16_382));
    for width in [2usize, 3, 4, 5, 6, 7, 8, 2] {
        let value = 1i64 << (7 * (width - 1));
        message.packed_int64_mut().set(0, value);
        let mut expected = vec![0xe2, 4];
        if width == 2 {
            expected.extend_from_slice(&[0xff, 0x7f]); // 16,383
        } else {
            expected.extend_from_slice(&[0x80 + (width as u8 - 3), 0x80, 1]);
        }
        expected.extend(std::iter::repeat_n(0x80, width - 1));
        expected.push(1);
        expected.resize(expected.len() + 16_381, 1);

        let mut bytes = vec![0; expected.len()];
        let mut window = bytes.as_mut_slice();
        message.encode(&mut window).unwrap();
        assert!(window.is_empty());
        assert_eq!(bytes, expected, "width {width}");
        assert_eq!(message.serialized_len(), expected.len());
        assert_eq!(message.serialize().unwrap(), bytes);
    }
}

#[test]
fn packed_varint_runs_respect_the_child_message_boundary() {
    // A child field (27) contains two packed runs. The next tag belongs to the parent.
    let mut input = [0xda, 1, 8, 0xe2, 4, 1, 1, 0xe2, 4, 1, 2, 8, 7];
    for mut message in [
        TestAllTypesProto3::parse(&input).unwrap(),
        TestAllTypesProto3::parse_bytes(pbrs::rt::Bytes::copy_from_slice(&input)).unwrap(),
    ] {
        assert_eq!(message.optional_int32(), 7);
        assert!(message.recursive_message().packed_int64().iter().eq([1, 2]));
        // An untouched lazy child can forward its original split payload.
        // A mutable lookup forces the parent to re-encode the child instead.
        assert_eq!(message.recursive_message_mut().packed_int64().len(), 2);
        assert_eq!(
            Serialize::serialize(&message).unwrap(),
            [8, 7, 0xda, 1, 5, 0xe2, 4, 2, 1, 2]
        );
    }

    // The parser must not consume the parent tag as a varint terminator.
    input[10] = 0x80;
    assert!(TestAllTypesProto3::parse(&input).is_err());
    assert!(TestAllTypesProto3::parse_bytes(pbrs::rt::Bytes::copy_from_slice(&input)).is_err());
}

#[test]
fn packed_varints_share_input_with_interleaved_bytes() {
    // Packed int64, bytes, another packed run and an overlong final value.
    let input = [
        0xe2, 4, 1, 1, 0x7a, 3, b'a', b'b', b'c', 0xe2, 4, 1, 2, 0xe2, 4, 2, 0x83, 0,
    ];
    let expected = [0x7a, 3, b'a', b'b', b'c', 0xe2, 4, 3, 1, 2, 3];
    for message in [
        TestAllTypesProto3::parse(&input).unwrap(),
        TestAllTypesProto3::parse_bytes(pbrs::rt::Bytes::copy_from_slice(&input)).unwrap(),
    ] {
        assert_eq!(message.optional_bytes(), b"abc");
        assert!(message.packed_int64().iter().eq([1, 2, 3]));
        assert_eq!(Serialize::serialize(&message).unwrap(), expected);
    }
}

#[test]
fn packed_varints_check_each_tenth_byte_before_the_first_read() {
    // One 120-byte run of field 76. The last bytes of four negative
    // values fall inside a window, at the first overlap and at the end.
    let mut input = vec![0xe2, 4, 120];
    input.resize(123, 0);
    let payload = &mut input[3..];
    payload[7..9].copy_from_slice(&[0x80, 1]);
    for start in [14, 24, 55, 110] {
        payload[start..start + 9].fill(0xff);
        payload[start + 9] = 1;
    }
    let parsed = TestAllTypesProto3::parse(&input).unwrap();
    assert_eq!(
        parsed
            .packed_int64()
            .iter()
            .filter(|&n| n != 0)
            .collect::<Vec<_>>(),
        [128, -1, -1, -1, -1]
    );
    assert_eq!(Serialize::serialize(&parsed).unwrap(), input);

    for offset in [23, 33, 64, 119] {
        input[3 + offset] = 0x80;
        assert!(TestAllTypesProto3::parse(&input).is_err());
        assert!(TestAllTypesProto3::parse_bytes(input.clone().into()).is_err());
        input[3 + offset] = 1;
    }
    // The tag 8 would be a legal ninth byte if the decoder read past the field.
    input.truncate(input.len() - 2);
    input[2] -= 2;
    input.extend_from_slice(&[8, 7]);
    assert!(TestAllTypesProto3::parse(&input).is_err());
    assert!(TestAllTypesProto3::parse_bytes(input.into()).is_err());
}

#[test]
fn packed_wide_int64_runs_read_and_reserialize_in_order() {
    let values = [
        i64::MAX,
        (1 << 35) - 1,
        (1 << 56) - 1,
        (1 << 42) - 1,
        (1 << 49) - 1,
        -1,
        0,
    ];
    let mut message = TestAllTypesProto3::new();
    message.set_packed_int64(values);
    let canonical = Serialize::serialize(&message).unwrap();
    // A second 16-byte run puts a non-minimal five-byte zero in the
    // bulk loop immediately before the set bits of a negative value.
    let mut input = canonical.clone();
    input.extend_from_slice(&[0xe2, 4, 16, 0x80, 0x80, 0x80, 0x80, 0]);
    input.extend_from_slice(&[0xff; 9]);
    input.extend_from_slice(&[1, 127]);
    let parsed = TestAllTypesProto3::parse(&input).unwrap();
    let mut expected = values.to_vec();
    expected.extend_from_slice(&[0, -1, 127]);
    assert_eq!(parsed.packed_int64().iter().collect::<Vec<_>>(), expected);
    message.set_packed_int64(expected);
    assert_eq!(
        Serialize::serialize(&parsed).unwrap(),
        Serialize::serialize(&message).unwrap()
    );
}

#[test]
fn packed_wide_int64_handoff_matches_for_borrowed_and_shared_input() {
    // Seven and nine bytes fill the first window. Two more nines
    // leave a ten-byte -1 in a 15-byte tail or a full 16-byte window.
    for pad in [5, 6] {
        let mut input = vec![0xe2, 4, 44 + pad];
        input.extend_from_slice(&[
            0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 7, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e, 0x8f,
            16,
        ]);
        for _ in 0..2 {
            input.extend_from_slice(&[0xff; 8]);
            input.push(0x7f);
        }
        input.extend_from_slice(&[0xff; 9]);
        input.push(1);
        input.extend(std::iter::repeat_n(1, usize::from(pad)));

        let mut expected = vec![
            30_993_834_623_233,
            1_161_427_776_480_380_040,
            i64::MAX,
            i64::MAX,
            -1,
        ];
        expected.extend(std::iter::repeat_n(1, usize::from(pad)));
        let mut appended = input.clone();
        appended[2] += 1;
        appended.push(42);

        for mut message in [
            TestAllTypesProto3::parse(&input).unwrap(),
            TestAllTypesProto3::parse_bytes(input.clone().into()).unwrap(),
        ] {
            assert!(message.packed_int64().iter().eq(expected.iter().copied()));
            assert_eq!(Serialize::serialize(&message).unwrap(), input);
            message.packed_int64_mut().push(42);
            assert_eq!(Serialize::serialize(&message).unwrap(), appended);
        }
    }
}

#[test]
fn packed_int64_keeps_each_value_when_a_long_field_changes_width() {
    // Leave zero, one or two nine-byte IDs after the last full triple.
    for n in 126..=128 {
        let mut values: Vec<i64> = (0..n)
            .map(|i| 0x0123_4567_89ab_cd00 + i as i64)
            .chain((0..128).map(|i| 0x0008_7654_3200 + i))
            .collect();
        let mut message = TestAllTypesProto3::new();
        for nine_first in [true, false] {
            message.set_packed_int64(values.iter().copied());
            let wire = message.serialize().unwrap();
            // Field 76 with a two-byte length prefix.
            assert_eq!(wire.len(), 4 + 9 * n + 6 * 128);
            let boundary = if nine_first { n } else { 128 };
            let mut edited = values.clone();
            edited[boundary] = -1;
            message.set_packed_int64(edited);
            let expected = message.serialize().unwrap();
            for mut parsed in [
                TestAllTypesProto3::parse(&wire).unwrap(),
                TestAllTypesProto3::parse_bytes(wire.clone().into()).unwrap(),
            ] {
                assert!(parsed.packed_int64().iter().eq(values.iter().copied()));
                parsed.packed_int64_mut().set(boundary, -1);
                assert_eq!(parsed.serialize().unwrap(), expected);
            }
            if nine_first {
                // The following six-byte ID cannot supply a legal tenth byte.
                let mut malformed = wire;
                let end = 4 + 9 * n;
                malformed[end - 1] |= 0x80;
                assert!(TestAllTypesProto3::parse(&malformed).is_err());
                assert!(TestAllTypesProto3::parse_bytes(malformed.clone().into()).is_err());

                // Neither can a tag in the next field complete this value.
                let len = 9 * n - 1;
                malformed.truncate(4 + len);
                malformed[2] = 0x80 | (len & 127) as u8;
                malformed[3] = (len >> 7) as u8;
                malformed.extend_from_slice(&[8, 1]);
                assert!(TestAllTypesProto3::parse(&malformed).is_err());
                assert!(TestAllTypesProto3::parse_bytes(malformed.into()).is_err());
                values.rotate_left(n);
            }
        }
    }
}

#[test]
fn packed_mixed_lists_keep_order_across_the_reservation_boundary() {
    for short in [0, 1, 8, 9, 15] {
        let mut values = vec![7; short];
        values.extend_from_slice(&[-1; 8]);
        for _ in 0..2 {
            let mut message = TestAllTypesProto3::new();
            message.set_packed_int64(values.iter().copied());
            let bytes = Serialize::serialize(&message).unwrap();
            assert_eq!(bytes.len(), 3 + short + 80);
            let mut parsed = TestAllTypesProto3::parse(&bytes).unwrap();
            assert_eq!(parsed.packed_int64().iter().collect::<Vec<_>>(), values);
            parsed.packed_int64_mut().push(99);
            let edited = Serialize::serialize(&parsed).unwrap();
            let reparsed = TestAllTypesProto3::parse(&edited).unwrap();
            let expected = values.iter().copied().chain([99]);
            assert!(reparsed.packed_int64().iter().eq(expected));
            values.reverse();
        }
    }
}

#[test]
fn packed_zigzag_pairs_end_before_at_and_after_the_window() {
    for second in 7..=10 {
        // Field 80. Eight bytes of set payload bits encode -2^55.
        // The next value has only its highest seven-bit group set.
        let mut bytes = vec![0x82, 5, (8 + second + 1) as u8];
        bytes.extend_from_slice(&[0xff; 7]);
        bytes.push(0x7f);
        bytes.extend(std::iter::repeat_n(0x80, second - 1));
        bytes.extend_from_slice(&[1, 1]);

        let parsed = TestAllTypesProto3::parse(&bytes).unwrap();
        assert_eq!(
            parsed.packed_sint64().iter().collect::<Vec<_>>(),
            [-(1_i64 << 55), 1_i64 << (7 * (second - 1) - 1), -1]
        );
        assert_eq!(Serialize::serialize(&parsed).unwrap(), bytes);
    }
}

#[test]
fn packed_eight_byte_values_still_require_a_complete_tail() {
    let mut bytes = vec![0xe2, 4, 16]; // packed_int64, field 76
    for _ in 0..2 {
        bytes.extend_from_slice(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 1]);
    }
    let message = TestAllTypesProto3::parse(&bytes).unwrap();
    assert_eq!(
        message.packed_int64().iter().collect::<Vec<_>>(),
        [1_i64 << 49; 2]
    );
    assert_eq!(Serialize::serialize(&message).unwrap(), bytes);
    bytes[2] = 17;
    bytes.push(0x80);
    assert!(TestAllTypesProto3::parse(&bytes).is_err());
}

#[test]
fn short_packed_varints_end_at_their_own_payload_boundary() {
    // Field 76, packed_int64. A final 2 fits through byte nine.
    for width in 1..=9_u8 {
        let mut bytes = vec![0xe2, 4, width];
        bytes.extend(std::iter::repeat_n(0x80, usize::from(width - 1)));
        bytes.push(2);
        for message in [
            TestAllTypesProto3::parse(&bytes).unwrap(),
            TestAllTypesProto3::parse_bytes(bytes.clone().into()).unwrap(),
        ] {
            assert!(
                message
                    .packed_int64()
                    .iter()
                    .eq([2_i64 << (7 * (width - 1))])
            );
            assert_eq!(Serialize::serialize(&message).unwrap(), bytes);
        }

        // A valid following occurrence cannot finish this integer.
        *bytes.last_mut().unwrap() = 0x80;
        bytes.extend([0xe2, 4, 1, 1]);
        assert!(TestAllTypesProto3::parse(&bytes).is_err());
        assert!(TestAllTypesProto3::parse_bytes(bytes.into()).is_err());
    }

    // A final 2 at byte ten is another integer here. After nine
    // continuations it holds only bits above 64, which are dropped.
    let mut ten = vec![0xe2, 4, 10];
    ten.extend([0x80; 8]);
    ten.extend([1, 2]);
    for message in [
        TestAllTypesProto3::parse(&ten).unwrap(),
        TestAllTypesProto3::parse_bytes(ten.clone().into()).unwrap(),
    ] {
        assert!(message.packed_int64().iter().eq([1_i64 << 56, 2]));
    }
    ten[11] = 0x80;
    for message in [
        TestAllTypesProto3::parse(&ten).unwrap(),
        TestAllTypesProto3::parse_bytes(ten.clone().into()).unwrap(),
    ] {
        assert!(message.packed_int64().iter().eq([0]));
        assert_eq!(Serialize::serialize(&message).unwrap(), [0xe2, 4, 1, 0]);
    }
    ten[12] = 0x80;
    assert!(TestAllTypesProto3::parse(&ten).is_err());
    assert!(TestAllTypesProto3::parse_bytes(ten.into()).is_err());
}

#[test]
fn packed_tenth_byte_is_checked_before_generated_getters_run() {
    // Two ten-byte values on field 76. The first is an overlong zero.
    let mut bytes = vec![0xe2, 4, 20];
    bytes.extend_from_slice(&[0x80; 9]);
    bytes.push(0);
    bytes.extend_from_slice(&[0xff; 9]);
    bytes.push(1);
    let message = TestAllTypesProto3::parse(&bytes).unwrap();
    let mut canonical = vec![0xe2, 4, 11, 0];
    canonical.extend_from_slice(&bytes[13..]);
    assert_eq!(Serialize::serialize(&message).unwrap(), canonical);
    assert_eq!(message.packed_int64().iter().collect::<Vec<_>>(), [0, -1]);
    for tenth in [12, 22] {
        for overlong in [0x80, 0xff] {
            let mut invalid = bytes.clone();
            invalid[tenth] = overlong;
            assert!(TestAllTypesProto3::parse(&invalid).is_err());
        }
    }
}

#[test]
fn packed_uint64_pairs_preserve_values_across_window_boundaries() {
    // Field 78. Fill every seven-bit group with distinct payload bits.
    // A dense suffix catches bits leaking into the second value, and keeps
    // even the shortest pair in the 16-byte bulk decoder.
    fn append(bytes: &mut Vec<u8>, first: u8, width: u8) -> u64 {
        let mut value = 0;
        for i in 0..width {
            let bits = if i == 9 { 1 } else { first + i };
            value |= u64::from(bits) << (7 * i);
            bytes.push(if i + 1 == width { bits } else { bits | 0x80 });
        }
        value
    }

    for a in 5..=9 {
        for b in 1..=10 {
            let mut wire = vec![0xf2, 4, a + b + 10];
            let mut values = [127; 12];
            values[0] = append(&mut wire, 1, a);
            values[1] = append(&mut wire, 33, b);
            wire.extend_from_slice(&[127; 10]);

            for mut msg in [
                TestAllTypesProto3::parse(&wire).unwrap(),
                TestAllTypesProto3::parse_bytes(wire.clone().into()).unwrap(),
            ] {
                assert!(msg.packed_uint64().iter().eq(values), "widths {a}, {b}");
                assert_eq!(msg.serialize().unwrap(), wire);
                let mut edited = wire[..3 + usize::from(a)].to_vec();
                let replacement = if b == 10 { 1 } else { 10 };
                edited[2] = a + replacement + 10;
                msg.packed_uint64_mut()
                    .set(1, append(&mut edited, 49, replacement));
                edited.extend_from_slice(&[127; 10]);
                assert_eq!(msg.serialize().unwrap(), edited);
            }

            if b > 1 {
                // The next field's tag must not terminate a truncated varint.
                wire[2] = a + b - 1;
                wire.truncate(3 + usize::from(wire[2]));
                wire.extend_from_slice(&[8, 1]);
                assert!(TestAllTypesProto3::parse(&wire).is_err());
                assert!(TestAllTypesProto3::parse_bytes(wire.into()).is_err());
            }
        }
    }
}

#[test]
fn packed_uint64_tenth_byte_changes_only_the_top_bit() {
    // Field 78. Each nine-byte prefix has distinct payload groups.
    // Six trailing values keep both ten-byte reads in the bulk loop.
    let mut input = vec![0xf2, 4, 26];
    for tenth in [0, 1] {
        input.extend_from_slice(&[0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0xc9, tenth]);
    }
    input.extend_from_slice(&[1, 2, 3, 4, 5, 6]);

    let low = 0x4910_1c30_5080_c101_u64;
    let expected = [low, low | (1 << 63), 1, 2, 3, 4, 5, 6];
    let mut canonical = input.clone();
    canonical[2] -= 1;
    canonical[11] = 0x49;
    canonical.remove(12); // Only the first value has a redundant tenth group.
    for message in [
        TestAllTypesProto3::parse(&input).unwrap(),
        TestAllTypesProto3::parse_bytes(input.clone().into()).unwrap(),
    ] {
        assert!(message.packed_uint64().iter().eq(expected));
        assert_eq!(Serialize::serialize(&message).unwrap(), canonical);
    }

    let reject = |bytes: Vec<u8>| {
        assert!(TestAllTypesProto3::parse(&bytes).is_err());
        assert!(TestAllTypesProto3::parse_bytes(bytes.into()).is_err());
    };
    for tenth in [12, 22] {
        for invalid in [0x80, 0xff] {
            let mut bytes = input.clone();
            bytes[tenth] = invalid;
            reject(bytes);
        }
        // Shorten the field too, so the error is in the value itself.
        let mut cut = input[..tenth].to_vec();
        cut[2] = (tenth - 3) as u8;
        reject(cut);
    }
}

#[test]
fn packed_mixed_widths_check_tenth_bytes_after_a_full_block() {
    // Move the start of -1 across the next window with a 1..=9 byte ID.
    for width in 1..=9 {
        let mut values = vec![1; 16];
        values.push(1_i64 << (7 * (width - 1)));
        values.push(-1);
        values.extend_from_slice(&[2; 6]);
        let mut message = TestAllTypesProto3::new();
        message.set_packed_int64(values.iter().copied());
        let mut bytes = Serialize::serialize(&message).unwrap();
        let tenth = 3 + 16 + width + 9;
        assert_eq!(&bytes[..3], &[0xe2, 4, (bytes.len() - 3) as u8]);
        assert_eq!(&bytes[tenth - 9..tenth], &[0xff; 9]);
        assert_eq!(bytes[tenth], 1);
        let parsed = TestAllTypesProto3::parse(&bytes).unwrap();
        assert_eq!(parsed.packed_int64().iter().collect::<Vec<_>>(), values);

        for overlong in [0x80, 0xff] {
            bytes[tenth] = overlong;
            assert!(TestAllTypesProto3::parse(&bytes).is_err());
        }
        // The field length is valid, but the last value has no terminator.
        bytes[2] = (tenth - 3) as u8;
        assert!(TestAllTypesProto3::parse(&bytes[..tenth]).is_err());
    }
}

#[test]
fn packed_parse_roundtrip_without_touching_getters() {
    let mut m = pbrs::gencode::TestAllTypesProto3::new();
    for i in 0..8 {
        m.repeated_int32_mut().push(i);
        m.packed_int32_mut().push(i * 3);
    }
    let bytes = Serialize::serialize(&m).unwrap();
    let parsed = pbrs::gencode::TestAllTypesProto3::parse(&bytes).unwrap();
    let again = Serialize::serialize(&parsed).unwrap();
    assert_eq!(bytes, again);
    assert_eq!(
        parsed.repeated_int32().iter().collect::<Vec<_>>(),
        (0..8).collect::<Vec<_>>()
    );
}

#[test]
fn nested_merge_second_empty_does_not_wipe() {
    let mut nested = pbrs::gencode::NestedMessage::new();
    nested.set_a(9);
    let mut m = pbrs::gencode::TestAllTypesProto3::new();
    m.set_optional_nested_message(nested);
    let mut bytes = Serialize::serialize(&m).unwrap();
    // field 18 empty LEN
    bytes.extend_from_slice(&[0x92, 0x01, 0x00]);
    let parsed = pbrs::gencode::TestAllTypesProto3::parse(&bytes).unwrap();
    assert_eq!(parsed.optional_nested_message().a(), 9);
}

#[test]
fn view_reads_string_and_nested_without_owned_child() {
    let mut nested = pbrs::gencode::TestAllTypesProto3::new();
    // NestedMessage lives in the proto3 module; use optional_string + recursive via generated TAT.
    nested.set_optional_string("ada");
    nested.set_optional_int32(7);
    let bytes = Serialize::serialize(&nested).unwrap();
    let parsed = pbrs::gencode::TestAllTypesProto3::parse(&bytes).unwrap();
    let s: &pbrs::ProtoStr = parsed.optional_string();
    assert_eq!(s, "ada");
    let view = parsed.as_view();
    assert_eq!(view.0.optional_int32(), 7);
}

#[test]
fn message_set_item_roundtrip() {
    // type_id 1547769, message bytes for MessageSetCorrectExtension1 { str = "hi" }
    // Extension1 field 25 is string. Encode "hi" as field 25: tag 0xca 0x01, len 2, hi
    let mut inner = Vec::new();
    pbrs::rt::encode_len_field(&mut inner, 25, b"hi");
    let mut item = Vec::new();
    pbrs::rt::encode_tag(&mut item, 1, pbrs::rt::WIRE_SGROUP);
    pbrs::rt::encode_tag(&mut item, 2, pbrs::rt::WIRE_VARINT);
    pbrs::rt::encode_varint(&mut item, 1_547_769);
    pbrs::rt::encode_len_field(&mut item, 3, &inner);
    pbrs::rt::encode_tag(&mut item, 1, pbrs::rt::WIRE_EGROUP);

    let parsed = TestAllTypesProto2::parse(&{
        let mut wrap = Vec::new();
        pbrs::rt::encode_len_field(&mut wrap, 500, &item);
        wrap
    })
    .unwrap();
    assert!(parsed.has_message_set_correct());
    let ms = parsed.message_set_correct();
    let out = Serialize::serialize(&parsed).unwrap();
    let again = TestAllTypesProto2::parse(&out).unwrap();
    assert_eq!(
        Serialize::serialize(&again.message_set_correct()).unwrap(),
        Serialize::serialize(&ms).unwrap()
    );
}

#[test]
fn map_and_repeated_message_adoption() {
    let mut parent = TestAllTypesProto3::new();
    {
        let mut n1 = pbrs::gencode::NestedMessage::new();
        n1.set_a(101);
        parent.repeated_nested_message_mut().push(n1);

        let mut n2 = pbrs::gencode::NestedMessage::new();
        n2.set_a(202);
        parent.repeated_nested_message_mut().push(n2);
    }
    assert_eq!(parent.repeated_nested_message().len(), 2);
    assert_eq!(parent.repeated_nested_message().get(0).unwrap().a(), 101);
    assert_eq!(parent.repeated_nested_message().get(1).unwrap().a(), 202);

    let bytes = Serialize::serialize(&parent).expect("serialize parent");
    let parsed = TestAllTypesProto3::parse(&bytes).expect("parse parent");
    assert_eq!(parsed.repeated_nested_message().len(), 2);
    assert_eq!(parsed.repeated_nested_message().get(0).unwrap().a(), 101);
    assert_eq!(parsed.repeated_nested_message().get(1).unwrap().a(), 202);

    // Map adoption and clean lifetime management
    let mut map_msg = TestAllTypesProto3::new();
    map_msg.map_string_string_mut().insert("alpha", "one");
    map_msg.map_string_string_mut().insert("beta", "two");
    map_msg.map_int32_int32_mut().insert(1, 10);
    map_msg.map_int32_int32_mut().insert(2, 20);

    assert_eq!(map_msg.map_string_string().len(), 2);
    assert_eq!(
        map_msg.map_string_string().get("alpha").unwrap().as_view(),
        "one"
    );
    assert_eq!(
        map_msg.map_string_string().get("beta").unwrap().as_view(),
        "two"
    );
    assert_eq!(map_msg.map_int32_int32().get(1), Some(10));
    assert_eq!(map_msg.map_int32_int32().get(2), Some(20));

    let map_bytes = Serialize::serialize(&map_msg).expect("serialize map");
    let parsed_map = TestAllTypesProto3::parse(&map_bytes).expect("parse map");
    assert_eq!(
        parsed_map
            .map_string_string()
            .get("alpha")
            .unwrap()
            .as_view(),
        "one"
    );
    assert_eq!(parsed_map.map_int32_int32().get(2), Some(20));
}

// Messages of hand-made types in arenas of the caller. The fixed-offset kernel
// has only generated types, and an arena for each message.
#[cfg(not(feature = "fixed-kernel"))]
mod raw_arenas {
    #[test]
    fn raw_message_ptr_survives_arena_growth_and_fusion() {
        struct Example;
        // SAFETY: This test uses the dangling MiniTable only for fields added to MsgData dynamically.
        unsafe impl pbrs::runtime::AssociatedMiniTable for Example {
            fn mini_table() -> pbrs::runtime::MiniTablePtr {
                pbrs::runtime::MiniTablePtr::dangling()
            }
        }

        let source = pbrs::runtime::Arena::new();
        let first = pbrs::runtime::MessagePtr::<Example>::new(&source).expect("first message");
        // SAFETY: The message is owned by source until fusion and by destination afterward.
        unsafe { first.set_base_field_i32_at_index(0, 42) };
        for _ in 0..128 {
            assert!(pbrs::runtime::MessagePtr::<Example>::new(&source).is_some());
        }

        let destination = pbrs::runtime::Arena::new();
        // SAFETY: destination owns the transferred pointers for all subsequent uses.
        unsafe { destination.fuse(&source) };
        drop(source);
        for _ in 0..128 {
            assert!(pbrs::runtime::MessagePtr::<Example>::new(&destination).is_some());
        }
        // SAFETY: Arena ownership has moved, but the boxed MsgData and its raw pointer stay live.
        unsafe { assert_eq!(first.get_i32_at_index(0, 0), 42) };
    }

    struct ArenaTestMessage;

    // SAFETY: these tests use empty messages or dynamically allocated scalar slots.
    unsafe impl pbrs::runtime::AssociatedMiniTable for ArenaTestMessage {
        fn mini_table() -> pbrs::runtime::MiniTablePtr {
            pbrs::runtime::MiniTablePtr::dangling()
        }
    }

    #[test]
    fn populated_arena_fusions_keep_message_pointers_and_allow_donor_reuse() {
        use pbrs::runtime::{Arena, MessagePtr};

        let source = Arena::new();
        let destination = Arena::new();
        let final_owner = Arena::new();
        let allocate = |arena: &Arena, value: i32| {
            let ptr = MessagePtr::<ArenaTestMessage>::new(arena).unwrap();
            // SAFETY: the caller keeps the owner alive during initialization.
            unsafe { ptr.set_base_field_i32_at_index(0, value) };
            ptr
        };
        let source_first = allocate(&source, 11);
        let source_next = allocate(&source, 22);
        let destination_first = allocate(&destination, 33);
        let final_first = allocate(&final_owner, 44);

        // SAFETY: destination owns the transferred pointers for all subsequent uses.
        unsafe { destination.fuse(&source) };
        let reused = allocate(&source, 55);
        // SAFETY: source owns the new message and destination owns its predecessors.
        unsafe {
            assert_eq!(reused.get_i32_at_index(0, 0), 55);
            source_first.set_base_field_i32_at_index(0, 12);
        }
        drop(source);
        // SAFETY: final_owner owns the transferred pointers for all subsequent uses.
        unsafe { final_owner.fuse(&destination) };
        drop(destination);
        // SAFETY: all four messages are owned by final_owner until it drops.
        unsafe {
            for (ptr, value) in [
                (source_first, 12),
                (source_next, 22),
                (destination_first, 33),
                (final_first, 44),
            ] {
                assert_eq!(ptr.get_i32_at_index(0, 0), value);
            }
        }
    }

    #[test]
    fn fused_arena_drops_many_messages_on_a_small_stack() {
        use pbrs::runtime::{Arena, MessagePtr};
        // A short chain exercises the same ownership transfers in the interpreter.
        let count = if cfg!(miri) { 16 } else { 32_768 };
        std::thread::Builder::new()
            .stack_size(64 * 1024)
            .spawn(move || {
                let destination = Arena::new();
                let donor = Arena::new();
                for arena in [&destination, &donor] {
                    for _ in 0..count {
                        assert!(MessagePtr::<ArenaTestMessage>::new(arena).is_some());
                    }
                }
                // SAFETY: destination owns the transferred pointers for all subsequent uses.
                unsafe { destination.fuse(&donor) };
                drop(donor);
                drop(destination);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn raw_message_strings_survive_slot_and_owner_growth() {
        struct Example;
        // SAFETY: The dynamically added fields are owned by the test's arena.
        unsafe impl pbrs::runtime::AssociatedMiniTable for Example {
            fn mini_table() -> pbrs::runtime::MiniTablePtr {
                pbrs::runtime::MiniTablePtr::dangling()
            }
        }

        let arena = pbrs::runtime::Arena::new();
        let ptr = pbrs::runtime::MessagePtr::<Example>::new(&arena).expect("message");
        // SAFETY: The arena owns the message while each field is inserted and read.
        unsafe {
            ptr.set_base_field_string_at_index(0, pbrs::runtime::StringView::from(b"alpha"));
            for index in 1..128_u32 {
                let bytes = index.to_le_bytes();
                ptr.set_base_field_string_at_index(index, pbrs::runtime::StringView::from(&bytes));
            }
            let first = ptr.get_string_at_index(0, pbrs::runtime::StringView::empty());
            assert_eq!(first.as_ref(), b"alpha");
        }
    }

    #[test]
    fn inner_proto_string_raw_parts_are_reclaimed_with_arena() {
        let (view, arena) =
            pbrs::runtime::InnerProtoString::from(b"alpha".as_slice()).into_raw_parts();
        // SAFETY: the returned Arena owns the StringView's backing bytes until it is dropped.
        unsafe { assert_eq!(view.as_ref(), b"alpha") };
        drop(arena);
    }

    #[test]
    fn child_arena_joins_its_parent() {
        struct ChildMsg;
        // SAFETY: Stand-in MiniTable implementation for runtime qualification test.
        unsafe impl pbrs::runtime::AssociatedMiniTable for ChildMsg {
            fn mini_table() -> pbrs::runtime::MiniTablePtr {
                pbrs::runtime::MiniTablePtr::dangling()
            }
        }

        struct ParentMsg;
        // SAFETY: Stand-in MiniTable implementation for runtime qualification test.
        unsafe impl pbrs::runtime::AssociatedMiniTable for ParentMsg {
            fn mini_table() -> pbrs::runtime::MiniTablePtr {
                pbrs::runtime::MiniTablePtr::dangling()
            }
        }

        let child_arena = pbrs::runtime::Arena::new();
        let child_ptr =
            pbrs::runtime::MessagePtr::<ChildMsg>::new(&child_arena).expect("alloc child");
        // SAFETY: child_ptr points to valid allocated MsgData in child_arena.
        unsafe {
            child_ptr.set_base_field_i32_at_index(0, 42);
            child_ptr.set_base_field_string_at_index(
                1,
                pbrs::runtime::StringView::from(b"adopted child string"),
            );
        }

        let parent_arena = pbrs::runtime::Arena::new();
        let parent_ptr =
            pbrs::runtime::MessagePtr::<ParentMsg>::new(&parent_arena).expect("alloc parent");

        // SAFETY: allocating repeated array and map slots in parent_arena.
        unsafe {
            let arr = parent_ptr
                .get_or_create_mutable_array_at_index(5, &parent_arena)
                .expect("alloc array");
            assert!(!arr.is_null());

            let map = parent_ptr
                .get_or_create_mutable_map_at_index(6, &parent_arena)
                .expect("alloc map");
            assert!(!map.is_null());

            parent_ptr.set_base_field_message_at_index(7, child_ptr);
        }

        // Fuse child arena into parent arena.
        // SAFETY: parent_arena owns the transferred pointers for all subsequent uses.
        unsafe { parent_arena.fuse(&child_arena) };

        // Drop child_arena; parent_arena now holds ownership of child_ptr's allocation.
        drop(child_arena);

        // SAFETY: Verify child message fields remain valid after child_arena dropped (no use-after-free).
        unsafe {
            let retrieved = parent_ptr
                .get_message_at_index::<ChildMsg>(7)
                .expect("child message");
            assert_eq!(retrieved.get_i32_at_index(0, 0), 42);
            let s = retrieved.get_string_at_index(1, pbrs::runtime::StringView::empty());
            assert_eq!(s.as_ref(), b"adopted child string");
        }
    }
}

#[test]
fn alignment_and_endianness_safety() {
    // 1. Verify little-endian wire integer roundtrip across fixed integer types
    let u32_val: u32 = 0x1234_5678;
    assert_eq!(u32_val.to_le_bytes(), [0x78, 0x56, 0x34, 0x12]);
    assert_eq!(u32::from_le_bytes([0x78, 0x56, 0x34, 0x12]), u32_val);

    let u64_val: u64 = 0x0123_4567_89ab_cdef;
    assert_eq!(
        u64_val.to_le_bytes(),
        [0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]
    );
    assert_eq!(
        u64::from_le_bytes([0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]),
        u64_val
    );

    let i32_val: i32 = -12345;
    assert_eq!(i32::from_le_bytes(i32_val.to_le_bytes()), i32_val);

    let i64_val: i64 = -9876543210;
    assert_eq!(i64::from_le_bytes(i64_val.to_le_bytes()), i64_val);

    // 2. Unaligned buffer reads: ensure fixed readers handle odd byte offsets safely
    for pad in 1..=3 {
        let mut buf = vec![0xEE; pad];
        buf.extend_from_slice(&u32_val.to_le_bytes());
        let mut pos = pad;
        let read = pbrs::rt::read_fixed32(&buf, &mut pos).expect("read unaligned fixed32");
        assert_eq!(read, u32_val);
        assert_eq!(pos, pad + 4);

        let mut buf64 = vec![0xEE; pad];
        buf64.extend_from_slice(&u64_val.to_le_bytes());
        let mut pos64 = pad;
        let read64 = pbrs::rt::read_fixed64(&buf64, &mut pos64).expect("read unaligned fixed64");
        assert_eq!(read64, u64_val);
        assert_eq!(pos64, pad + 8);
    }

    // 3. Multi-byte scalar bitcasts: IEEE-754 floats
    let f32_cases: &[f32] = &[
        0.0f32,
        -0.0f32,
        1.0f32,
        -1.0f32,
        std::f32::consts::PI,
        1e-30f32,
        1e30f32,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for &val in f32_cases {
        let bits = val.to_bits();
        let le_bytes = bits.to_le_bytes();
        let decoded = f32::from_bits(u32::from_le_bytes(le_bytes));
        assert_eq!(val.to_bits(), decoded.to_bits());
    }

    // NaN bitcast roundtrip
    let nan32 = f32::NAN;
    let decoded_nan = f32::from_bits(u32::from_le_bytes(nan32.to_bits().to_le_bytes()));
    assert!(decoded_nan.is_nan());

    let f64_cases: &[f64] = &[
        0.0f64,
        -0.0f64,
        1.0f64,
        -1.0f64,
        std::f64::consts::PI,
        1e-250f64,
        1e250f64,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for &val in f64_cases {
        let bits = val.to_bits();
        let le_bytes = bits.to_le_bytes();
        let decoded = f64::from_bits(u64::from_le_bytes(le_bytes));
        assert_eq!(val.to_bits(), decoded.to_bits());
    }
    let nan64 = f64::NAN;
    let decoded_nan64 = f64::from_bits(u64::from_le_bytes(nan64.to_bits().to_le_bytes()));
    assert!(decoded_nan64.is_nan());

    // 4. Packed fixed-width scalar unaligned append & decode
    let mut packed_fx32 = pbrs::rt::PackedFx32::new();
    let mut unaligned_bytes = vec![0x77]; // 1-byte unaligned prefix
    unaligned_bytes.extend_from_slice(&100u32.to_le_bytes());
    unaligned_bytes.extend_from_slice(&200u32.to_le_bytes());
    unaligned_bytes.extend_from_slice(&300u32.to_le_bytes());
    packed_fx32
        .append_bytes(&unaligned_bytes[1..])
        .expect("append unaligned fixed");
    assert_eq!(packed_fx32.as_view().len(), 3);
    assert_eq!(packed_fx32.as_view().get(0).unwrap(), 100);
    assert_eq!(packed_fx32.as_view().get(1).unwrap(), 200);
    assert_eq!(packed_fx32.as_view().get(2).unwrap(), 300);

    // Mutate and check encode reproduces little-endian bytes
    packed_fx32.push(400);
    let encoded = packed_fx32.packed_bytes().expect("packed bytes");
    assert_eq!(encoded.len(), 16);
    let mut expected = Vec::new();
    for v in [100u32, 200, 300, 400] {
        expected.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(encoded, expected.as_slice());

    // 5. ZigZag bitcasts roundtrip for negative, positive, and extremal values
    for val in [
        i32::MIN,
        i32::MIN + 1,
        -12345,
        -2,
        -1,
        0,
        1,
        2,
        12345,
        i32::MAX - 1,
        i32::MAX,
    ] {
        let enc = pbrs::rt::encode_zigzag32(val);
        let dec = pbrs::rt::decode_zigzag32(enc);
        assert_eq!(val, dec, "zigzag32 failed for {val}");
    }
    assert_eq!(pbrs::rt::encode_zigzag32(0), 0);
    assert_eq!(pbrs::rt::encode_zigzag32(-1), 1);
    assert_eq!(pbrs::rt::encode_zigzag32(1), 2);
    assert_eq!(pbrs::rt::encode_zigzag32(-2), 3);

    for val in [
        i64::MIN,
        i64::MIN + 1,
        -9876543210,
        -2,
        -1,
        0,
        1,
        2,
        9876543210,
        i64::MAX - 1,
        i64::MAX,
    ] {
        let enc = pbrs::rt::encode_zigzag64(val);
        let dec = pbrs::rt::decode_zigzag64(enc);
        assert_eq!(val, dec, "zigzag64 failed for {val}");
    }
    assert_eq!(pbrs::rt::encode_zigzag64(0), 0);
    assert_eq!(pbrs::rt::encode_zigzag64(-1), 1);
    assert_eq!(pbrs::rt::encode_zigzag64(1), 2);
    assert_eq!(pbrs::rt::encode_zigzag64(-2), 3);
}

#[test]
fn invalidation_safety_cached_size_and_dirty_tracking() {
    // 1. CachedSize atomic dirtying contract
    let cs = pbrs::rt::CachedSize::default();
    assert_eq!(cs.get(), Some(0)); // 0 is initial clean size
    cs.dirty();
    assert_eq!(cs.get(), None); // None indicates dirty
    cs.set(42);
    assert_eq!(cs.get(), Some(42));
    let cs_clone = cs.clone();
    assert_eq!(cs_clone.get(), Some(42));
    // CachedSize is intentionally ignored in PartialEq
    assert_eq!(cs, pbrs::rt::CachedSize::default());

    // 2. Invalidation upon field mutations in generated message
    let mut msg = TestAllTypesProto3::new();
    let initial_len = msg.serialized_len();
    assert_eq!(initial_len, 0);

    // Mutate scalar field: invalidates size, increases length
    msg.set_optional_int32(100);
    let len_after_scalar = msg.serialized_len();
    assert!(len_after_scalar > initial_len);
    let bytes1 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes1.len(), len_after_scalar);

    // Mutate repeated field: invalidates size
    msg.repeated_int32_mut().push(555);
    let len_after_repeated = msg.serialized_len();
    assert!(len_after_repeated > len_after_scalar);
    let bytes2 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes2.len(), len_after_repeated);

    // Mutate string field: invalidates size
    msg.set_optional_string("cache invalidation string test");
    let len_after_string = msg.serialized_len();
    assert!(len_after_string > len_after_repeated);
    let bytes3 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes3.len(), len_after_string);

    // Mutate map field: invalidates size
    msg.map_int32_int32_mut().insert(1, 999);
    let len_after_map = msg.serialized_len();
    assert!(len_after_map > len_after_string);
    let bytes4 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes4.len(), len_after_map);

    // Mutate nested message: invalidates size
    let mut nested = pbrs::gencode::NestedMessage::new();
    nested.set_a(888);
    msg.set_optional_nested_message(nested);
    let len_after_nested = msg.serialized_len();
    assert!(len_after_nested > len_after_map);
    let bytes5 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes5.len(), len_after_nested);

    // Clear nested message field: invalidates size and reduces serialized length
    msg.clear_optional_nested_message();
    let len_after_clear = msg.serialized_len();
    assert!(len_after_clear < len_after_nested);
    let bytes6 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes6.len(), len_after_clear);

    // Setting scalar to proto3 default (0) invalidates size and omits from wire
    msg.set_optional_int32(0);
    let len_after_zero = msg.serialized_len();
    assert!(len_after_zero < len_after_clear);
    let bytes7 = Serialize::serialize(&msg).expect("serialize");
    assert_eq!(bytes7.len(), len_after_zero);

    // Proto2 explicit field clearing
    let mut p2 = TestAllTypesProto2::new();
    p2.set_optional_int32(42);
    let p2_len = p2.serialized_len();
    assert!(p2_len > 0);
    p2.clear_optional_int32();
    assert_eq!(p2.serialized_len(), 0);

    // 3. Packed collection cache invalidation on mutation
    let mut packed = pbrs::rt::PackedFx32::new();
    let wire_bytes = 42u32.to_le_bytes();
    packed
        .append_wire(pbrs::rt::Wire::from_slice(&wire_bytes))
        .expect("append wire");
    assert_eq!(packed.packed_bytes(), Some(wire_bytes.as_slice()));
    // Push mutates internal state, forcing OnceLock encoded bytes to be dropped
    packed.push(84);
    assert_eq!(packed.as_view().len(), 2);
    let new_packed = packed.packed_bytes().expect("new packed bytes");
    assert_eq!(new_packed.len(), 8);
    let mut expected_bytes = Vec::new();
    expected_bytes.extend_from_slice(&42u32.to_le_bytes());
    expected_bytes.extend_from_slice(&84u32.to_le_bytes());
    assert_eq!(new_packed, expected_bytes.as_slice());

    // 4. Nested message mutation through get_or_insert invalidates wire cache
    let mut lazy_msg_holder = TestAllTypesProto3::new();
    let mut sub_msg = pbrs::gencode::NestedMessage::new();
    sub_msg.set_a(12);
    lazy_msg_holder.set_optional_nested_message(sub_msg);
    let initial_bytes = Serialize::serialize(&lazy_msg_holder).expect("serialize");

    let mut roundtrip = TestAllTypesProto3::parse(&initial_bytes).expect("parse");
    // Mutate nested message in-place
    roundtrip.optional_nested_message_mut().set_a(99);
    let re_serialized = Serialize::serialize(&roundtrip).expect("re-serialize");
    assert_ne!(initial_bytes, re_serialized);
    let roundtrip2 = TestAllTypesProto3::parse(&re_serialized).expect("parse2");
    assert_eq!(roundtrip2.optional_nested_message().a(), 99);
}

#[test]
fn parse_bytes_matches_parse() {
    // PK-09: the shared-backing entry point decodes identically to parse,
    // for empty, small and large bytes payloads.
    for len in [0usize, 7, 1024, 1 << 20] {
        let mut a = Any::new();
        a.set_type_url("type.googleapis.com/x.B");
        a.set_value(vec![0xABu8; len]);
        let wire = Serialize::serialize(&a).unwrap();
        let shared =
            Any::parse_bytes(pbrs::rt::Bytes::copy_from_slice(&wire)).expect("parse_bytes");
        let plain = Any::parse(&wire).expect("parse");
        assert_eq!(shared.type_url(), plain.type_url());
        assert_eq!(shared.value(), plain.value());
        assert_eq!(Serialize::serialize(&shared).unwrap(), wire);
    }
}

#[test]
fn one_byte_values_release_the_frame_and_survive_clone_and_edit() {
    use std::sync::Arc;

    let mut original = TestAllTypesProto3::new();
    original.set_optional_bytes(vec![0]);
    original.repeated_bytes_mut().push(vec![0xff]);
    original.map_string_bytes_mut().insert("key", vec![0x80]);
    let frame: Arc<[u8]> = original.serialize().unwrap().into();
    let owner = Arc::downgrade(&frame);
    let parsed = TestAllTypesProto3::parse_bytes(pbrs::rt::Bytes::from_owner(frame)).unwrap();
    assert!(owner.upgrade().is_none());
    assert_eq!(parsed.optional_bytes(), &[0]);
    assert_eq!(parsed.repeated_bytes().get(0).unwrap(), &[0xff]);
    assert_eq!(parsed.map_string_bytes().get("key").unwrap(), &[0x80]);

    let mut edited = parsed.clone();
    edited.set_optional_bytes(vec![1]);
    edited.repeated_bytes_mut().set(0, vec![2]);
    edited.map_string_bytes_mut().insert("key", vec![3]);
    assert_eq!(parsed.serialize().unwrap(), original.serialize().unwrap());
    drop(parsed);
    let round_trip = TestAllTypesProto3::parse(&edited.serialize().unwrap()).unwrap();
    assert_eq!(round_trip.optional_bytes(), &[1]);
    assert_eq!(round_trip.repeated_bytes().get(0).unwrap(), &[2]);
    assert_eq!(round_trip.map_string_bytes().get("key").unwrap(), &[3]);
}

#[test]
fn small_bytes_field_does_not_pin_shared_frame() {
    // PK-09 accept: below LazyBytes::SHARE_THRESHOLD a parsed field copies
    // into owned storage; at/above it windows the shared frame. Pointer
    // ranges make this exact: a copied field cannot overlap the live frame
    // allocation, while a shared field must lie inside it.
    const {
        assert!(100 < pbrs::rt::LazyBytes::SHARE_THRESHOLD);
    }
    let mut m = TestAllTypesProto3::new();
    m.set_optional_bytes(vec![0x11u8; 100]);
    m.repeated_bytes_mut().push(vec![0x22u8; 1 << 20]);
    let wire = Serialize::serialize(&m).unwrap();
    let frame = pbrs::rt::Bytes::copy_from_slice(&wire);
    let start = frame.as_ptr() as usize;
    let end = start + frame.len();
    let parsed = TestAllTypesProto3::parse_bytes(frame).expect("parse_bytes");

    let small = parsed.optional_bytes();
    assert_eq!(small, vec![0x11u8; 100]);
    let sp = small.as_ptr() as usize;
    assert!(
        sp < start || sp + small.len() <= start || sp >= end,
        "small field pins the 1 MiB frame"
    );

    let big = parsed.repeated_bytes().get(0).expect("one element");
    assert_eq!(big.len(), 1 << 20);
    let bp = big.as_ptr() as usize;
    assert!(
        bp >= start && bp + big.len() <= end,
        "large field is not shared with the frame"
    );
}

#[test]
fn bytes_setter_shares_without_copy() {
    // PK-09: ProtoBytes is Bytes-backed, so a Bytes setter shares the
    // caller's buffer (pointer-identical), while &[u8]/Vec keep working.
    let buf = pbrs::rt::Bytes::from(vec![0xCCu8; 4096]);
    let mut a = Any::new();
    a.set_value(buf.clone());
    assert_eq!(a.value().len(), 4096);
    assert_eq!(a.value().as_ptr(), buf.as_ptr());

    a.set_value(vec![0xDDu8; 16]);
    assert_eq!(a.value(), vec![0xDDu8; 16]);
    a.set_value([0xEEu8; 8].as_slice());
    assert_eq!(a.value(), vec![0xEEu8; 8]);

    let mut m = TestAllTypesProto3::new();
    m.repeated_bytes_mut().push(buf.clone());
    let got = m.repeated_bytes().get(0).expect("one element");
    assert_eq!(got.as_ptr(), buf.as_ptr());

    let p = pbrs::ProtoBytes::from(buf.clone());
    assert_eq!(p.as_shared().as_ptr(), buf.as_ptr());
    assert_eq!(p.into_vec(), vec![0xCCu8; 4096]);
}

#[test]
fn repeated_scalar_copy_preserves_wire_bits_and_replaces_cached_values() {
    let mut src = TestAllTypesProto3::new();
    src.repeated_int32_mut().extend([i32::MIN, 0, i32::MAX]);
    src.repeated_int64_mut().extend([-1, i64::MIN, i64::MAX]);
    src.repeated_uint32_mut().extend([0, 1, u32::MAX]);
    src.repeated_uint64_mut().extend([u64::MAX, 0, 128]);
    src.repeated_bool_mut().extend([true, false, true]);
    src.repeated_float_mut()
        .extend([-0.0, f32::from_bits(0x7fc0_0042), 0.0]);
    src.repeated_double_mut()
        .extend([f64::from_bits(0x7ff8_0000_0000_0042), -0.0]);
    let wire = src.serialize().unwrap();
    let parsed = TestAllTypesProto3::parse(&wire).unwrap();

    let mut dest = TestAllTypesProto3::new();
    dest.repeated_int64_mut().extend([1, 2, 3, 4]);
    dest.repeated_double_mut().extend([1.0, 2.0, 3.0]);
    assert_ne!(dest.serialize().unwrap(), wire);
    dest.repeated_int32_mut().copy_from(parsed.repeated_int32());
    dest.repeated_int64_mut().copy_from(parsed.repeated_int64());
    dest.repeated_uint32_mut()
        .copy_from(parsed.repeated_uint32());
    dest.repeated_uint64_mut()
        .copy_from(parsed.repeated_uint64());
    dest.repeated_bool_mut().copy_from(parsed.repeated_bool());
    dest.repeated_float_mut().copy_from(parsed.repeated_float());
    dest.repeated_double_mut()
        .copy_from(parsed.repeated_double());
    // Byte equality catches lost NaN payloads, signed zeros and stale packed data.
    assert_eq!(dest.serialize().unwrap(), wire);
}

#[test]
fn repeated_bytes_copy_from_owns_parsed_payloads() {
    let mut source = TestAllTypesProto3::new();
    source.repeated_bytes_mut().push(vec![0xff, 0, 42]);
    source.repeated_bytes_mut().push(Vec::<u8>::new());
    source.repeated_bytes_mut().push(vec![0xa5; 4096]);
    let wire = source.serialize().unwrap();
    let mut dest = TestAllTypesProto3::new();
    dest.repeated_bytes_mut().push(vec![7]);
    {
        let parsed =
            TestAllTypesProto3::parse_bytes(pbrs::rt::Bytes::copy_from_slice(&wire)).unwrap();
        dest.repeated_bytes_mut().copy_from(parsed.repeated_bytes());
        let last = parsed.repeated_bytes().get(2).unwrap();
        let copied = dest.repeated_bytes().get(2).unwrap();
        assert_eq!(copied, last);
        assert_ne!(copied.as_ptr(), last.as_ptr());
    }
    assert_eq!(dest.serialize().unwrap(), wire);
    dest.repeated_bytes_mut()
        .copy_from(TestAllTypesProto3::new().repeated_bytes());
    assert!(dest.repeated_bytes().is_empty());
}

#[test]
fn bytes_collection_setters_take_vec_payload_without_copy() {
    for len in [1, 16, 4096] {
        for capacity in [len, len * 2] {
            let mut repeated = Vec::with_capacity(capacity);
            repeated.resize(len, 0x3d);
            let repeated_ptr = repeated.as_ptr();
            let mut map_value = Vec::with_capacity(capacity);
            map_value.resize(len, 0xe7);
            let map_ptr = map_value.as_ptr();

            let mut message = TestAllTypesProto3::new();
            message.repeated_bytes_mut().push(repeated);
            message.map_string_bytes_mut().insert("payload", map_value);
            assert_eq!(
                message.repeated_bytes().get(0).unwrap().as_ptr(),
                repeated_ptr
            );
            assert_eq!(
                message.map_string_bytes().get("payload").unwrap().as_ptr(),
                map_ptr
            );

            let cloned = message.clone();
            drop(message);
            assert_eq!(
                cloned.repeated_bytes().get(0).unwrap().as_ptr(),
                repeated_ptr
            );
            assert_eq!(
                cloned.map_string_bytes().get("payload").unwrap().as_ptr(),
                map_ptr
            );
            let wire = Serialize::serialize(&cloned).unwrap();
            let parsed = TestAllTypesProto3::parse(&wire).unwrap();
            assert_eq!(parsed.repeated_bytes().get(0).unwrap(), vec![0x3d; len]);
            assert_eq!(
                parsed.map_string_bytes().get("payload").unwrap(),
                vec![0xe7; len]
            );
        }
    }
}

#[test]
fn string_setters_reuse_exact_allocations_and_release_spare_capacity() {
    use pbrs::gencode::StringValue;
    use std::borrow::Cow;

    let mut message = StringValue::new();
    let inline = if cfg!(target_pointer_width = "64") {
        30
    } else {
        26
    };
    for len in [0, 26, 27, 30, 31, 4096] {
        let expected = "x".repeat(len);
        let owned = String::from(Box::<str>::from(expected.as_str()));
        assert_eq!(owned.capacity(), len);
        let ptr = owned.as_ptr();
        message.set_value(Cow::<str>::Owned(owned));
        assert_eq!(message.value(), expected.as_str());
        if len > inline {
            assert_eq!(message.value().as_bytes().as_ptr(), ptr);
        }

        let boxed = Box::<str>::from(expected.as_str());
        let ptr = boxed.as_ptr();
        message.set_value(boxed);
        if len > inline {
            assert_eq!(message.value().as_bytes().as_ptr(), ptr);
        }
        let wire = message.serialize().unwrap();
        assert_eq!(
            StringValue::parse(&wire).unwrap().value(),
            expected.as_str()
        );
    }

    let expected = "é".repeat(24);
    let mut spare = String::with_capacity(64 * 1024);
    spare.push_str(&expected);
    let ptr = spare.as_ptr();
    message.set_value(Cow::<str>::Owned(spare));
    assert_ne!(message.value().as_bytes().as_ptr(), ptr);
    assert_eq!(message.value(), expected.as_str());

    message.set_value(Cow::Borrowed(expected.as_str()));
    assert_ne!(message.value().as_bytes().as_ptr(), expected.as_ptr());
    assert_eq!(message.value(), expected.as_str());
}

#[test]
fn bytes_setters_take_owned_cow_and_box_payload_without_copy() {
    for len in [1, 16, 4096] {
        for capacity in [len, len * 2] {
            let mut payload = Vec::with_capacity(capacity);
            payload.resize(len, 0xab);
            let ptr = payload.as_ptr();
            let mut message = Any::new();
            message.set_value(std::borrow::Cow::<'_, [u8]>::Owned(payload));
            assert_eq!(message.value().as_ptr(), ptr);
            let cloned = message.clone();
            drop(message);
            assert_eq!(cloned.value().as_ptr(), ptr);
            let parsed = Any::parse(&Serialize::serialize(&cloned).unwrap()).unwrap();
            assert_eq!(parsed.value(), vec![0xab; len]);
        }

        let payload = vec![0xcd; len].into_boxed_slice();
        let ptr = payload.as_ptr();
        let mut message = Any::new();
        message.set_value(payload);
        assert_eq!(message.value().as_ptr(), ptr);
        let cloned = message.clone();
        drop(message);
        assert_eq!(cloned.value().as_ptr(), ptr);
        let parsed = Any::parse(&Serialize::serialize(&cloned).unwrap()).unwrap();
        assert_eq!(parsed.value(), vec![0xcd; len]);
    }

    let mut message = Any::new();
    message.set_value(std::borrow::Cow::<'_, [u8]>::Owned(Vec::with_capacity(
        4096,
    )));
    assert!(message.value().is_empty());
    message.set_value(Vec::new().into_boxed_slice());
    assert!(message.value().is_empty());
    assert!(Serialize::serialize(&message).unwrap().is_empty());
}

#[test]
fn bytes_setter_copies_borrowed_cow_before_source_changes() {
    let mut payload = vec![0x5a; 4096];
    let mut message = Any::new();
    message.set_value(std::borrow::Cow::Borrowed(payload.as_slice()));
    assert_ne!(message.value().as_ptr(), payload.as_ptr());
    payload.fill(0);
    assert_eq!(message.value(), vec![0x5a; 4096]);
    assert_eq!(
        Any::parse(&Serialize::serialize(&message).unwrap())
            .unwrap()
            .value(),
        message.value()
    );
}

// PK-17: hybrid map representation. Below the size boundary reads scan the
// append/last-wins store; above it they use a sorted index. Duplicate-key
// semantics, iteration order and encode order must be identical on both sides.
fn pk17_oracle_i32(wire: &[(i32, i32)]) -> (usize, Vec<(i32, i32)>) {
    use std::collections::HashMap;
    let mut last: HashMap<i32, i32> = HashMap::new();
    for (k, v) in wire {
        last.insert(*k, *v);
    }
    let mut order = Vec::new();
    for (i, (k, _)) in wire.iter().enumerate() {
        if wire[i + 1..].iter().all(|(k2, _)| k2 != k) {
            order.push((*k, last[k]));
        }
    }
    (last.len(), order)
}

fn pk17_encode_entry_i32(out: &mut Vec<u8>, key: i32, val: i32) {
    fn varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push((v as u8) | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }
    // TestAllTypesProto3.map_int32_int32 is field 56, LEN; entry key = 1, value = 2.
    // Entry tags use wire type 0 (varint): field << 3.
    let mut entry = Vec::new();
    varint(&mut entry, 1 << 3);
    varint(&mut entry, key as u64);
    varint(&mut entry, 2 << 3);
    varint(&mut entry, val as u64);
    varint(out, (56 << 3) | 2);
    varint(out, entry.len() as u64);
    out.extend_from_slice(&entry);
}

#[test]
fn hybrid_map_generated_wire_order_dups_and_reserialize() {
    for n in [3usize, 8, 15, 16, 17, 24, 64] {
        // Overlapping key ranges force duplicates on the wire.
        let wire: Vec<(i32, i32)> = (0..n as i32)
            .map(|i| ((i * 5 + 1) % ((n / 2 + 1) as i32).max(1), i * 3))
            .collect();
        let mut bytes = Vec::new();
        for (k, v) in &wire {
            pk17_encode_entry_i32(&mut bytes, *k, *v);
        }
        let m = TestAllTypesProto3::parse(&bytes).expect("parse map wire");
        let (unique, order) = pk17_oracle_i32(&wire);
        let view = m.map_int32_int32();
        assert_eq!(view.len(), unique, "len (n={n})");
        for (k, v) in &order {
            assert_eq!(view.get(*k), Some(*v), "get {k} (n={n})");
        }
        assert_eq!(view.get(i32::MIN), None, "missing key (n={n})");
        let got: Vec<(i32, i32)> = view.iter().collect();
        assert_eq!(got, order, "iter order (n={n})");
        // Encode order is wire order. Shadowed duplicates may be dropped, so
        // the output is never longer and re-parses to the same logical map.
        let again = Serialize::serialize(&m).expect("serialize map");
        assert!(again.len() <= bytes.len(), "encoded length (n={n})");
        let m2 = TestAllTypesProto3::parse(&again).expect("re-parse map");
        assert_eq!(m2.map_int32_int32().len(), unique, "re-parse len (n={n})");
        let got2: Vec<(i32, i32)> = m2.map_int32_int32().iter().collect();
        assert_eq!(got2, order, "re-parse iter (n={n})");
    }
}

#[test]
fn hybrid_map_generated_string_keys_at_scale() {
    // LazyStr keys exercise the by-content Ord path of the sorted index.
    let entries: Vec<(String, String)> = (0..64)
        .map(|i| (format!("k{:02}", i % 40), format!("v{i}")))
        .collect();
    let mut m = TestAllTypesProto3::new();
    for (k, v) in &entries {
        m.map_string_string_mut().insert(k.as_str(), v.as_str());
    }
    // insert() overwrites in place: order is first-insertion order, values last-wins.
    let mut seen = std::collections::HashSet::new();
    let mut order = Vec::new();
    for i in 0..64 {
        let k = format!("k{:02}", i % 40);
        if seen.insert(k.clone()) {
            order.push(k);
        }
    }
    let view = m.map_string_string();
    assert_eq!(view.len(), 40);
    for k in &order {
        let expect = format!(
            "v{}",
            (0..64)
                .rev()
                .find(|i| format!("k{:02}", i % 40) == *k)
                .unwrap()
        );
        assert_eq!(
            view.get(k.as_str()).unwrap().as_view().as_bytes(),
            expect.as_bytes(),
            "get {k}"
        );
    }
    let got: Vec<String> = view
        .iter()
        .map(|(k, _)| String::from_utf8(k.as_bytes().to_vec()).unwrap())
        .collect();
    assert_eq!(got, order, "string iter order");
    // Concatenated encodings put duplicates on the wire; last message wins
    // per key and pairs keep the concatenated order on re-serialization.
    let mut extra = TestAllTypesProto3::new();
    for i in [0, 7, 39] {
        let k = format!("k{i:02}");
        extra.map_string_string_mut().insert(k.as_str(), "dup");
    }
    let mut both = Serialize::serialize(&m).expect("serialize base");
    both.extend_from_slice(&Serialize::serialize(&extra).expect("serialize extra"));
    let parsed = TestAllTypesProto3::parse(&both).expect("parse concat maps");
    assert_eq!(parsed.map_string_string().len(), 40);
    for i in [0, 7, 39] {
        let k = format!("k{i:02}");
        assert_eq!(
            parsed
                .map_string_string()
                .get(k.as_str())
                .unwrap()
                .as_view()
                .as_bytes(),
            b"dup",
            "dup wins for {k}"
        );
    }
    let again = Serialize::serialize(&parsed).expect("reserialize concat");
    assert_eq!(again, both, "concat encode order stable");
}

// PB-07: lazy buffer lifetimes. Windows keep the parent frame alive through
// refcounting (Arc for private windows, Bytes for shared windows), so a
// window stays valid after the parent handle is dropped.
#[test]
fn wire_window_outlives_parent_frame() {
    let window = {
        let parent = pbrs::rt::Wire::from_slice(b"hello world, this is a longer payload buffer");
        let w = parent.window(6, 11);
        assert_eq!(w.as_slice(), b"world");
        w
    };
    assert_eq!(window.as_slice(), b"world");

    let shared = {
        let frame = pbrs::rt::Bytes::copy_from_slice(b"alpha-beta-gamma-delta!!");
        let parent = pbrs::rt::Wire::from_bytes(frame);
        let w = parent.window(6, 10);
        assert_eq!(w.as_slice(), b"beta");
        assert!(w.is_shared());
        w
    };
    assert_eq!(shared.as_slice(), b"beta");

    // Empty windows normalize to the static empty instead of pinning a frame.
    let parent = pbrs::rt::Wire::from_slice(b"some bytes here");
    let empty = parent.window(4, 4);
    assert!(empty.as_slice().is_empty());
}

// PB-07: lazy string spans above the inline threshold window the parent
// Wire and stay readable after the parent is dropped; short spans copy.
#[test]
fn lazy_str_span_survives_parent_wire_drop() {
    let field = {
        let data = b"field-prefix: this lazy string is well over twenty-three bytes long";
        let parent = pbrs::rt::Wire::from_slice(data);
        pbrs::rt::LazyStr::from_span(&parent, 14, data.len())
    };
    assert_eq!(
        field.as_bytes(),
        b"this lazy string is well over twenty-three bytes long"
    );

    let short = {
        let parent = pbrs::rt::Wire::from_slice(b"tiny");
        pbrs::rt::LazyStr::from_span(&parent, 0, 4)
    };
    assert_eq!(short.as_bytes(), b"tiny");
}

// PB-07: out-of-bounds windows fail closed (panic), never slicing OOB.
// Private backing records offsets and panics on the first read; shared
// backing panics inside Bytes::slice. debug_assert documents the same
// bound in debug builds.
#[test]
#[should_panic]
fn wire_window_past_end_panics_private() {
    let parent = pbrs::rt::Wire::from_slice(b"short");
    let _ = parent.window(0, 6).as_slice();
}

#[test]
#[should_panic]
fn wire_window_past_end_panics_shared() {
    let parent = pbrs::rt::Wire::from_bytes(pbrs::rt::Bytes::copy_from_slice(b"short"));
    let _ = parent.window(0, 6);
}

// PB-07: endian-sensitive anchor, runnable on any host. The
// #[cfg(target_endian = "big")] decoder is chunks_exact + from_le_bytes and
// the encoder is per-element to_le_bytes; that fallback algorithm must agree
// with the little-endian memcpy path bit-for-bit. No big-endian runner
// exists in CI (explicit exclusion), so this test runs the fallback
// explicitly on the LE host.
#[test]
fn packed_fixed_matches_big_endian_fallback_algorithm() {
    let vals = [0u32, 1, 0x1234_5678, u32::MAX, 0x8000_0001];
    let mut wire = Vec::new();
    for v in vals {
        wire.extend_from_slice(&v.to_le_bytes());
    }
    // Fallback decode path, as written in the big-endian cfg branch.
    let fallback: Vec<u32> = wire
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    assert_eq!(fallback, vals);
    // Memcpy-path decode agrees.
    let mut p = pbrs::rt::PackedFx32::new();
    p.append_bytes(&wire).expect("append fixed");
    let got: Vec<u32> = (0..p.as_view().len())
        .map(|i| p.as_view().get(i).unwrap())
        .collect();
    assert_eq!(got, vals);
    // Fallback encode agrees with the memcpy-path encoder.
    let mut enc = Vec::new();
    for v in vals {
        enc.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(p.packed_bytes().expect("packed bytes"), enc.as_slice());

    // Width-8 float path, including NaN payload bits and signed zero.
    let dvals = [0.0f64, -0.0, f64::NAN, f64::INFINITY, 1.5];
    let mut dwire = Vec::new();
    for v in dvals {
        dwire.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    let fallback_f64: Vec<u64> = dwire
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect();
    assert_eq!(
        fallback_f64,
        dvals.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    let mut pf = pbrs::rt::PackedF64::new();
    pf.append_bytes(&dwire).expect("append f64");
    for (i, v) in dvals.iter().enumerate() {
        assert_eq!(pf.as_view().get(i).unwrap().to_bits(), v.to_bits());
    }
}

// PB-07: zeroed_message<T> is sound only for zero-valid T. The two
// non-trivial primitives both define all-zero bits as their default state:
// OptBool::NONE is 0 (Option<bool> would be Some(false)) and CachedSize 0
// is the clean empty-message size.
#[test]
fn zeroed_primitives_are_valid_defaults() {
    let z: pbrs::rt::OptBool = unsafe { pbrs::rt::zeroed_message() };
    assert!(z.is_none());
    assert_eq!(z, pbrs::rt::OptBool::NONE);
    assert_eq!(std::mem::size_of::<pbrs::rt::OptBool>(), 1);
    let c: pbrs::rt::CachedSize = unsafe { pbrs::rt::zeroed_message() };
    assert_eq!(c.get(), Some(0));
    let compact: pbrs::rt::CachedSize32 = unsafe { pbrs::rt::zeroed_message() };
    assert_eq!(compact.get(), Some(0));

    // Explicit scalar presence uses Option only for full-range numeric types.
    // Check their None state on the selected compiler and target as well.
    macro_rules! scalar_none {
        ($($ty:ty),* $(,)?) => {
            $(
                let value: Option<$ty> = unsafe { pbrs::rt::zeroed_message() };
                assert!(value.is_none(), stringify!($ty));
            )*
        };
    }
    scalar_none!(i32, i64, u32, u64, f32, f64);
}

// PB-07: StringView::empty is a null pointer; as_ref guards null/empty
// before from_raw_parts.
#[test]
fn string_view_empty_reads_as_empty_slice() {
    let v = pbrs::runtime::StringView::empty();
    unsafe { assert_eq!(v.as_ref(), b"".as_slice()) };
    let live = pbrs::runtime::StringView::from(b"live");
    unsafe { assert_eq!(live.as_ref(), b"live".as_slice()) };
}

// Callers pass messages through `catch_unwind`, which needs these traits.
#[test]
fn messages_are_unwind_safe() {
    fn check<T: std::panic::UnwindSafe + std::panic::RefUnwindSafe>() {}
    check::<pbrs::UnknownFields>();
    check::<pbrs::DynamicMessage>();
    check::<pbrs::gencode::TestAllTypesProto2>();
    check::<pbrs::View<'static, pbrs::gencode::Struct>>();
}
