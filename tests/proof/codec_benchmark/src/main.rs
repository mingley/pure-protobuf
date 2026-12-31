//! Diagnostic same-schema comparison. Not a world ranking.
use pbrs::{Parse, Serialize};
use prost::Message;
use std::hint::black_box;

#[allow(dead_code, unused, nonstandard_style, clippy::all)]
mod p {
    include!(concat!(env!("OUT_DIR"), "/pbrs/codec_cases.rs"));
    pub mod packed {
        include!(concat!(env!("OUT_DIR"), "/pbrs/packed.rs"));
    }
    pub mod records {
        include!(concat!(env!("OUT_DIR"), "/pbrs/records.rs"));
    }
}
use p as cases;
#[allow(dead_code, clippy::all)]
mod r {
    include!(concat!(env!("OUT_DIR"), "/prost/cases.rs"));
    pub mod packed {
        include!(concat!(env!("OUT_DIR"), "/prost/packed.rs"));
    }
    pub mod cases {
        pub use super::{Meta, Rpc};
    }
    pub mod records {
        include!(concat!(env!("OUT_DIR"), "/prost/records.rs"));
    }
}

#[cfg(feature = "allocations")]
mod count {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    pub static ENABLED: AtomicBool = AtomicBool::new(false);
    pub static CALLS: AtomicU64 = AtomicU64::new(0);
    pub static BYTES: AtomicU64 = AtomicU64::new(0);
    pub struct Alloc;
    unsafe impl GlobalAlloc for Alloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { System.alloc(layout) };
            if !ptr.is_null() && ENABLED.load(Ordering::Relaxed) {
                CALLS.fetch_add(1, Ordering::Relaxed);
                BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
            }
            ptr
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { System.alloc_zeroed(layout) };
            if !ptr.is_null() && ENABLED.load(Ordering::Relaxed) {
                CALLS.fetch_add(1, Ordering::Relaxed);
                BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
            }
            ptr
        }
        unsafe fn realloc(&self, ptr: *mut u8, old: Layout, new: usize) -> *mut u8 {
            let result = unsafe { System.realloc(ptr, old, new) };
            if !result.is_null() && ENABLED.load(Ordering::Relaxed) {
                CALLS.fetch_add(1, Ordering::Relaxed);
                BYTES.fetch_add(new as u64, Ordering::Relaxed);
            }
            result
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }
    pub fn start() {
        CALLS.store(0, Ordering::SeqCst);
        BYTES.store(0, Ordering::SeqCst);
        ENABLED.store(true, Ordering::SeqCst);
    }
    pub fn stop() -> (u64, u64) {
        ENABLED.store(false, Ordering::SeqCst);
        (CALLS.load(Ordering::SeqCst), BYTES.load(Ordering::SeqCst))
    }
}
#[cfg(feature = "allocations")]
#[global_allocator]
static ALLOC: count::Alloc = count::Alloc;

