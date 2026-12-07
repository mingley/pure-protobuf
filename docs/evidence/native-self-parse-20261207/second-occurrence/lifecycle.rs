use bytes::Bytes;
use pbrs::{
    Parse, Serialize,
    rt::{MergeBytes, Wire},
};
use prost::Message;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod native {
    include!("../src/codec_cases.rs");
}
#[allow(dead_code, clippy::all)]
mod peer {
    include!(concat!(env!("OUT_DIR"), "/cases.rs"));
}

include!("../src/common.rs");

const DUPLICATE: [u8; 10] = [8, 1, 18, 2, 8, 4, 18, 2, 8, 3];
const SINGLE: [u8; 6] = [8, 1, 18, 2, 8, 4];

fn trait_merge(source: &Wire) -> native::Node {
    let mut message = native::Node::new();
    MergeBytes::merge_prevalidated(&mut message, source, &mut 0, 0, true, None).unwrap();
    message
}

fn bare_merge(source: &Wire) -> (native::Node, Option<Wire>) {
    let mut message = native::Node::new();
    let mut backing = None;
    message
        .__pbrs_merge_prevalidated(source.as_slice(), &mut backing, &mut 0, 0, true, None)
        .unwrap();
    (message, backing)
}

fn len_message(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![tag];
    prost::encoding::encode_varint(payload.len() as u64, &mut bytes);
    bytes.extend_from_slice(payload);
    bytes
}

fn check() {
    for (frame, child_n) in [(&DUPLICATE[..], 3), (&SINGLE[..], 4)] {
        let expected = peer::Node::decode(frame).unwrap();
        assert_eq!(expected.child.as_ref().unwrap().n, child_n);
        for m in [
            native::Node::parse(frame).unwrap(),
            native::Node::parse_bytes(Bytes::copy_from_slice(frame)).unwrap(),
        ] {
            assert_eq!((m.n(), m.child().n()), (1, child_n));
            assert_eq!(
                peer::Node::decode(m.serialize().unwrap().as_slice()).unwrap(),
                expected
            );
        }
    }
    let mut payload = vec![8, 4];
    payload.extend(len_message(26, &vec![3; pbrs::rt::SHARED_SEND_THRESHOLD]));
    let frame = len_message(18, &payload);
    let owner = Wire::from_bytes(Bytes::copy_from_slice(&frame));
    native::Node::validate_inner(&owner, &mut 0, 0).unwrap();
    let reused = trait_merge(&owner);
    let (copied, backing) = bare_merge(&owner);
    assert_eq!(reused.serialize().unwrap(), frame);
    assert_eq!(copied.serialize().unwrap(), frame);
    assert_eq!(reused.child().n(), copied.child().n());
    assert_eq!(reused.shared_bytes_len(), payload.len());
    assert_eq!(copied.shared_bytes_len(), 0);
    assert!(!backing.unwrap().is_shared());
    assert!(native::Node::parse(&[18, 4, 8, 4, 26, 1]).is_err());
    let mut partial = native::Node::parse(&[18, 4, 8, 4, 24, 7]).unwrap();
    assert!(pbrs::ClearAndParse::merge_from_bytes(&mut partial, &[18, 4, 8, 9, 18, 1]).is_err());
    assert_eq!(partial.serialize().unwrap(), [18, 4, 8, 9, 24, 7]);
}

fn row(label: &str, iterations: usize, elapsed: u128) {
    println!("{label}\t{iterations}\t{elapsed}");
}

fn measure<T>(label: &str, iterations: usize, mut operation: impl FnMut() -> T) {
    for _ in 0..(iterations / 10).max(1) {
        black_box(operation());
    }
    let start = cpu_ns();
    for _ in 0..iterations {
        black_box(operation());
    }
    row(label, iterations, cpu_ns() - start);
}

fn stages<T>(label: &str, batch: usize, iterations: usize, parse: impl Fn() -> T) {
    measure(&format!("{label}.whole"), iterations, &parse);
    let mut messages = Vec::with_capacity(batch);
    let samples = iterations / batch;
    let mut fill = 0;
    let mut drop_time = 0;
    for _ in 0..samples {
        let before = cpu_ns();
        for _ in 0..batch {
            messages.push(black_box(parse()));
        }
        black_box(&messages);
        let middle = cpu_ns();
        messages.clear();
        let end = cpu_ns();
        fill += middle - before;
        drop_time += end - middle;
    }
    row(&format!("{label}.fill{batch}"), samples * batch, fill);
    row(&format!("{label}.drop{batch}"), samples * batch, drop_time);
}

fn main() {
    check();
    let Some(input) = std::env::args().nth(1) else {
        println!(
            "wire/partial-state controls passed; nested shared bytes 32774 vs 0 when backing omitted"
        );
        return;
    };
    let iterations: usize = input.parse().unwrap();
    let batch = 32;
    for (kind, frame) in [("duplicate", &DUPLICATE[..]), ("single", &SINGLE[..])] {
        let input = Bytes::copy_from_slice(frame);
        stages(&format!("{kind}.slice"), batch, iterations, || {
            native::Node::parse(black_box(frame)).unwrap()
        });
        stages(&format!("{kind}.shared"), batch, iterations, || {
            native::Node::parse_bytes(black_box(input.clone())).unwrap()
        });
        stages(&format!("{kind}.prost-slice"), batch, iterations, || {
            peer::Node::decode(black_box(frame)).unwrap()
        });
        stages(&format!("{kind}.prost-shared"), batch, iterations, || {
            peer::Node::decode(black_box(input.clone())).unwrap()
        });
    }
    for (kind, shared) in [("private", false), ("shared", true)] {
        let input = Bytes::copy_from_slice(&DUPLICATE);
        let make_parent = || {
            if shared {
                Wire::from_bytes(black_box(input.clone()))
            } else {
                Wire::from_slice(black_box(&DUPLICATE))
            }
        };
        let parent = make_parent();
        let child = parent.window(4, 6);
        assert_eq!(child.as_slice(), [8, 4]);
        native::Node::validate_inner(&child, &mut 0, 0).unwrap();
        let (direct, backing) = bare_merge(&child);
        assert!(backing.is_none());
        assert_eq!(direct.serialize().unwrap(), [8, 4]);
        assert_eq!(trait_merge(&child).serialize().unwrap(), [8, 4]);
        measure(&format!("{kind}.parent-make-drop"), iterations, make_parent);
        measure(&format!("{kind}.child-clone-drop"), iterations, || {
            black_box(&child).clone()
        });
        measure(&format!("{kind}.child-window-drop"), iterations, || {
            black_box(&parent).window(4, 6)
        });
        measure(&format!("{kind}.first-trait"), iterations, || {
            trait_merge(black_box(&child))
        });
        measure(&format!("{kind}.first-bare"), iterations, || {
            bare_merge(black_box(&child)).0
        });
    }
    stages("clock-control", batch, iterations, || black_box(1_u64));
}
