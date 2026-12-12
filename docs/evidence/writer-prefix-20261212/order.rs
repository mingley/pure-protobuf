use pbrs::{Parse, Serialize};
use prost::Message;

mod native {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
}
mod peer {
    include!(concat!(env!("OUT_DIR"), "/prost/order.rs"));
}

fn main() {
    for (case, expected, prost_wire) in [
        ("first", [8, 1, 32, 2], [8, 1, 32, 2]),
        ("last", [32, 2, 56, 3], [56, 3, 32, 2]),
    ] {
        let protoc = std::fs::read(format!("{case}.bin")).unwrap();
        assert_eq!(protoc, expected);
        let p = native::Envelope::parse(&protoc).unwrap();
        let r = peer::Envelope::decode(protoc.as_slice()).unwrap();
        let native_bytes = p.serialize().unwrap();
        let peer_bytes = r.encode_to_vec();
        assert_eq!(native_bytes, expected);
        assert_eq!(peer_bytes, prost_wire);
        assert_eq!(native::Envelope::parse(&peer_bytes).unwrap(), p);
        assert_eq!(peer::Envelope::decode(native_bytes.as_slice()).unwrap(), r);
        println!("{case}: protoc {protoc:02x?}, pbrs {native_bytes:02x?}, Prost {peer_bytes:02x?}");
    }
}
