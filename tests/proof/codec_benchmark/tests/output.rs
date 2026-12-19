//! Verify generated output against Prost after a cached map entry changes size.
use pbrs::{Parse, Serialize};
use prost::Message;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/cases.rs"));
}

#[test]
fn cached_length_tracks_map_entry_prefix_growth_and_shrinkage() {
    // "key" uses five bytes. The value has a tag and a one- or two-byte length.
    // Adding one byte moves the entry from 127 to 128 or 16383 to 16384.
    for short in [120, 16_375] {
        let mut reference = peer::Rpc {
            ids: vec![127, 300],
            extra: vec![1, 2, 3],
            ..Default::default()
        };
        reference.headers.insert("key".into(), "x".repeat(short));
        let initial = reference.encode_to_vec();
        for mut message in [
            native::Rpc::parse(&initial).unwrap(),
            native::Rpc::parse_bytes(initial.clone().into()).unwrap(),
        ] {
            let mut expected = reference.clone();
            let mut out = Vec::with_capacity(initial.len() + 4);
            out.extend_from_slice(&[0xa5, 0x5a]);
            let capacity = out.capacity();
            // Warm the size and serialization paths before editing.
            assert_eq!(message.serialized_len(), initial.len());
            assert_eq!(message.serialize().unwrap(), initial);
            for extra in [1, 0] {
                let value = "x".repeat(short + extra);
                message.headers_mut().insert("key", value.as_str());
                expected.headers.insert("key".into(), value);
                let wire = expected.encode_to_vec();
                assert_eq!(wire.len(), initial.len() + 2 * extra);
                assert_eq!(message.serialized_len(), wire.len());
                out.truncate(2);
                message.encode(&mut out).unwrap();
                assert_eq!(&out[..2], &[0xa5, 0x5a]);
                assert_eq!(&out[2..], wire);
                assert_eq!(out.capacity(), capacity);
                assert_eq!(message.serialize().unwrap(), wire);
            }
        }
    }
}

#[test]
fn reused_output_preserves_all_headers_across_insert_and_replace() {
    for count in [0, 1, 4, 16] {
        let reference = peer::Rpc {
            ids: vec![1, 128],
            headers: (0..count)
                .map(|i| (format!("k{i:02}"), format!("v{i}")))
                .collect(),
            extra: vec![1, 2, 3],
            ..Default::default()
        };
        let initial = reference.encode_to_vec();
        for mut message in [
            native::Rpc::parse(&initial).unwrap(),
            native::Rpc::parse_bytes(initial.clone().into()).unwrap(),
        ] {
            let mut expected = reference.clone();
            let prefix = [0xa5, 0x5a];
            let mut out = Vec::with_capacity(initial.len() + 160);
            out.extend_from_slice(&prefix);
            let capacity = out.capacity();

            // Warm the original message, then cross both the entry and
            // the nested string's length boundary while leaving siblings intact.
            for len in [None, Some(120), Some(121), Some(127), Some(128), Some(5)] {
                if let Some(len) = len {
                    let value = "x".repeat(len);
                    message.headers_mut().insert("k00", value.as_str());
                    expected.headers.insert("k00".into(), value);
                }
                out.truncate(prefix.len());
                message.encode(&mut out).unwrap();
                assert_eq!(out.capacity(), capacity);
                assert_eq!(out[..prefix.len()], prefix);
                let wire = &out[prefix.len()..];
                assert_eq!(wire.len(), expected.encoded_len());
                assert_eq!(message.serialized_len(), wire.len());
                // Prost's HashMap can iterate in a different order on every parse.
                assert_eq!(peer::Rpc::decode(wire).unwrap(), expected);
                assert_eq!(message.serialize().unwrap(), wire);
            }
        }
    }
}

