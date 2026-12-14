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
