use pbrs::{Parse, ProtoString, Serialize};
use prost::Message;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!(concat!(env!("GEN_NATIVE"), "/codec_cases.rs"));
}
#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod ordered {
    include!(concat!(env!("GEN_TREE"), "/codec_cases.rs"));
}
#[allow(dead_code)]
mod peer {
    include!(concat!(env!("GEN_NATIVE"), "/prost.rs"));
}

include!("cpu.rs");

type Entries = [(String, String)];

fn source(distinct: usize, n: usize, width: usize) -> Vec<(String, String)> {
    (0..n)
        .map(|i| {
            let mut key = format!("h{:06}", i % distinct);
            key.extend(std::iter::repeat_n('k', width.saturating_sub(key.len())));
            (key, format!("value-{i}"))
        })
        .collect()
}

// All routes receive the same String inputs in these ownership-transfer
// workloads. Preparing the next owned key and value is part of the timed work.
macro_rules! native_message {
    ($module:ident, $entries:expr, $convert:expr) => {{
        let mut message = $module::Headers::new();
        let mut map = message.h_mut();
        for (key, value) in $entries {
            map.insert($convert(key.clone()), value.clone());
        }
        message
    }};
}

fn prost_message(entries: &Entries) -> peer::Headers {
    let mut message = peer::Headers::default();
    for (key, value) in entries {
        message.h.insert(key.clone(), value.clone());
    }
    message
}

#[derive(Clone, Copy)]
enum Api {
    Proto,
    TreeProto,
    #[cfg(feature = "owned-string")]
    String,
    #[cfg(feature = "owned-string")]
    TreeString,
    Borrowed,
    TreeBorrowed,
    Prost,
}

impl Api {
    fn parse(arg: &str) -> Self {
        match arg {
            "proto" => Self::Proto,
            "tree-proto" => Self::TreeProto,
            #[cfg(feature = "owned-string")]
            "string" => Self::String,
            #[cfg(feature = "owned-string")]
            "tree-string" => Self::TreeString,
            "borrowed" => Self::Borrowed,
            "tree-borrowed" => Self::TreeBorrowed,
            "prost" => Self::Prost,
            _ => panic!("unknown API"),
        }
    }

    #[inline(never)]
    fn encode(self, entries: &Entries) -> Vec<u8> {
        match self {
            Self::Proto => native_message!(native, entries, ProtoString::from)
                .serialize()
                .unwrap(),
            Self::TreeProto => native_message!(ordered, entries, ProtoString::from)
                .serialize()
                .unwrap(),
            #[cfg(feature = "owned-string")]
            Self::String => native_message!(native, entries, std::convert::identity)
                .serialize()
                .unwrap(),
            #[cfg(feature = "owned-string")]
            Self::TreeString => native_message!(ordered, entries, std::convert::identity)
                .serialize()
                .unwrap(),
            Self::Borrowed => {
                let mut msg = native::Headers::new();
                let mut map = msg.h_mut();
                for (key, value) in entries {
                    map.insert(key.as_str(), value.as_str());
                }
                msg.serialize().unwrap()
            }
            Self::TreeBorrowed => {
                let mut msg = ordered::Headers::new();
                let mut map = msg.h_mut();
                for (key, value) in entries {
                    map.insert(key.as_str(), value.as_str());
                }
                msg.serialize().unwrap()
            }
            Self::Prost => prost_message(entries).encode_to_vec(),
        }
    }
}

fn verify() {
    for &(distinct, n, width) in &[
        (1, 1, 7),
        (1, 1, 96),
        (8, 8, 96),
        (64, 64, 96),
        (8, 64, 96),
        (8, 64, 7),
    ] {
        let entries = source(distinct, n, width);
        let desired = prost_message(&entries);
        for api in [
            Api::Proto,
            Api::TreeProto,
            Api::Borrowed,
            Api::TreeBorrowed,
            Api::Prost,
            #[cfg(feature = "owned-string")]
            Api::String,
            #[cfg(feature = "owned-string")]
            Api::TreeString,
        ] {
            let wire = api.encode(&entries);
            assert_eq!(peer::Headers::decode(wire.as_slice()).unwrap(), desired);
            let left = native::Headers::parse(&wire).unwrap().serialize().unwrap();
            let right = ordered::Headers::parse(&wire).unwrap().serialize().unwrap();
            for echoed in [left, right] {
                assert_eq!(peer::Headers::decode(echoed.as_slice()).unwrap(), desired);
            }
        }
    }
}

fn retained() {
    let key = "long-key-bytes".repeat(9);
    let default_key = ProtoString::from(key.clone());
    let ordered_key = ProtoString::from(key);
    let mut default = native::Headers::new();
    let mut tree = ordered::Headers::new();
    let a = default_key.as_bytes().as_ptr();
    let b = ordered_key.as_bytes().as_ptr();
    assert!(default.h_mut().insert(default_key, "one"));
    assert!(tree.h_mut().insert(ordered_key, "one"));
    let c = default.h().keys().next().unwrap().as_bytes().as_ptr();
    let d = tree.h().keys().next().unwrap().as_bytes().as_ptr();
    println!("native_retains={} ordered_retains={}", a == c, b == d);
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args[1] == "verify" {
        verify();
        retained();
        return;
    }
    let api = Api::parse(&args[1]);
    let entries = source(
        args[2].parse().unwrap(),
        args[3].parse().unwrap(),
        args[4].parse().unwrap(),
    );
    let n: usize = args[5].parse().unwrap();
    for _ in 0..16 {
        black_box(api.encode(black_box(&entries)));
    }
    #[cfg(feature = "allocations")]
    count::start();
    let start = cpu_ns();
    let mut bytes = 0;
    for _ in 0..n {
        bytes += black_box(api.encode(black_box(&entries))).len();
    }
    let elapsed = cpu_ns() - start;
    #[cfg(feature = "allocations")]
    let (calls, requested) = count::stop();
    #[cfg(not(feature = "allocations"))]
    let (calls, requested) = (0, 0);
    println!("{elapsed},{bytes},{calls},{requested}");
}
