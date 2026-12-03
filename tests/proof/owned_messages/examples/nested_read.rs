//! Borrowed-slice decode followed by a root read or complete traversal.
use pbrs::{Parse, Serialize};
use prost::Message;
use std::hint::black_box;
use std::time::Instant;

mod lazy {
    #![allow(dead_code, unused)]
    include!(concat!(env!("OUT_DIR"), "/default/strict.rs"));
}
mod owned {
    #![allow(dead_code, unused)]
    include!(concat!(env!("OUT_DIR"), "/owned/strict.rs"));
}
mod reference {
    #![allow(dead_code)]
    include!(concat!(env!("OUT_DIR"), "/reference/strict.rs"));
}

fn tree(depth: i32) -> reference::CompactNode {
    reference::CompactNode {
        n: depth,
        child: (depth > 1).then(|| Box::new(tree(depth - 1))),
    }
}

macro_rules! reader {
    ($name:ident, $module:ident) => {
        fn $name(wire: &[u8], full: bool) -> u64 {
            let message = $module::CompactNode::parse(wire).unwrap();
            let mut node = black_box(&message);
            let mut sum = node.n() as u64;
            if full {
                while node.has_child() {
                    node = node.child();
                    sum += node.n() as u64;
                }
            }
            sum
        }
    };
}
reader!(read_lazy, lazy);
reader!(read_owned, owned);

fn read_prost(wire: &[u8], full: bool) -> u64 {
    let message = reference::CompactNode::decode(wire).unwrap();
    let mut node = black_box(&message);
    let mut sum = node.n as u64;
    if full {
        while let Some(child) = node.child.as_deref() {
            node = child;
            sum += node.n as u64;
        }
    }
    sum
}

type Reader = fn(&[u8], bool) -> u64;

fn batch(reader: Reader, wire: &[u8], full: bool, iterations: u64) -> u64 {
    (0..iterations)
        .map(|_| black_box(reader(black_box(wire), full)))
        .sum()
}

fn main() {
    const ORDER: [[usize; 3]; 6] = [
        [0, 1, 2],
        [2, 1, 0],
        [1, 2, 0],
        [0, 2, 1],
        [2, 0, 1],
        [1, 0, 2],
    ];
    const READERS: [(&str, Reader); 3] = [
        ("default", read_lazy),
        ("owned", read_owned),
        ("prost", read_prost),
    ];
    const ITERATIONS: u64 = 300_000;
    println!("block,depth,wire_bytes,read,position,implementation,iterations,elapsed_ns,checksum");
    for (block, order) in ORDER.iter().enumerate() {
        for depth in [1, 4, 8] {
            let expected = tree(depth);
            let wire = expected.encode_to_vec();
            assert_eq!(
                lazy::CompactNode::parse(&wire)
                    .unwrap()
                    .serialize()
                    .unwrap(),
                wire
            );
            assert_eq!(
                owned::CompactNode::parse(&wire)
                    .unwrap()
                    .serialize()
                    .unwrap(),
                wire
            );
            for full in [false, true] {
                let expected_sum = if full { depth * (depth + 1) / 2 } else { depth } as u64;
                let operation = if full { "full" } else { "root" };
                for (position, index) in order.iter().enumerate() {
                    let (name, reader) = READERS[*index];
                    assert_eq!(batch(reader, &wire, full, 4096), 4096 * expected_sum);
                    let start = Instant::now();
                    let checksum = batch(reader, &wire, full, ITERATIONS);
                    let elapsed_ns = start.elapsed().as_nanos();
                    assert_eq!(checksum, expected_sum * ITERATIONS);
                    println!(
                        "{block},{depth},{},{operation},{position},{name},{ITERATIONS},{elapsed_ns},{checksum}",
                        wire.len()
                    );
                }
            }
        }
    }
}
