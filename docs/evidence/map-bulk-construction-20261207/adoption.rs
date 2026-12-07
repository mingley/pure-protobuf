use pbrs::rt::LazyStr;
use pbrs::{Map, Parse, Serialize};
use prost::Message;
use std::collections::HashMap;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!("pbrs.rs");
}
#[allow(dead_code, unused)]
mod peer {
    include!("prost.rs");
}
include!("cpu.rs");

type ApplicationMap = HashMap<String, String>;
type Pairs = Vec<(LazyStr, LazyStr)>;

struct Inputs {
    map: ApplicationMap,
    pairs: Vec<(String, String)>,
    typed: Pairs,
}
impl Inputs {
    fn new(n: usize, width: usize) -> Self {
        let mut pairs: Vec<_> = (0..n)
            .map(|i| {
                let mut key = format!("k{i:07}");
                key.extend(std::iter::repeat_n('x', width.saturating_sub(key.len())));
                (key, format!("v{i:07}"))
            })
            .collect();
        let mut seed = 0x2dc9f79bdef5d339u64;
        for i in (1..n).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            pairs.swap(i, (seed >> 32) as usize % (i + 1));
        }
        let map = pairs.iter().cloned().collect();
        let typed = convert(pairs.iter().cloned());
        Self { map, pairs, typed }
    }
}
fn convert(src: impl IntoIterator<Item = (String, String)>) -> Pairs {
    src.into_iter().map(|(k, v)| (k.into(), v.into())).collect()
}
fn serialize(map: Map<LazyStr, LazyStr>) -> Vec<u8> {
    let mut message = native::Headers::new();
    message.set_h(map);
    message.serialize().unwrap()
}
fn append(src: impl IntoIterator<Item = (String, String)>) -> Vec<u8> {
    let mut map = Map::new();
    for (key, value) in src {
        map.push_entry(key.into(), value.into());
    }
    serialize(map)
}
fn append_typed(src: Pairs) -> Vec<u8> {
    let mut map = Map::new();
    for (key, value) in src {
        map.push_entry(key, value);
    }
    serialize(map)
}
fn typed_checked(src: Pairs) -> Vec<u8> {
    let mut message = native::Headers::new();
    message.h_mut().copy_from(src);
    message.serialize().unwrap()
}
fn checked(src: impl IntoIterator<Item = (String, String)>) -> Vec<u8> {
    let mut message = native::Headers::new();
    message.h_mut().copy_from(src);
    message.serialize().unwrap()
}
type Operation = fn(&Inputs) -> Vec<u8>;
fn routes(kind: &str) -> Vec<(&'static str, Operation)> {
    match kind {
        "map" => vec![
            ("checked", |s| checked(s.map.clone())),
            ("append", |s| append(s.map.clone())),
            ("adopt", |s| serialize(convert(s.map.clone()).into())),
            ("prost", |s| {
                peer::Headers { h: s.map.clone() }.encode_to_vec()
            }),
        ],
        "pairs" => vec![
            ("checked", |s| checked(s.pairs.clone())),
            ("append", |s| append(s.pairs.clone())),
            ("adopt", |s| serialize(convert(s.pairs.clone()).into())),
            ("prost", |s| {
                peer::Headers {
                    h: s.pairs.clone().into_iter().collect(),
                }
                .encode_to_vec()
            }),
        ],
        "typed" => vec![
            ("checked", |s| typed_checked(s.typed.clone())),
            ("append", |s| append_typed(s.typed.clone())),
            ("adopt", |s| serialize(s.typed.clone().into())),
        ],
        _ => panic!("unknown source"),
    }
}
fn verify() {
    for n in [0, 1, 8, 64, 512] {
        for width in [8, 96] {
            let input = Inputs::new(n, width);
            for kind in ["map", "pairs", "typed"] {
                let mut native_wire = None;
                for (label, op) in routes(kind) {
                    let encoded = op(&input);
                    let reference = peer::Headers::decode(encoded.as_slice()).unwrap();
                    assert_eq!(reference.h, input.map);
                    assert_eq!(native::Headers::parse(&encoded).unwrap().h().len(), n);
                    if label != "prost" {
                        if let Some(prior) = &native_wire {
                            assert_eq!(prior, &encoded);
                        } else {
                            native_wire = Some(encoded);
                        }
                    }
                }
            }
        }
    }
    let mut raw = Pairs::with_capacity(1024);
    for (k, v) in [("z", "old"), ("a", "one"), ("z", "new")] {
        raw.push((k.into(), v.into()));
    }
    let initial = raw.as_ptr();
    let adopted = Map::from(raw);
    assert_eq!(adopted.pairs().as_ptr(), initial);
    let mut msg = native::Headers::new();
    msg.set_h(adopted);
    assert_eq!(msg.h().get("z").unwrap().as_bytes(), b"new");
    assert!(msg.h_mut().remove("z"));
    assert_eq!(msg.h().get("z").unwrap().as_bytes(), b"old");
    println!(
        "three logical pairs retained the source allocation (1024 slots of {} bytes)",
        std::mem::size_of::<(LazyStr, LazyStr)>()
    );
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args[1] == "verify" {
        verify();
        return;
    }
    let s = Inputs::new(args[2].parse().unwrap(), args[3].parse().unwrap());
    let input_n = args[4].parse().unwrap();
    let block: usize = args[5].parse().unwrap();
    let mut operations = routes(&args[1]);
    let n = operations.len();
    operations.rotate_left(block % n);
    if block >= n {
        operations.reverse();
    }
    for (route, op) in operations {
        for _ in 0..6 {
            black_box(op(black_box(&s)));
        }
        #[cfg(feature = "allocations")]
        count::start();
        let start = cpu_ns();
        let mut total = 0;
        for _ in 0..input_n {
            total += black_box(op(black_box(&s))).len();
        }
        let elapsed = cpu_ns() - start;
        #[cfg(feature = "allocations")]
        let (calls, bytes) = count::stop();
        #[cfg(not(feature = "allocations"))]
        let (calls, bytes) = (0, 0);
        println!("{route},{elapsed},{calls},{bytes},{total}");
    }
}
