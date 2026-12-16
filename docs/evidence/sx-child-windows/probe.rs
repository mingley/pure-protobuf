use pbrs::rt::Bytes;
use pbrs::{ClearAndParse, Parse, Serialize};
use prost::Message;

mod normal {
    include!(concat!(env!("OUT_DIR"), "/normal/owner.rs"));
}
mod owned {
    include!(concat!(env!("OUT_DIR"), "/owned/owner.rs"));
}
mod boxed {
    include!(concat!(env!("OUT_DIR"), "/boxed/owner.rs"));
}
mod peer {
    include!(concat!(env!("OUT_DIR"), "/owner.rs"));
}

macro_rules! check {
    ($module:ident) => {{
        use $module::Frame;
        let raw = b"\x0a\x02\x08\x07\x0a\x02\x10\x09\x12\x00\x12\x02\x08\x0b\x1a\x02\x08\x01\x1a\x02\x10\x02\x22\x05\x0a\x03abc\x2a\x02\x0a\x00";
        let reference = peer::Frame::decode(&raw[..]).unwrap();
        for shared in [false, true] {
            let parse = |wire: &[u8]| {
                if shared {
                    Frame::parse_bytes(Bytes::copy_from_slice(wire))
                } else {
                    Frame::parse(wire)
                }
            };
            let merge = |m: &mut Frame, wire: &[u8]| {
                if shared {
                    m.merge_from_bytes_shared(Bytes::copy_from_slice(wire))
                } else {
                    m.merge_from_bytes(wire)
                }
            };
            let owner = Bytes::copy_from_slice(raw);
            let mut original = if shared {
                Frame::parse_bytes(owner.clone()).unwrap()
            } else {
                Frame::parse(&owner).unwrap()
            };
            if shared {
                let start = raw.windows(3).position(|part| part == b"abc").unwrap();
                assert_eq!(original.blob().data().as_ptr(), owner[start..].as_ptr());
            }
            assert_eq!((original.child().x(), original.child().y()), (7, 9));
            assert_eq!(original.items().len(), 2);
            assert_eq!(original.items().get(1).unwrap().x(), 11);
            assert_eq!((original.both().a(), original.both().b()), (1, 2));
            assert!(original.next().has_child());
            assert_eq!(original.serialize().unwrap(), reference.encode_to_vec());
            let saved = original.clone();
            drop(owner);
            original.child_mut().set_x(18);
            assert_eq!(original.child().x(), 18);
            drop(original);
            assert_eq!(saved.blob().data(), b"abc");
            assert_eq!(saved.serialize().unwrap(), reference.encode_to_vec());
            let unknown = b"\x0a\x05\x08\x01\x7a\x01z";
            let mut m = parse(unknown).unwrap();
            assert_eq!(m.serialize().unwrap(), unknown);
            assert!(merge(&mut m, b"\x0a\x03\x08\x09\x80").is_err());
            assert_eq!(m.child().x(), 9);
            assert_eq!(m.serialize().unwrap(), b"\x0a\x05\x08\x09\x7a\x01z");
            let mut empty = Frame::default();
            assert!(merge(&mut empty, b"\x0a\x01\x08").is_err());
            assert!(!empty.has_child());
            assert!(merge(&mut empty, b"\x12\x02\x08\x05\x12\x01\x10").is_err());
            assert_eq!(empty.items().len(), 1);
            assert_eq!(empty.items().get(0).unwrap().x(), 5);
            assert!(parse(b"\x0a\x02\x08").is_err());
            assert!(parse(b"\x1a\x02\x08\x01").is_err());
            println!("PASS {} shared={shared}", stringify!($module));
        }
    }};
}

fn main() {
    check!(normal);
    check!(owned);
    check!(boxed);
}