#[test]
fn default_map_keeps_duplicate_wire_entries_with_last_value_visible() {
    // Headers.h stays on the default map even when Rpc.headers is ordered.
    // The last "k" has an empty value. Counting unique keys would see one
    // entry, but the writer needs both stored pairs in their original order.
    let wire = b"\x0a\x06\x0a\x01k\x12\x01x\x0a\x05\x0a\x01k\x12\x00";
    let expected = peer::Headers::decode(wire.as_slice()).unwrap();
    assert_eq!(expected.h["k"], "");
    for message in [
        native::Headers::parse(wire).unwrap(),
        native::Headers::parse_bytes(wire.as_slice().into()).unwrap(),
    ] {
        assert_eq!(message.h().len(), 1);
        assert_eq!(message.h().get("k").unwrap(), "");
        assert_eq!(message.serialized_len(), wire.len());
        assert_eq!(message.serialize().unwrap(), wire);
        let mut out = vec![0xa5];
        message.encode(&mut out).unwrap();
        assert_eq!(out[0], 0xa5);
        assert_eq!(&out[1..], wire);
        assert_eq!(peer::Headers::decode(&out[1..]).unwrap(), expected);
    }
}

#[test]
fn empty_entry_and_explicit_defaults_write_the_same_pair() {
    // Rpc.headers is field 8. An empty entry still adds the empty key.
    let explicit = b"\x42\x04\x0a\x00\x12\x00";
    for wire in [b"\x42\x00".as_slice(), explicit.as_slice()] {
        let expected = peer::Rpc::decode(wire).unwrap();
        assert_eq!(expected.headers[""], "");
        for message in [
            native::Rpc::parse(wire).unwrap(),
            native::Rpc::parse_bytes(wire.into()).unwrap(),
        ] {
            assert_eq!(message.serialized_len(), explicit.len());
            let out = message.serialize().unwrap();
            assert_eq!(out, explicit);
            assert_eq!(peer::Rpc::decode(out.as_slice()).unwrap(), expected);
        }
    }
}

#[test]
fn key_and_value_lengths_cross_varint_boundaries_independently() {
    for len in [127, 128, 16_383, 16_384] {
        for (key, value) in [("k".repeat(len), "v".into()), ("k".into(), "v".repeat(len))] {
            let mut wire = Vec::new();
            // Append one entry at a time in sorted order so neither HashMap
            // iteration nor the choice of ordered storage changes the input.
            for pair in [(key, value), ("z".into(), "last".into())] {
                peer::Rpc {
                    headers: [pair].into(),
                    ..Default::default()
                }
                .encode(&mut wire)
                .unwrap();
                for message in [
                    native::Rpc::parse(&wire).unwrap(),
                    native::Rpc::parse_bytes(wire.clone().into()).unwrap(),
                ] {
                    assert_eq!(message.serialized_len(), wire.len());
                    assert_eq!(message.serialize().unwrap(), wire);
                    let mut out = Vec::with_capacity(wire.len());
                    message.encode(&mut out).unwrap();
                    assert_eq!(out, wire);
                }
            }
        }
    }
}

#[test]
fn single_payloads_own_their_bytes_across_widths_and_edits() {
    for n in (0..=38).chain([126, 127, 128, 129, 4096, 16_383, 16_384]) {
        let name = "x".repeat(n);
        let expected = peer::Name { name: name.clone() }.encode_to_vec();
        let mut scratch = expected.clone();
        let parsed = native::Name::parse(&scratch).unwrap();
        scratch.fill(0xff);
        for mut msg in [
            parsed,
            native::Name::parse_bytes(expected.clone().into()).unwrap(),
        ] {
            assert_eq!(msg.name().as_bytes(), name.as_bytes());
            assert_eq!(msg.serialized_len(), expected.len());
            let original = msg.clone();
            msg.set_name("λ");
            assert_eq!(msg.serialize().unwrap(), [10, 2, 0xce, 0xbb]);
            assert_eq!(original.serialize().unwrap(), expected);
        }
        let payload: Vec<_> = (0..n).map(|i| (i ^ 0xaa) as u8).collect();
        let expected = peer::Blob {
            payload: payload.clone(),
        }
        .encode_to_vec();
        let mut scratch = expected.clone();
        let parsed = native::Blob::parse(&scratch).unwrap();
        scratch.fill(0);
        for mut msg in [
            parsed,
            native::Blob::parse_bytes(expected.clone().into()).unwrap(),
        ] {
            assert_eq!(msg.payload(), payload);
            assert_eq!(msg.serialized_len(), expected.len());
            let original = msg.clone();
            msg.set_payload(&[0xff_u8][..]);
            assert_eq!(msg.serialize().unwrap(), [10, 1, 255]);
            assert_eq!(original.serialize().unwrap(), expected);
        }
    }
}

