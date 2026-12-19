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

fn bench<T: Parse + Clone + Serialize>(
    op: &str,
    wire: &[u8],
    n: usize,
    equal: fn(&T, &T) -> bool,
    has_maps: bool,
) {
    let parse = || T::parse(black_box(wire)).unwrap();
    let source = parse();
    for value in [&source, &source.clone()] {
        let encoded = value.serialize().unwrap();
        if has_maps {
            // C upb can reorder the ORCA maps. Require the same keys, values
            // and output length even when the byte order differs.
            assert_eq!(encoded.len(), wire.len());
            assert!(equal(&source, &T::parse(&encoded).unwrap()));
        } else {
            assert_eq!(encoded, wire);
        }
    }
    let source = parse();
    match op {
        "parse" => measure(n, || {
            black_box(&parse());
        }),
        "clone" => measure(n, || {
            black_box(&black_box(&source).clone());
        }),
        "parse_eq" => measure(n, || {
            assert!(equal(&parse(), black_box(&source)));
        }),
        "clone_eq" => measure(n, || {
            assert!(equal(&black_box(&source).clone(), black_box(&source)));
        }),
        "encode" => measure(n, || {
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
        ($msg:ty) => {
            bench::<$msg>(
                &args[2],
                &wire,
                n,
                protobuf::message_eq,
                args[1] == "request",
            )
        };
    }
    match args[1].as_str() {
        "gm1_proto2" => run!(gm1_proto2::GoogleMessage1),
        "gm1_proto3" => run!(gm1_proto3::GoogleMessage1),
        "gm2" => run!(gm2::GoogleMessage2),
        "request" => run!(grpc::SimpleRequest),
        "response" => run!(grpc::SimpleResponse),
        _ => panic!("unknown schema"),
    }
}
