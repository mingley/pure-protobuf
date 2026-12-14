//! Copy to a test in a scratch checkout and set PBRS_PACKED_ORACLE to peers.py output.
use pbrs::gencode::TestAllTypesProto3 as Message;
use pbrs::rt::Bytes;
use pbrs::{Parse, Serialize};
use std::sync::Arc;

#[test]
fn detached_payloads_match_google() {
    let data = std::fs::read_to_string(std::env::var_os("PBRS_PACKED_ORACLE").unwrap()).unwrap();
    let singles = (75..=80).flat_map(|n| (0..=u8::MAX).map(move |b| (n, vec![b])));
    let pairs = (0..=u16::MAX).map(|n| (75, n.to_be_bytes().to_vec()));
    assert_eq!(data.lines().count(), 6 * 256 + 65536);
    for ((number, payload), expected) in singles.chain(pairs).zip(data.lines()) {
        let tag = (number << 3) | 2;
        let mut wire = vec![
            128 | (tag & 127) as u8,
            (tag >> 7) as u8,
            payload.len() as u8,
        ];
        wire.extend_from_slice(&payload);
        wire.extend([8, 1].repeat(512));
        let input: Arc<[u8]> = wire.into();
        let owner = Arc::downgrade(&input);
        let slice = Message::parse(&input);
        let shared = Message::parse_bytes(Bytes::from_owner(input));
        assert!(owner.upgrade().is_none());
        for result in [slice, shared] {
            if expected == "error" {
                assert!(result.is_err(), "accepted field {number} {payload:?}");
            } else {
                let canonical: Vec<_> = expected
                    .as_bytes()
                    .chunks_exact(2)
                    .map(|v| u8::from_str_radix(std::str::from_utf8(v).unwrap(), 16).unwrap())
                    .collect();
                assert_eq!(
                    result.unwrap().serialize().unwrap(),
                    canonical,
                    "{number} {payload:?}"
                );
            }
        }
    }
}
