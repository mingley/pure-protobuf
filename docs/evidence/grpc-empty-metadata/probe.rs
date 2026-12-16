use pbrs_grpc::{Metadata, Request, Response};
use std::hint::black_box;

// Include application keys sharing an initial byte with each reserved family.
const USER: [&str; 16] = [
    "client-id",
    "Connection-Id",
    "Traceparent",
    "TEst",
    "HOST-ID",
    "Keep",
    "proxy",
    "User-Agent",
    "grpc",
    "Grpcx",
    "authorization",
    "Request-Id",
    "Baggage",
    "tenant-id",
    "X-KEY",
    "x-fingerprint",
];
const RESERVED: [&str; 16] = [
    ":path",
    "Content-Type",
    "TE",
    "Host",
    "Connection",
    "Proxy-Connection",
    "Content-Length",
    "Keep-Alive",
    "Transfer-Encoding",
    "Upgrade",
    "grpc-status",
    "grpc-encoding",
    "grpc-accept-encoding",
    "grpc-timeout",
    "Grpc-Message",
    "grpc-status-details-bin",
];

#[inline(never)]
fn metadata_window(kind: &str, n: usize, empty: &Metadata, populated: &Metadata) {
    macro_rules! repeat {
        ($expr:expr) => {
            for _ in 0..n {
                let _ = black_box($expr);
            }
        };
    }
    match kind {
        "new" => repeat!(Metadata::new()),
        "clone" => repeat!(black_box(empty).clone()),
        "is_empty" => repeat!(black_box(empty).is_empty()),
        "empty_get" => repeat!(black_box(empty).get("x-key")),
        "request" => repeat!(Request::new(black_box(123u32))),
        "response" => repeat!(Response::new(black_box(123u32))),
        "insert" => repeat!({
            let mut m = Metadata::new();
            m.insert("x-key", black_box("value")).unwrap();
            m
        }),
        "copy_get" => repeat!({
            let copy = black_box(populated).clone();
            assert_eq!(copy.get("x-key"), Some("value"));
            copy
        }),
        "copy_edit" => repeat!({
            let mut m = black_box(empty).clone();
            m.insert("x-key", black_box("value")).unwrap();
            m
        }),
        "mixed" | "reserved" => {
            let keys = if kind == "mixed" { &USER } else { &RESERVED };
            for i in 0..n {
                let _ = black_box(black_box(populated).get(black_box(keys[i % keys.len()])));
            }
        }
        "get" => repeat!(black_box(populated).get("x-key")),
        "present" => repeat!(black_box(populated).is_empty()),
        "binary" => repeat!(black_box(populated).get_bin("x-data-bin")),
        "set" => repeat!({
            let mut m = black_box(populated).clone();
            m.set("x-key", black_box("next")).unwrap();
            m
        }),
        _ => panic!("unknown operation"),
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let n = args[2].parse().unwrap();
    let empty = Metadata::new();
    let mut populated = Metadata::new();
    populated.insert("x-key", "value").unwrap();
    populated.insert_bin("x-data-bin", [0, 9, 255]).unwrap();
    assert_eq!(populated.get("X-Key"), Some("value"));
    assert_eq!(
        populated.get_bin("x-data-bin").as_deref(),
        Some(&[0, 9, 255][..])
    );
    assert!(empty.is_empty());
    assert!(!populated.is_empty());
    assert!(empty.get("x-key").is_none());
    assert!(Response::new(123u32).trailers().is_empty());
    if matches!(args[1].as_str(), "mixed" | "reserved") {
        for name in USER {
            populated.set(name, "value").unwrap();
            assert_eq!(populated.get(name), Some("value"));
        }
        for name in RESERVED {
            assert!(populated.get(name).is_none());
        }
    }
    if args.len() == 3 {
        metadata_window(&args[1], 2000, &empty, &populated);
    }
    let wall = std::time::Instant::now();
    let start = cpu_ns();
    #[cfg(feature = "allocation-counts")]
    count::start();
    metadata_window(&args[1], n, &empty, &populated);
    #[cfg(feature = "allocation-counts")]
    let alloc = count::stop();
    let cpu = cpu_ns() - start;
    let elapsed = wall.elapsed().as_nanos();
    assert_eq!(populated.get("X-key"), Some("value"));
    assert!(empty.is_empty());
    #[cfg(not(feature = "allocation-counts"))]
    let alloc = (0, 0);
    println!(
        "{} {} {cpu} {elapsed} {} {}",
        alloc.0,
        alloc.1,
        size_of::<Metadata>(),
        size_of::<Response<u32>>()
    );
}
