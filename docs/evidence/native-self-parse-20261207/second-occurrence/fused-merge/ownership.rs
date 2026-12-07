use bytes::Bytes;
use pbrs::rt::Wire;
use pbrs::{ClearAndParse, Parse, Serialize};

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!("../src/codec_cases.rs");
}

fn field(payload: &[u8]) -> Vec<u8> {
    let mut encoded = vec![18];
    prost::encoding::encode_varint(payload.len() as u64, &mut encoded);
    encoded.extend_from_slice(payload);
    encoded
}

fn main() {
    let first = [18, 4, 8, 4, 24, 7];
    let retained = [18, 4, 8, 9, 24, 6];
    let later = [18, 2, 32, 5];
    for shared in [false, true] {
        let mut parent = native::Node::new();
        let mut wire = Some(if shared {
            Wire::from_bytes(Bytes::copy_from_slice(&retained))
        } else {
            Wire::from_slice(&retained)
        });
        parent
            .merge_inner(&first, &mut wire, &mut 0, 0, true, None)
            .unwrap();
        parent.merge_from_bytes(&later).unwrap();
        assert_eq!(parent.child().n(), 9);
        assert_eq!(parent.serialize().unwrap(), [18, 6, 8, 9, 24, 6, 32, 5]);
    }
    let mut payload = vec![8, 4, 26];
    prost::encoding::encode_varint(pbrs::rt::SHARED_SEND_THRESHOLD as u64, &mut payload);
    payload.resize(payload.len() + pbrs::rt::SHARED_SEND_THRESHOLD, 3);
    let mut input = field(&field(&payload));
    input.extend(field(&[8, 5]));
    let mut child = vec![8, 5];
    child.extend(field(&payload));
    let expected = field(&child);
    let pooled = native::Node::parse_bytes(Bytes::copy_from_slice(&input)).unwrap();
    let private = native::Node::parse(&input).unwrap();
    assert_eq!(pooled.child().n(), 5);
    assert_eq!(pooled.serialize().unwrap(), expected);
    assert_eq!(private.serialize().unwrap(), expected);
    assert_eq!(pooled.shared_bytes_len(), payload.len());
    assert_eq!(private.shared_bytes_len(), 0);
    println!(
        "retained prior unknowns and {} shared descendant bytes",
        payload.len()
    );
}