#[test]
fn single_field_decode_keeps_protobuf_merge_and_unknown_semantics() {
    use pbrs::ClearAndParse;

    for (wire, expected) in [
        (&[10, 0][..], &[][..]),
        (&[10, 1, b'a', 10, 0], &[]),
        (&[10, 1, b'a', 10, 1, b'b'], &[10, 1, b'b']),
        (&[10, 0x81, 0, b'c'], &[10, 1, b'c']),
        (&[0x8a, 0, 1, b'd'], &[10, 1, b'd']),
        (&[10, 2, 0xce, 0xbb], &[10, 2, 0xce, 0xbb]),
        (&[10, 1, b'e', 16, 1], &[10, 1, b'e', 16, 1]),
    ] {
        let mut name = native::Name::parse(wire).unwrap();
        let blob = native::Blob::parse(wire).unwrap();
        assert_eq!(name.serialized_len(), expected.len());
        assert_eq!(blob.serialized_len(), expected.len());
        name.merge_from_bytes(&[]).unwrap();
        assert_eq!(name.serialize().unwrap(), expected);
        assert_eq!(blob.serialize().unwrap(), expected);
    }
    for wire in [&[10][..], &[10, 1], &[10, 2, b'a'], &[10, 128], &[0]] {
        assert!(native::Name::parse(wire).is_err());
        assert!(native::Blob::parse(wire).is_err());
    }
    for wire in [&[10, 1, 255][..], &[10, 1, 255, 10, 0]] {
        assert!(native::Name::parse(wire).is_err());
        assert!(native::Blob::parse(wire).is_ok());
    }
    let mut empty = native::Empty::parse(&[8, 1]).unwrap();
    assert_eq!(empty.serialized_len(), 2);
    empty.merge_from_bytes(&[16, 2]).unwrap();
    assert_eq!(empty.serialized_len(), 4);
    assert_eq!(empty.serialize().unwrap(), [8, 1, 16, 2]);
}

#[cfg(not(feature = "owned-messages"))]
#[test]
fn short_children_preserve_the_input_until_edited() {
    for len in 0..=34_u8 {
        // Non-minimal id, string and unknown field. Exercise both sides
        // of the threshold where a short child fits in the parent slot.
        let mut child = vec![8, 0x81, 0, 26, len];
        child.extend(std::iter::repeat_n(b'a', usize::from(len)));
        child.extend([48, 9]);
        let mut wire = vec![10, len + 7];
        wire.extend(child);
        for message in [
            native::Envelope::parse(&wire).unwrap(),
            native::Envelope::parse_bytes(wire.clone().into()).unwrap(),
        ] {
            assert_eq!(message.meta().id(), 1);
            assert_eq!(message.meta().trace().as_bytes().len(), usize::from(len));
            assert_eq!(message.serialize().unwrap(), wire);
            let mut copy = message.clone();
            copy.meta_mut().set_id(2);
            let edited = copy.serialize().unwrap();
            assert_eq!(
                peer::Envelope::decode(edited.as_slice())
                    .unwrap()
                    .meta
                    .unwrap()
                    .id,
                2
            );
            assert!(edited.ends_with(&[48, 9]));
            assert_eq!(message.serialize().unwrap(), wire);
        }
    }
    let explicit_default = [18, 2, 8, 0];
    let node = native::Node::parse(&explicit_default).unwrap();
    assert_eq!(node.child().n(), 0);
    assert_eq!(node.serialize().unwrap(), explicit_default);
}

#[test]
fn malformed_short_children_fail_before_access() {
    for wire in [&[10, 2, 8, 128][..], &[10, 3, 26, 1, 255], &[10, 2, 27, 36]] {
        assert!(native::Envelope::parse(wire).is_err());
        assert!(native::Envelope::parse_bytes(wire.to_vec().into()).is_err());
    }
    let unterminated = [18, 2, 8, 128];
    assert!(native::Node::parse(&unterminated).is_err());
    assert!(native::Node::parse_bytes(unterminated.to_vec().into()).is_err());
}
