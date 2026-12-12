use pbrs::{DescriptorPool, DynamicMessage, Parse, Serialize, Value};
use prost::Message;
use std::io::{self, BufRead};
use std::sync::Arc;

#[allow(nonstandard_style, dead_code, unused, clippy::all)]
mod plain {
    include!(concat!(env!("OUT_DIR"), "/plain/tags.rs"));
}
#[allow(nonstandard_style, dead_code, unused, clippy::all)]
mod typed {
    include!(concat!(env!("OUT_DIR"), "/typed/tags.rs"));
}

// Prost 0.14.4 has no Edition 2024 generator. Spell out the two known fields
// as packed proto2 lists with their original field numbers. Field 101 is unknown.
#[derive(Clone, PartialEq, Message)]
struct Peer {
    #[prost(int64, repeated, packed = "true", tag = "1")]
    ids: Vec<i64>,
    #[prost(int64, repeated, packed = "true", tag = "76")]
    wide: Vec<i64>,
}

fn display(bytes: Option<Vec<u8>>) -> String {
    match bytes {
        None => "err".into(),
        Some(bytes) if bytes.is_empty() => "empty".into(),
        Some(bytes) => bytes.iter().map(|b| format!("{b:02x}")).collect(),
    }
}

fn main() {
    let pool = Arc::new(
        DescriptorPool::from_file_descriptor_set(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/tags.bin"
        )))
        .unwrap(),
    );
    let desc = pool.get_message("tags.Record").unwrap();
    for line in io::stdin().lock().lines() {
        let wire: Vec<_> = line
            .unwrap()
            .split_whitespace()
            .map(|b| u8::from_str_radix(b, 16).unwrap())
            .collect();
        // Every field 101 case in this corpus starts with its first tag byte.
        let extension = wire.first() == Some(&0xa8);
        let plain = plain::Record::parse(&wire)
            .ok()
            .map(|m| m.serialize().unwrap());
        let typed = typed::Record::parse(&wire).ok().map(|m| {
            if extension {
                assert!(m.has_extension(&typed::extensions::EXTRA));
                assert_eq!(m.get_extension(&typed::extensions::EXTRA), 7);
            }
            m.serialize().unwrap()
        });
        let dynamic = DynamicMessage::parse_with(desc.clone(), &wire)
            .ok()
            .map(|m| m.serialize().unwrap());
        let pooled = DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), &wire)
            .ok()
            .map(|m| {
                if extension {
                    assert!(matches!(m.get_extension(101), Some(Value::Int32(7))));
                }
                m.serialize().unwrap()
            });
        let prost = Peer::decode(wire.as_slice())
            .ok()
            .map(|m| m.encode_to_vec());
        println!(
            "{} {} {} {} {}",
            display(plain),
            display(typed),
            display(dynamic),
            display(pooled),
            display(prost)
        );
    }
}
