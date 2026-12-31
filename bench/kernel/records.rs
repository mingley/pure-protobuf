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
    edits: [fn(&mut T); 3],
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
    let edited = |edit: fn(&mut T)| {
        let mut value = parse();
        edit(&mut value);
        value.serialize().unwrap()
    };
    // An edit has to survive the round trip and match the same edit of a
    // message whose fields are all in memory.
    for edit in edits {
        let bytes = edited(edit);
        let mut tree = mutable(parse());
        edit(&mut tree);
        assert_ne!(bytes, wire);
        assert!(equal(&tree, &T::parse(&bytes).unwrap()));
    }
    match op {
        "edit" => measure(n, || {
            black_box(edited(edits[0]));
        }),
        "edit_child" => measure(n, || {
            black_box(edited(edits[1]));
        }),
        "edit_all" => measure(n, || {
            black_box(edited(edits[2]));
        }),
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
        _ => mixed(op, n, &|full: bool| {
            black_box(if full {
                edited(edits[2])
            } else {
                parse().serialize().unwrap()
            });
        }),
    }
}

/// `mix-ORDER-PERCENT-THREADS` forwards messages and changes every part of
/// some, in an even or random order or in bursts. Each thread does all of the work.
#[cfg(not(feature = "count"))]
fn mixed(op: &str, n: usize, work: &(impl Fn(bool) + Sync)) {
    let parts: Vec<_> = op.split('-').collect();
    let [_, order, percent, threads] = parts[..] else {
        panic!("unknown operation");
    };
    let percent: usize = percent.parse().unwrap();
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let full: Vec<bool> = (0..4000)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            match order {
                "even" => (i + 1) * percent / 100 > i * percent / 100,
                // Runs of 100 messages, each of one kind or the other.
                "burst" => i / 100 * percent / 100 < (i / 100 + 1) * percent / 100,
                "random" => ((state >> 32) % 100) < percent as u64,
                _ => panic!("unknown order"),
            }
        })
        .collect();
    timing::measure_threads(n, threads.parse().unwrap(), |i| work(full[i % full.len()]));
}

#[cfg(feature = "count")]
fn mixed(_: &str, _: usize, _: &(impl Fn(bool) + Sync)) {
    panic!("unknown operation");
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
        ($msg:ty, $child:expr, $edit:expr, $edit_child:expr, $edit_all:expr, $read:expr) => {
            bench::<$msg>(
                &args[2],
                &wire,
                n,
                |a, b| protobuf::message_eq(&a.as_view(), &b.as_view()),
                // Read a nested field after mutable access. A kernel may
                // still read it from verified bytes, so `edit_all` changes
                // every message and list. All of them are timed separately.
                |message| {
                    black_box(message.as_mut());
                    black_box($child(message));
                },
                [$edit, $edit_child, $edit_all],
                $read,
                args[1] == "request",
            )
        };
    }
    match args[1].as_str() {
        "gm1_proto2" => run!(
            gm1_proto2::GoogleMessage1,
            |m: &mut gm1_proto2::GoogleMessage1| m.field15().field1(),
            |m| m.set_field2(7),
            |m| m.field15_mut().set_field1(7),
            |m| {
                m.set_field2(7);
                m.set_field3(7);
                m.set_field6(7);
                m.set_field16(7);
                m.set_field29(7);
                m.set_field60(7);
                m.set_field67(7);
                m.set_field100(7);
                m.set_field130(7);
                m.field5_mut().push(7);
                m.field15_mut().set_field1(7);
            },
            |m| m.field1().as_bytes()
        ),
        "gm1_proto3" => run!(
            gm1_proto3::GoogleMessage1,
            |m: &mut gm1_proto3::GoogleMessage1| m.field15().field1(),
            |m| m.set_field2(7),
            |m| m.field15_mut().set_field1(7),
            |m| {
                m.set_field2(7);
                m.set_field3(7);
                m.set_field6(7);
                m.set_field16(7);
                m.set_field29(7);
                m.set_field60(7);
                m.set_field67(7);
                m.set_field100(7);
                m.set_field130(7);
                m.field5_mut().push(7);
                m.field15_mut().set_field1(7);
            },
            |m| m.field1().as_bytes()
        ),
        "gm2" => run!(
            gm2::GoogleMessage2,
            |m: &mut gm2::GoogleMessage2| m.group1().len(),
            |m| m.set_field3(7),
            |m| {
                let mut group = gm2::google_message2::Group1::new();
                group.set_field11(7.0);
                group.set_field15(7);
                m.group1_mut().push(group);
            },
            |m| {
                m.set_field3(7);
                m.set_field4(7);
                m.set_field30(7);
                m.set_field21(7);
                m.set_field71(7);
                m.set_field109(7);
                m.set_field210(7);
                m.set_field211(7);
                m.set_field212(7);
                m.field127_mut().push("edited");
                m.field128_mut().push("edited");
                m.field130_mut().push(7);
                for i in 0..m.group1().len() {
                    let mut groups = m.group1_mut();
                    let mut group = groups.get_mut(i).unwrap();
                    group.set_field11(7.0);
                    group.field31_mut().set_field11(7);
                }
            },
            |m| m.field1().as_bytes()
        ),
        "request" => run!(
            grpc::SimpleRequest,
            |m: &mut grpc::SimpleRequest| m.payload().body().len(),
            |m| m.set_response_size(7),
            |m| m.payload_mut().set_body(b"edited"),
            |m| {
                m.set_response_size(7);
                m.set_fill_username(true);
                m.set_fill_oauth_scope(true);
                m.set_fill_server_id(true);
                m.set_fill_grpclb_route_type(true);
                m.payload_mut().set_body(b"edited");
                m.response_compressed_mut().set_value(true);
                m.response_status_mut().set_code(7);
                m.expect_compressed_mut().set_value(true);
                m.orca_per_query_report_mut().set_cpu_utilization(7.0);
            },
            |m| m.payload().body()
        ),
        "response" => run!(
            grpc::SimpleResponse,
            |m: &mut grpc::SimpleResponse| m.payload().body().len(),
            |m| m.set_username("edited"),
            |m| m.payload_mut().set_body(b"edited"),
            |m| {
                m.payload_mut().set_body(b"edited");
                m.set_username("edited");
                m.set_oauth_scope("edited");
                m.set_server_id("edited");
                m.set_hostname("edited");
            },
            |m| m.payload().body()
        ),
        _ => panic!("unknown schema"),
    }
}
