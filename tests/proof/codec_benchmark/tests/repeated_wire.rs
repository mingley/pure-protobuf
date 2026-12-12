//! Compare generated parsers outside the timing loops. All accepted messages
//! must expose the same values and serialize as one canonical packed run.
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
fn repeated_wire_forms() {
    // A complete, non-minimal tag must preserve the next value. A truncated
    // tag or value must fail even when it follows a valid unpacked field.
    let mut covered = 0;
    for row in include_str!("repeated_wire.tsv").lines().skip(1) {
        let columns = row.split('\t').collect::<Vec<_>>();
        let [case, expected_native, expected_peer, hex] = columns.as_slice() else {
            panic!("bad input row {row}");
        };
        let wire = hex
            .split_whitespace()
            .map(|byte| u8::from_str_radix(byte, 16).unwrap())
            .collect::<Vec<_>>();
        let native = native::Ids::parse(&wire);
        let peer = peer::Ids::decode(wire.as_slice());
        let status = |ok| if ok { "ok" } else { "err" };
        assert_eq!(status(native.is_ok()), *expected_native, "pbrs {case}");
        assert_eq!(status(peer.is_ok()), *expected_peer, "Prost {case}");
        let canonical = [10, 2, 1, 7];
        if let Ok(message) = native {
            assert_eq!(message.ids().iter().collect::<Vec<_>>(), [1, 7], "{case}");
            assert_eq!(message.serialize().unwrap(), canonical, "{case}");
        }
        if let Ok(message) = peer {
            assert_eq!(message.ids, [1, 7], "{case}");
            assert_eq!(message.encode_to_vec(), canonical, "{case}");
        }
        covered += 1;
    }
    assert_eq!(covered, 10);
}
