use pbrs::gencode::TestAllTypesProto3;
use pbrs::{Parse, Serialize};
use prost::Message;
use std::collections::BTreeMap;

// Same tags and key type as the upstream TestAllTypesProto3 schema.
#[derive(Clone, PartialEq, Message)]
struct Peer {
    #[prost(btree_map = "int32, float", tag = "66")]
    floats: BTreeMap<i32, f32>,
    #[prost(btree_map = "int32, double", tag = "67")]
    doubles: BTreeMap<i32, f64>,
}

fn bits(bytes: &[u8]) -> (u32, u64) {
    let parsed = TestAllTypesProto3::parse(bytes).unwrap();
    assert_eq!(parsed.map_int32_float().len(), 1);
    assert_eq!(parsed.map_int32_double().len(), 1);
    (
        parsed.map_int32_float().get(1).unwrap().to_bits(),
        parsed.map_int32_double().get(1).unwrap().to_bits(),
    )
}

fn main() {
    for (name, a, b) in [
        ("positive", 0, 0),
        ("negative", 0x80000000, 0x8000000000000000),
        ("payload", 0x7fc01234, 0x7ff8123456789abc),
    ] {
        let mut source = TestAllTypesProto3::new();
        source.map_int32_float_mut().insert(1, f32::from_bits(a));
        source.map_int32_double_mut().insert(1, f64::from_bits(b));
        let ours = source.serialize().unwrap();
        assert_eq!(source.serialized_len(), ours.len());
        assert_eq!(bits(&ours), (a, b));

        let peer = Peer::decode(ours.as_slice()).unwrap();
        assert_eq!(peer.floats[&1].to_bits(), a);
        assert_eq!(peer.doubles[&1].to_bits(), b);
        let theirs = peer.encode_to_vec();
        assert_eq!(peer.encoded_len(), theirs.len());
        let expected = if name == "payload" { (a, b) } else { (0, 0) };
        assert_eq!(bits(&theirs), expected);
        let again = Peer::decode(theirs.as_slice()).unwrap();
        assert_eq!(again.floats[&1].to_bits(), expected.0);
        assert_eq!(again.doubles[&1].to_bits(), expected.1);

        assert_eq!(ours.len(), 24);
        assert_eq!(theirs.len(), if name == "payload" { 24 } else { 10 });
        for (codec, data) in [("pbrs", ours.as_slice()), ("prost", &theirs)] {
            std::fs::write(format!("{name}.{codec}"), data).unwrap();
        }
        println!(
            "{name} pbrs={} prost={} read back {:08x} {:016x}",
            ours.len(),
            theirs.len(),
            expected.0,
            expected.1
        );
    }
}