fn cpu_ns() -> u128 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid timespec out pointer and PROCESS_CPUTIME_ID is read-only.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) },
        0
    );
    ts.tv_sec as u128 * 1_000_000_000 + ts.tv_nsec as u128
}
fn sum(bytes: &[u8]) -> u64 {
    bytes.iter().map(|&b| u64::from(b)).sum()
}
fn hash(bytes: &[u8]) -> String {
    format!(
        "{:016x}",
        bytes
            .iter()
            .fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(*b))
                .wrapping_mul(0x100000001b3))
    )
}
// Canonicalize repeated map entries without changing their semantics. All
// other bytes remain identical; the fixture has no duplicate map keys.
fn sorted_map_wire(wire: &[u8]) -> Vec<u8> {
    fn varint(wire: &[u8], pos: &mut usize) -> u64 {
        let mut value = 0;
        for shift in (0..70).step_by(7) {
            let byte = wire[*pos];
            *pos += 1;
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return value;
            }
        }
        panic!("malformed generated fixture");
    }
    let mut fields = Vec::new();
    let mut maps = Vec::new();
    let mut pos = 0;
    while pos < wire.len() {
        let start = pos;
        let tag = varint(wire, &mut pos);
        match tag & 7 {
            0 => {
                varint(wire, &mut pos);
            }
            1 => pos += 8,
            2 => {
                let len = varint(wire, &mut pos) as usize;
                pos += len;
            }
            5 => pos += 4,
            _ => panic!("unexpected fixture wire type"),
        }
        assert!(pos <= wire.len());
        let field = wire[start..pos].to_vec();
        if tag == 66 {
            maps.push(field);
        } else {
            fields.push(field);
        }
    }
    maps.sort();
    fields.extend(maps);
    fields.concat()
}
fn node(depth: i32) -> r::Node {
    r::Node {
        n: depth,
        child: (depth > 1).then(|| Box::new(node(depth - 1))),
    }
}
fn meta() -> r::Meta {
    r::Meta {
        id: 77,
        ts: 123456789,
        trace: "trace-1234567890".into(),
    }
}
fn touch_p_node(m: &p::Node) -> u64 {
    let mut cur = pbrs::AsView::as_view(m);
    let mut v = cur.n() as u64;
    while cur.has_child() {
        cur = cur.child();
        v += cur.n() as u64;
    }
    v
}
fn touch_r_node(m: &r::Node) -> u64 {
    let mut cur = m;
    let mut v = cur.n as u64;
    while let Some(c) = &cur.child {
        cur = c;
        v += cur.n as u64;
    }
    v
}
fn touch_p_rpc(m: &p::Rpc) -> u64 {
    m.id() as u64
        + sum(m.method().as_bytes())
        + sum(m.path().as_bytes())
        + sum(m.user().as_bytes())
        + u64::from(m.has_meta())
        + m.meta().id() as u64
        + m.meta().ts() as u64
        + sum(m.meta().trace().as_bytes())
        + m.ids().iter().map(|v| v as u64).sum::<u64>()
        + m.tags().iter().map(|v| sum(v.as_bytes())).sum::<u64>()
        + m.headers()
            .iter()
            .map(|(k, v)| sum(k.as_bytes()) + sum(v.as_bytes()))
            .sum::<u64>()
        + sum(m.extra())
}
fn touch_r_rpc(m: &r::Rpc) -> u64 {
    m.id as u64
        + sum(m.method.as_bytes())
        + sum(m.path.as_bytes())
        + sum(m.user.as_bytes())
        + m.meta.as_ref().map_or(0, |v| {
            1 + v.id as u64 + v.ts as u64 + sum(v.trace.as_bytes())
        })
        + m.ids.iter().map(|&v| v as u64).sum::<u64>()
        + m.tags.iter().map(|v| sum(v.as_bytes())).sum::<u64>()
        + m.headers
            .iter()
            .map(|(k, v)| sum(k.as_bytes()) + sum(v.as_bytes()))
            .sum::<u64>()
        + sum(&m.extra)
}
fn mixed_rpc() -> r::Rpc {
    r::Rpc {
        id: 99,
        method: "Get".into(),
        path: "/v1/items".into(),
        user: "ada".into(),
        meta: Some(meta()),
        ids: (0..8).collect(),
        tags: ["alpha", "beta", "gamma", "delta"]
            .map(String::from)
            .to_vec(),
        headers: [
            ("content-type", "application/json"),
            ("accept", "*/*"),
            ("user-agent", "probe"),
            ("host", "example"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into(),
        extra: b"extra".to_vec(),
    }
}
fn build_rpc(m: &r::Rpc) -> p::Rpc {
    let mut out = p::Rpc::new();
    out.set_id(m.id);
    out.set_method(m.method.as_str());
    out.set_path(m.path.as_str());
    out.set_user(m.user.as_str());
    if let Some(meta) = &m.meta {
        let mut child = p::Meta::new();
        child.set_id(meta.id);
        child.set_ts(meta.ts);
        child.set_trace(meta.trace.as_str());
        out.set_meta(child);
    }
    out.ids_mut().extend(m.ids.iter().copied());
    for tag in &m.tags {
        out.tags_mut().push(tag.as_str());
    }
    for (key, value) in &m.headers {
        out.headers_mut().insert(key.as_str(), value.as_str());
    }
    out.set_extra(m.extra.as_slice());
    out
}
// The suffix is an element count, or a payload size when it ends in `mib`.
fn length(case: &str) -> usize {
    let (kind, size) = case.rsplit_once('_').unwrap();
    match size.strip_suffix("mib") {
        Some(size) => size.parse::<usize>().unwrap() << 20,
        None => {
            let width = match kind {
                "fixed32" => 4,
                "fixed64" | "double" => 8,
                _ => 1,
            };
            size.parse::<usize>().unwrap() * width
        }
    }
}
// Keep the same prefix across lengths. The eight-value blocks exercise
// every encoded width of each integer type, including negative int32.
fn packed_values<T: Copy>(case: &str, block: [T; 8]) -> Vec<T> {
    let (_, count) = case.rsplit_once('_').unwrap();
    block
        .into_iter()
        .cycle()
        .take(count.parse().unwrap())
        .collect()
}

// Deterministic Fisher–Yates shuffles retain the original width histogram.
fn shuffle<T>(values: &mut [T], state: &mut u64) {
    for i in (1..values.len()).rev() {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        values.swap(i, (*state % (i as u64 + 1)) as usize);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 6, "CASE BACKEND OP ITERATIONS SAMPLES");
    let case = &args[1];
    let backend = &args[2];
    let op = &args[3];
    let iters: u64 = args[4].parse().unwrap();
    let samples: usize = args[5].parse().unwrap();
    assert!(iters > 0 && samples > 0);
    assert!(matches!(backend.as_str(), "pbrs" | "prost" | "prost-push"));
    assert!(matches!(
        op.as_str(),
        "parse_owned"
            | "read_all"
            | "round_trip"
            | "build"
            | "phase_build"
            | "phase_encode"
            | "phase_drop"
    ));
    macro_rules! measure {
        ($p:ty, $r:ty, $fixture:expr, $tp:expr, $tr:expr) => {
            run::<$p, $r, _, _, 0>(
                case,
                backend,
                op,
                iters,
                samples,
                $fixture,
                $tp,
                $tr,
                None,
                [],
            )
        };
        ($p:ty, $r:ty, $fixture:expr, $tp:expr, $tr:expr, $build:expr) => {
            run::<$p, $r, _, _, 0>(
                case,
                backend,
                op,
                iters,
                samples,
                $fixture,
                $tp,
                $tr,
                Some($build),
                [],
            )
        };
    }
    // `build` copies the values into a new message and encodes it once.
    macro_rules! values {
        ($name:ident, $values:expr, $bits:expr) => {{
            measure!(
                p::records::$name,
                r::records::$name,
                r::records::$name { values: $values },
                |m: &p::records::$name| m.values().iter().map($bits).fold(0, u64::wrapping_add),
                |m: &r::records::$name| m
                    .values
                    .iter()
                    .copied()
                    .map($bits)
                    .fold(0, u64::wrapping_add),
                |m: &r::records::$name| {
                    let mut out = p::records::$name::new();
                    out.values_mut().extend(m.values.iter().copied());
                    out
                }
            )
        }};
    }
    macro_rules! packed {
        ($p:ty, $r:ty, $fixture:expr, $tp:expr, $tr:expr) => {{
            let reference = $fixture;
            if case.starts_with("shuffled_") {
                let mut seed = 0x6a09_e667_f3bc_c909;
                let inputs = std::array::from_fn(|_| {
                    let mut fixture = reference.clone();
                    shuffle(&mut fixture.values, &mut seed);
                    let wire = fixture.encode_to_vec();
                    let native = <$p>::parse(&wire).unwrap();
                    let peer = <$r>::decode(wire.as_slice()).unwrap();
                    assert_eq!(native.serialize().unwrap(), wire);
                    assert_eq!(peer.encode_to_vec(), wire);
                    assert!(native.values().iter().eq(fixture.values.iter().copied()));
                    assert_eq!(peer, fixture);
                    wire
                });
                run::<$p, $r, _, _, 128>(
                    case, backend, op, iters, samples, reference, $tp, $tr, None, inputs,
                )
            } else {
                measure!($p, $r, reference, $tp, $tr)
            }
        }};
    }
    match case.as_str() {
        "empty" => measure!(p::Empty, r::Empty, r::Empty {}, |_| 0, |_| 0),
        "scalars" => measure!(
            p::Scalars,
            r::Scalars,
            r::Scalars {
                id: 7,
                seq: 99,
                ok: true,
                status: 1,
                ts: 123456789,
                lat: 42.5
            },
            |m: &p::Scalars| m.id() as u64
                + u64::from(m.seq())
                + u64::from(m.ok())
                + i32::from(m.status()) as u64
                + m.ts() as u64
                + m.lat().to_bits(),
            |m: &r::Scalars| m.id as u64
                + u64::from(m.seq)
                + u64::from(m.ok)
                + m.status as u64
                + m.ts as u64
                + m.lat.to_bits()
        ),
        "name_3" | "name_23" | "name_24" | "name_26" | "name_27" | "name_30" | "name_31"
        | "name_80" => {
            let name = "n".repeat(case[5..].parse().unwrap());
            measure!(
                p::Name,
                r::Name,
                r::Name { name },
                |m: &p::Name| sum(m.name().as_bytes()),
                |m: &r::Name| sum(m.name.as_bytes())
            );
        }
        "blob_1mib" | "blob_8" | "blob_32" | "blob_33" | "blob_34" | "blob_35" | "blob_4kib" => {
            let len = if case == "blob_4kib" {
                4096
            } else {
                length(case)
            };
            let payload = (0..len).map(|i| (i % 251) as u8).collect();
            measure!(
                p::Blob,
                r::Blob,
                r::Blob { payload },
                |m: &p::Blob| sum(m.payload()),
                |m: &r::Blob| sum(&m.payload)
            );
        }
        "packed_256" => measure!(
            p::Ids,
            r::Ids,
            r::Ids {
                ids: (0..256).collect()
            },
            |m: &p::Ids| m.ids().iter().map(|v| v as u64).sum(),
            |m: &r::Ids| m.ids.iter().map(|&v| v as u64).sum()
        ),
        "packed_uint64_256" | "shuffled_uint64_256" => packed!(
            p::packed::Counters,
            r::packed::Counters,
            r::packed::Counters {
                values: (0..256).collect()
            },
            |m: &p::packed::Counters| m.values().iter().sum(),
            |m: &r::packed::Counters| m.values.iter().sum()
        ),
        "shuffled_wide_8" | "shuffled_wide_256" => packed!(
            p::packed::Counters,
            r::packed::Counters,
            r::packed::Counters {
                values: packed_values(
                    case,
                    [1, 128, 1 << 14, 1 << 28, 1 << 35, 1 << 42, 1 << 49, 1 << 56]
                )
            },
            |m: &p::packed::Counters| m.values().iter().sum(),
            |m: &r::packed::Counters| m.values.iter().sum()
        ),
        "packed_sint32_256" | "shuffled_sint32_256" => packed!(
            p::packed::Deltas32,
            r::packed::Deltas32,
            r::packed::Deltas32 {
                values: (-128..128).collect()
            },
            |m: &p::packed::Deltas32| m.values().iter().sum::<i32>() as u64,
            |m: &r::packed::Deltas32| m.values.iter().sum::<i32>() as u64
        ),
        "packed_sint64_256" | "shuffled_sint64_256" => packed!(
            p::packed::Deltas64,
            r::packed::Deltas64,
            r::packed::Deltas64 {
                values: (-128..128).collect()
            },
            |m: &p::packed::Deltas64| m.values().iter().sum::<i64>() as u64,
            |m: &r::packed::Deltas64| m.values.iter().sum::<i64>() as u64
        ),
        "packed_int32_1" | "packed_int32_8" | "packed_int32_256" | "shuffled_int32_8"
        | "shuffled_int32_16" | "shuffled_int32_256" => packed!(
            p::packed::Signed32,
            r::packed::Signed32,
            r::packed::Signed32 {
                values: packed_values(case, [7, 128, 16_384, -1, 0, 1 << 21, 1 << 28, 42])
            },
            |m: &p::packed::Signed32| m.values().iter().map(i64::from).sum::<i64>() as u64,
            |m: &r::packed::Signed32| m.values.iter().copied().map(i64::from).sum::<i64>() as u64
        ),
        "packed_uint32_1"
        | "packed_uint32_8"
        | "packed_uint32_256"
        | "shuffled_uint32_8"
        | "shuffled_uint32_16"
        | "shuffled_uint32_256" => packed!(
            p::packed::Counters32,
            r::packed::Counters32,
            r::packed::Counters32 {
                values: packed_values(case, [7, 128, 16_384, u32::MAX, 0, 1 << 21, 1 << 28, 42])
            },
            |m: &p::packed::Counters32| m.values().iter().map(u64::from).sum(),
            |m: &r::packed::Counters32| m.values.iter().copied().map(u64::from).sum()
        ),
        "packed_bool_1" | "packed_bool_8" | "packed_bool_256" => measure!(
            p::packed::Flags,
            r::packed::Flags,
            r::packed::Flags {
                values: packed_values(case, [true, false, false, true, false, true, true, false])
            },
            |m: &p::packed::Flags| m.values().iter().map(u64::from).sum(),
            |m: &r::packed::Flags| m.values.iter().copied().map(u64::from).sum()
        ),
        _ if case.starts_with("fixed32_") => {
            let n = length(case) / 4;
            values!(
                Fixed32s,
                (0..n)
                    .map(|i| (i as u32).wrapping_mul(0x9e37_79b9))
                    .collect(),
                u64::from
            )
        }
        _ if case.starts_with("fixed64_") => {
            let n = length(case) / 8;
            values!(
                Fixed64s,
                (0..n)
                    .map(|i| (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
                    .collect(),
                std::convert::identity
            )
        }
        _ if case.starts_with("double_") => {
            let n = length(case) / 8;
            values!(
                Doubles,
                (0..n).map(|i| i as f64 * 0.37).collect(),
                f64::to_bits
            )
        }
        _ if case.starts_with("tags_") => {
            // Lengths from 4 to 35 bytes straddle the inline string limit.
            let tags = (0..length(case))
                .map(|i| format!("tag-{:0>1$}", i % 10, i * 7 % 32))
                .collect();
            measure!(
                p::Tags,
                r::Tags,
                r::Tags { tags },
                |m: &p::Tags| m.tags().iter().map(|v| sum(v.as_bytes())).sum::<u64>(),
                |m: &r::Tags| m.tags.iter().map(|v| sum(v.as_bytes())).sum::<u64>(),
                |m: &r::Tags| {
                    let mut out = p::Tags::new();
                    for tag in &m.tags {
                        out.tags_mut().push(tag.as_str());
                    }
                    out
                }
            )
        }
        _ if case.starts_with("chunks_") => {
            let chunks = (0..length(case))
                .map(|i| vec![i as u8; 16 + i * 37 % 240])
                .collect();
            measure!(
                p::records::Chunks,
                r::records::Chunks,
                r::records::Chunks { chunks },
                |m: &p::records::Chunks| m.chunks().iter().map(sum).sum::<u64>(),
                |m: &r::records::Chunks| m.chunks.iter().map(|v| sum(v)).sum::<u64>(),
                |m: &r::records::Chunks| {
                    let mut out = p::records::Chunks::new();
                    for chunk in &m.chunks {
                        out.chunks_mut().push(chunk.as_slice());
                    }
                    out
                }
            )
        }
        _ if case.starts_with("page_") => {
            let items = (0..length(case) as i64)
                .map(|i| r::Meta {
                    id: i * 131,
                    ts: 1_700_000_000 + i,
                    trace: format!("trace-{i:010}"),
                })
                .collect();
            measure!(
                p::records::Page,
                r::records::Page,
                r::records::Page { items },
                |m: &p::records::Page| m
                    .items()
                    .iter()
                    .map(|v| v.id() as u64 + v.ts() as u64 + sum(v.trace().as_bytes()))
                    .sum::<u64>(),
                |m: &r::records::Page| m
                    .items
                    .iter()
                    .map(|v| v.id as u64 + v.ts as u64 + sum(v.trace.as_bytes()))
                    .sum::<u64>(),
                |m: &r::records::Page| {
                    let mut out = p::records::Page::new();
                    for item in &m.items {
                        let mut child = p::Meta::new();
                        child.set_id(item.id);
                        child.set_ts(item.ts);
                        child.set_trace(item.trace.as_str());
                        out.items_mut().push(child);
                    }
                    out
                }
            )
        }
        _ if case.starts_with("orders_") => {
            let orders = (0..length(case) as i64)
                .map(|i| {
                    let mut order = mixed_rpc();
                    order.id = i;
                    // One header keeps the encoded map order fixed.
                    order.headers = [("host".into(), format!("example-{i}"))].into();
                    order
                })
                .collect();
            measure!(
                p::records::Orders,
                r::records::Orders,
                r::records::Orders { orders },
                |m: &p::records::Orders| m.orders().iter().map(|v| touch_p_rpc(&v)).sum::<u64>(),
                |m: &r::records::Orders| m.orders.iter().map(touch_r_rpc).sum::<u64>(),
                |m: &r::records::Orders| {
                    let mut out = p::records::Orders::new();
                    for order in &m.orders {
                        out.orders_mut().push(build_rpc(order));
                    }
                    out
                }
            )
        }
        "envelope" => measure!(
            p::Envelope,
            r::Envelope,
            r::Envelope {
                meta: Some(meta()),
                body: "hello".into()
            },
            |m: &p::Envelope| {
                let child = m.meta();
                sum(m.body().as_bytes())
                    + child.id() as u64
                    + child.ts() as u64
                    + sum(child.trace().as_bytes())
            },
            |m: &r::Envelope| {
                let child = m.meta.as_ref().unwrap();
                sum(m.body.as_bytes())
                    + child.id as u64
                    + child.ts as u64
                    + sum(child.trace.as_bytes())
            }
        ),
        "nested_2" => measure!(p::Node, r::Node, node(2), touch_p_node, touch_r_node),
        "nested_4" => measure!(p::Node, r::Node, node(4), touch_p_node, touch_r_node),
        "nested_8" => measure!(p::Node, r::Node, node(8), touch_p_node, touch_r_node),
        "nested_64" => measure!(p::Node, r::Node, node(64), touch_p_node, touch_r_node),
        "rpc_sparse_path" | "rpc_path_ascii3" | "rpc_path_ascii23" | "rpc_path_unicode9"
        | "rpc_path_unicode23" | "rpc_path_ascii24" => {
            let path = match case.as_str() {
                "rpc_sparse_path" => "/v1/items".into(),
                "rpc_path_ascii3" => "ada".into(),
                "rpc_path_ascii23" => "a".repeat(23),
                "rpc_path_unicode9" => "/v1/café".into(),
                "rpc_path_unicode23" => format!("é{}", "a".repeat(21)),
                "rpc_path_ascii24" => "a".repeat(24),
                _ => unreachable!(),
            };
            let fixture = r::Rpc {
                path,
                ..Default::default()
            };
            let wire = fixture.encode_to_vec();
            assert_eq!(p::Rpc::parse(&wire).unwrap().serialize().unwrap(), wire);
            measure!(p::Rpc, r::Rpc, fixture, touch_p_rpc, touch_r_rpc);
        }
        "rpc_sparse" | "rpc_mixed" => {
            let fixture = if case == "rpc_sparse" {
                r::Rpc {
                    id: 99,
                    ..Default::default()
                }
            } else {
                mixed_rpc()
            };
            measure!(p::Rpc, r::Rpc, fixture, touch_p_rpc, touch_r_rpc, build_rpc);
        }
        _ => panic!("unknown case {case}"),
    }
}
/// Time building, encoding and dropping apart, in batches of 32 messages.
/// These are wall times, since reading the CPU clock costs a system call.
fn phases<M>(iters: u64, build: impl Fn() -> M, encode: impl Fn(&M)) -> [u64; 3] {
    const BATCH: usize = 32;
    let mut batch: Vec<M> = Vec::with_capacity(BATCH);
    let mut total = [0u128; 3];
    let rounds = iters.div_ceil(BATCH as u64);
    for round in 0..rounds + rounds.div_ceil(10) {
        let start = std::time::Instant::now();
        for _ in 0..BATCH {
            batch.push(build());
        }
        black_box(batch.as_mut_slice());
        let built = std::time::Instant::now();
        for m in &batch {
            encode(black_box(m));
        }
        let encoded = std::time::Instant::now();
        batch.clear();
        let dropped = std::time::Instant::now();
        // The first tenth warms the allocator.
        if round >= rounds.div_ceil(10) {
            total[0] += (built - start).as_nanos();
            total[1] += (encoded - built).as_nanos();
            total[2] += (dropped - encoded).as_nanos();
        }
    }
    total.map(|ns| (ns as f64 * iters as f64 / (rounds * BATCH as u64) as f64) as u64)
}
/// Build a Prost message as an application does when it collects a list,
/// where `clone` allocates each vector at its final size.
fn pushed<R: Clone + 'static>(reference: &R) -> R {
    use std::any::Any;
    let mut out = None;
    let from: &dyn Any = reference;
    let to: &mut dyn Any = &mut out;
    if let (Some(from), Some(to)) = (
        from.downcast_ref::<r::records::Chunks>(),
        to.downcast_mut::<Option<r::records::Chunks>>(),
    ) {
        let mut m = r::records::Chunks::default();
        for chunk in &from.chunks {
            m.chunks.push(chunk.as_slice().to_vec());
        }
        *to = Some(m);
    }
    out.expect("only chunks have a pushed build")
}
fn run<P, R, TP, TR, const N: usize>(
    case: &str,
    backend: &str,
    op: &str,
    iters: u64,
    samples: usize,
    reference: R,
    tp: TP,
    tr: TR,
    build: Option<fn(&R) -> P>,
    inputs: [Vec<u8>; N],
) where
    P: Parse + Serialize,
    R: Message + Default + Clone + PartialEq + std::fmt::Debug + 'static,
    TP: Fn(&P) -> u64,
    TR: Fn(&R) -> u64,
{
    // Both parse the same deterministic bytes. Map wire order is sorted by key below,
    // so process-random HashMap seeds cannot change the fixture fingerprint.
    let mut wire = reference.encode_to_vec();
    if case == "rpc_mixed" {
        wire = sorted_map_wire(&wire);
    }
    // Give peer.c the same input.
    if let Some(path) = std::env::var_os("CODEC_WIRE") {
        std::fs::write(path, &wire).unwrap();
        return;
    }
    let p = P::parse(&wire).unwrap();
    let r = R::decode(wire.as_slice()).unwrap();
    assert_eq!(&r, &reference, "reference parse");
    if case != "rpc_mixed" {
        assert_eq!(p.serialize().unwrap(), wire);
        assert_eq!(r.encode_to_vec(), wire);
    }
    assert_eq!(
        R::decode(p.serialize().unwrap().as_slice()).unwrap(),
        reference,
        "pbrs round-trip"
    );
    let checksum = tp(&p);
    assert_eq!(checksum, tr(&r), "byte-exhaustive populated-field checksum");
    if let Some(build) = build {
        assert_eq!(
            R::decode(build(&reference).serialize().unwrap().as_slice()).unwrap(),
            reference
        );
    }
    assert!(
        !(op == "build" || op.starts_with("phase_")) || build.is_some(),
        "{case} has no build operation"
    );
    // N is constant. Fixed fixtures have no input selection in the timed loop.
    let execute = |index: u64| {
        let wire = if N == 0 {
            &wire
        } else {
            &inputs[index as usize % N]
        };
        if op == "build" {
            if backend == "pbrs" {
                let m = build.unwrap()(black_box(&reference));
                black_box(m.serialize().unwrap());
                black_box(m);
            } else if backend == "prost-push" {
                let m = pushed(black_box(&reference));
                black_box(m.encode_to_vec());
                black_box(m);
            } else {
                let m = black_box(&reference).clone();
                black_box(m.encode_to_vec());
                black_box(m);
            }
        } else if backend == "pbrs" {
            let m = P::parse(black_box(wire.as_slice())).unwrap();
            if op == "read_all" {
                black_box(tp(&m));
            } else if op == "round_trip" {
                black_box(m.serialize().unwrap());
            }
            black_box(m);
        } else {
            let m = R::decode(black_box(wire.as_slice())).unwrap();
            if op == "read_all" {
                black_box(tr(&m));
            } else if op == "round_trip" {
                black_box(m.encode_to_vec());
            }
            black_box(m);
        }
    };
    if let Some(phase) = op.strip_prefix("phase_") {
        let build = build.unwrap();
        let times: Vec<_> = (0..samples)
            .map(|_| {
                if backend == "pbrs" {
                    phases(iters, || build(black_box(&reference)), |m| {
                        black_box(m.serialize().unwrap());
                    })
                } else {
                    phases(iters, || black_box(&reference).clone(), |m| {
                        black_box(m.encode_to_vec());
                    })
                }
            })
            .collect();
        let index = ["build", "encode", "drop"]
            .iter()
            .position(|p| *p == phase)
            .unwrap();
        let samples: Vec<_> = times
            .iter()
            .map(|t| serde_json::json!({"cpu_ns": t[index], "iterations": iters}))
            .collect();
        println!(
            "{}",
            serde_json::json!({"case": case, "backend": backend, "operation": op,
            "checksum": checksum, "samples": samples})
        );
        return;
    }
    for index in 0..(iters / 10).max(1) {
        execute(index);
    }
    let mut results = Vec::with_capacity(samples);
    for _ in 0..samples {
        #[cfg(feature = "allocations")]
        count::start();
        let cpu_start = cpu_ns();
        let wall_start = std::time::Instant::now();
        for index in 0..iters {
            execute(index);
        }
        let wall_ns = wall_start.elapsed().as_nanos();
        let cpu_elapsed = cpu_ns() - cpu_start;
        #[cfg(feature = "allocations")]
        let (allocations, requested_bytes) = count::stop();
        #[cfg(not(feature = "allocations"))]
        let (allocations, requested_bytes) = (None::<u64>, None::<u64>);
        results.push(
            serde_json::json!({"cpu_ns": cpu_elapsed, "wall_ns": wall_ns, "iterations": iters,
            "allocation_calls": allocations, "requested_bytes": requested_bytes}),
        );
    }
    assert!(inputs.iter().all(|input| input.len() == wire.len()));
    let digest = if N == 0 {
        hash(&wire)
    } else {
        hash(&inputs.concat())
    };
    println!(
        "{}",
        serde_json::json!({"schema": "codec-proof/1", "case": case, "backend": backend,
        "operation": op, "input": "borrowed byte slice, each result owned and dropped", "wire_bytes": wire.len(),
        "wire_fnv1a64": digest, "input_count": N.max(1), "checksum": checksum, "semantic_prechecks": true,
        "message_storage": if cfg!(feature = "owned-messages") { "owned" } else { "lazy" },
        "allocation_instrumentation": cfg!(feature = "allocations"), "samples": results})
    );
}
