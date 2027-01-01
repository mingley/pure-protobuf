#[cfg(feature = "google")]
extern crate google as protobuf;

mod timing;
use protobuf::{Parse, Serialize};
use std::hint::black_box;
use timing::measure;

#[allow(nonstandard_style, unused, clippy::wrong_self_convention)]
mod generated {
    include!(env!("BATCH_RS"));
}
use generated::Batch;

fn clear_first(msg: &mut Batch) {
    msg.values_mut().set(0, b"");
}

#[cfg(feature = "count")]
mod count;

fn scan(msg: &Batch) -> u64 {
    let bytes = |v: &[u8]| v.len() as u64 + v.iter().map(|&b| b as u64).sum::<u64>();
    let mut sum = bytes(msg.single());
    for value in msg.values() {
        sum += 1 + bytes(value);
    }
    for label in msg.labels() {
        sum += 1 + bytes(label.as_bytes());
    }
    sum
}

#[allow(
    clippy::disallowed_methods,
    reason = "Synchronous CLI loads fixtures before measurement"
)]
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let wire = std::fs::read(&args[2]).unwrap();
    let expected = std::fs::read(&args[3]).unwrap();
    let n = args[4].parse().unwrap();
    let checksum: u64 = args[5].parse().unwrap();
    let source = Batch::parse(&wire).unwrap();
    for value in [&source, &source.clone()] {
        #[cfg(not(feature = "google"))]
        assert_eq!(value.serialized_len(), expected.len());
        // A kernel may write fields in the order in which they came.
        let out = value.serialize().unwrap();
        assert!(out == expected || out == wire, "other bytes than expected");
        assert_eq!(scan(value), checksum);
    }
    // Use a fresh, unvisited source so validation cannot warm a lazy field.
    let source = Batch::parse(&wire).unwrap();
    let parse = || Batch::parse(black_box(wire.as_slice())).unwrap();
    let copy = || black_box(&source).clone();
    match args[1].as_str() {
        "parse" => measure(n, || {
            black_box(&parse());
        }),
        "parse_edit" => {
            let mut check = parse();
            clear_first(&mut check);
            assert_eq!(check.serialize().unwrap(), std::fs::read(&args[6]).unwrap());
            measure(n, || {
                let mut msg = parse();
                clear_first(&mut msg);
                black_box(&msg);
            })
        }
        "clone" => measure(n, || {
            black_box(&copy());
        }),
        "scan" => measure(n, || {
            black_box(scan(black_box(&source)));
        }),
        "parse_scan" => measure(n, || {
            black_box(scan(&parse()));
        }),
        "clone_scan" => measure(n, || {
            black_box(scan(&copy()));
        }),
        "encode" => measure(n, || {
            black_box(black_box(&source).serialize().unwrap());
        }),
        _ => panic!("unknown operation"),
    }
}
