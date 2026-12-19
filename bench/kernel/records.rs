#[cfg(feature = "google")]
extern crate google as protobuf;

mod timing;
use protobuf::{Parse, Serialize};
use std::hint::black_box;
use timing::measure;

macro_rules! schema {
    ($name:ident, $file:literal) => {
        #[allow(
            nonstandard_style,
            unused,
            clippy::all,
            reason = "Generated Rust bindings"
        )]
        mod $name {
            include!(concat!(env!("RECORDS"), "/", $file, "/generated.rs"));
        }
    };
}
schema!(gm1_proto2, "message1_proto2/benchmarks");
schema!(gm1_proto3, "message1_proto3/benchmarks");
schema!(gm2, "message2/benchmarks");
schema!(grpc, "src/proto/grpc/testing");

#[cfg(feature = "count")]
mod count;

// Preallocate the owner vector so its capacity stays outside each delta.
// Keep independent parses live together, then materialize those same owners.
#[cfg(all(feature = "count", feature = "native"))]
fn held<T>(n: usize, parse: impl Fn() -> T, take_mut: fn(&mut T)) {
    let mut values = Vec::with_capacity(n);
    let start = count::live_bytes();
    values.extend((0..n).map(|_| parse()));
    let parsed = count::live_bytes() - start;
    for value in &mut values {
        take_mut(value);
    }
    let mutable = count::live_bytes() - start;
    values.clear();
    let dropped = count::live_bytes() - start;
    println!("{} {parsed} {mutable} {dropped}", size_of::<T>());
}

fn bench<T: Parse + Clone + Serialize>(
    op: &str,
    wire: &[u8],
    n: usize,
    equal: fn(&T, &T) -> bool,
    take_mut: fn(&mut T),
    read: fn(&T) -> &[u8],
    has_maps: bool,
) {
    let parse = || T::parse(black_box(wire)).unwrap();
    let mutable = |mut value: T| {
        take_mut(&mut value);
        value
    };
    // Check both read-only forwarding and encoding after mutable access.
    // Each timed operation starts with fresh, unvisited input below.
    {
        let fresh = parse();
        let tree = mutable(parse());
        for value in [&fresh, &fresh.clone(), &tree, &mutable(tree.clone())] {
            let encoded = value.serialize().unwrap();
            if has_maps {
                // ORCA maps can change key order when re-encoded.
                assert_eq!(encoded.len(), wire.len());
                assert!(equal(&tree, &T::parse(&encoded).unwrap()));
            } else {
                assert_eq!(encoded, wire);
            }
            assert_eq!(read(value), read(&tree));
        }
    }
    #[cfg(all(feature = "count", feature = "native"))]
    if op == "hold" {
        return held(n, parse, take_mut);
    }
    let source = match op {
        "parse_eq" | "clone_eq" | "clone_tree" | "encode_tree" => mutable(parse()),
        _ => parse(),
    };
    let copy = || black_box(&source).clone();
    let checksum = |message: &T| {
        let bytes = read(message);
        bytes.len() as u64 + bytes.iter().map(|&b| u64::from(b)).sum::<u64>()
    };
    match op {
        "parse" => measure(n, || {
            black_box(&parse());
        }),
        "clone" => measure(n, || {
            black_box(&copy());
        }),
        "parse_read" => measure(n, || {
            black_box(checksum(&parse()));
        }),
        "clone_read" => measure(n, || {
            black_box(checksum(&copy()));
        }),
        "parse_tree" => measure(n, || {
            black_box(&mutable(parse()));
        }),
        "clone_tree" => measure(n, || {
            black_box(&mutable(copy()));
        }),
        "parse_eq" => measure(n, || {
            assert!(equal(&mutable(parse()), black_box(&source)));
        }),
        "clone_eq" => measure(n, || {
            assert!(equal(&mutable(copy()), black_box(&source)));
        }),
        "parse_view" => measure(n, || {
            assert!(equal(&parse(), black_box(&source)));
        }),
        "clone_view" => measure(n, || {
            assert!(equal(&copy(), black_box(&source)));
        }),
        "encode" | "encode_tree" => measure(n, || {
            black_box(black_box(&source).serialize().unwrap());
        }),
        "forward" => measure(n, || {
            black_box(parse().serialize().unwrap());
        }),
        _ => panic!("unknown operation"),
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "Synchronous benchmark reads fixtures before timing"
)]
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let wire = std::fs::read(&args[3]).unwrap();
    let n = args[4].parse().unwrap();
    macro_rules! run {
        ($msg:ty, $read:expr) => {
            bench::<$msg>(
                &args[2],
                &wire,
                n,
                |a, b| protobuf::message_eq(&a.as_view(), &b.as_view()),
                // Mutable access builds the editable representation. Read-only
                // equality may reuse verified bytes. Both are timed separately.
                |message| {
                    black_box(message.as_mut());
                },
                $read,
                args[1] == "request",
            )
        };
    }
    match args[1].as_str() {
        "gm1_proto2" => run!(gm1_proto2::GoogleMessage1, |m| m.field1().as_bytes()),
        "gm1_proto3" => run!(gm1_proto3::GoogleMessage1, |m| m.field1().as_bytes()),
        "gm2" => run!(gm2::GoogleMessage2, |m| m.field1().as_bytes()),
        "request" => run!(grpc::SimpleRequest, |m| m.payload().body()),
        "response" => run!(grpc::SimpleResponse, |m| m.payload().body()),
        _ => panic!("unknown schema"),
    }
}
