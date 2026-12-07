use pbrs::{DescriptorPool, DynamicMessage, Serialize, Value};
use prost::Message;
use prost_reflect::{
    DescriptorPool as PeerPool, DynamicMessage as PeerMessage, Value as PeerValue,
};
use std::{hint::black_box, sync::Arc, time::Instant};

const INPUT: &[u8] = b"\x08\x07\x12\x03old\x1a\0\xa0\x06\x29";
const EDITED: &[u8] = b"\x08\x07\x12\x03Ada\x1a\0\xa0\x06\x29";
const ABSENT: &[u8] = b"\x08\x07\x12\x03Ada\xa0\x06\x29";

fn verify(fds: &[u8]) {
    let pool = Arc::new(DescriptorPool::from_file_descriptor_set(fds).unwrap());
    let desc = pool.get_message("example.Person").unwrap();
    let name = desc.field_by_name("name").unwrap().number;
    let email = desc.field_by_name("email").unwrap().number;
    let peer = PeerPool::decode(fds)
        .unwrap()
        .get_message_by_name("example.Person")
        .unwrap();
    let peer_name = peer.get_field_by_name("name").unwrap();
    let peer_email = peer.get_field_by_name("email").unwrap();
    let parse = |bytes: &[u8]| {
        DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), bytes).unwrap()
    };
    let mut native = parse(INPUT);
    let mut other = PeerMessage::decode(peer.clone(), INPUT).unwrap();
    assert_eq!(native.serialize().unwrap(), INPUT);
    assert_eq!(other.encode_to_vec(), INPUT);
    native.set(name, Value::String("Ada".into()));
    other.set_field(&peer_name, PeerValue::String("Ada".into()));
    let native_wire = native.serialize().unwrap();
    let other_wire = other.encode_to_vec();
    assert_eq!(native_wire, EDITED);
    assert_eq!(other_wire, EDITED);
    let mut returned = parse(&other_wire);
    let mut crossed = PeerMessage::decode(peer.clone(), native_wire.as_slice()).unwrap();
    assert_eq!(
        returned.get_singular(name),
        Some(&Value::String("Ada".into()))
    );
    assert_eq!(
        crossed.get_field(&peer_name).as_ref(),
        &PeerValue::String("Ada".into())
    );
    assert!(returned.has(email) && crossed.has_field(&peer_email));
    returned.clear_field(email);
    crossed.clear_field(&peer_email);
    assert_eq!(returned.serialize().unwrap(), ABSENT);
    assert_eq!(crossed.encode_to_vec(), ABSENT);
    assert!(!parse(ABSENT).has(email));
    assert!(
        !PeerMessage::decode(peer, ABSENT)
            .unwrap()
            .has_field(&peer_email)
    );
}

fn measure(n: u64, mut op: impl FnMut()) {
    for _ in 0..n / 10 {
        op();
    }
    let start = Instant::now();
    for _ in 0..n {
        op();
    }
    println!("{} {}", n, start.elapsed().as_nanos());
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let fds = std::fs::read(&args[1]).unwrap();
    let op = args[3].as_str();
    if op == "first-pool" {
        // One sample from a fresh process, before either descriptor API is called.
        match args[2].as_str() {
            "pbrs" => measure(1, || {
                black_box(
                    DescriptorPool::from_file_descriptor_set(black_box(fds.as_slice())).unwrap(),
                );
            }),
            "prost-reflect" => measure(1, || {
                black_box(PeerPool::decode(black_box(fds.as_slice())).unwrap());
            }),
            _ => panic!("unknown peer"),
        }
        return;
    }
    verify(fds.as_slice());
    if op == "verify" {
        return;
    }
    let n = match op {
        "repeat-pool" => 3000,
        "read" | "edit" => 100000,
        _ => panic!("unknown operation"),
    };
    match (args[2].as_str(), op) {
        ("pbrs", "repeat-pool") => measure(n, || {
            black_box(DescriptorPool::from_file_descriptor_set(black_box(fds.as_slice())).unwrap());
        }),
        ("prost-reflect", "repeat-pool") => measure(n, || {
            black_box(PeerPool::decode(black_box(fds.as_slice())).unwrap());
        }),
        ("pbrs", op) => {
            let pool = Arc::new(DescriptorPool::from_file_descriptor_set(fds.as_slice()).unwrap());
            let desc = pool.get_message("example.Person").unwrap();
            let name = desc.field_by_name("name").unwrap().number;
            let parse = || {
                DynamicMessage::parse_with_pool(desc.clone(), Some(pool.clone()), black_box(INPUT))
                    .unwrap()
            };
            if op == "read" {
                measure(n, || {
                    let message = parse();
                    let Some(Value::String(value)) = message.get_singular(name) else {
                        panic!("missing name")
                    };
                    black_box(value.as_bytes());
                });
            } else {
                measure(n, || {
                    let mut message = parse();
                    message.set(name, Value::String(black_box("Ada").into()));
                    black_box(message.serialize().unwrap());
                });
            }
        }
        ("prost-reflect", op) => {
            let pool = PeerPool::decode(fds.as_slice()).unwrap();
            let desc = pool.get_message_by_name("example.Person").unwrap();
            let name = desc.get_field_by_name("name").unwrap();
            let parse = || PeerMessage::decode(desc.clone(), black_box(INPUT)).unwrap();
            if op == "read" {
                measure(n, || {
                    let message = parse();
                    let value = message.get_field(&name);
                    let PeerValue::String(text) = value.as_ref() else {
                        panic!("missing name")
                    };
                    black_box(text.as_bytes());
                });
            } else {
                measure(n, || {
                    let mut message = parse();
                    message.set_field(&name, PeerValue::String(black_box("Ada").into()));
                    black_box(message.encode_to_vec());
                });
            }
        }
        _ => panic!("unknown peer"),
    }
}
