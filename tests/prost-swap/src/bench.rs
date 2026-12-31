//! Times Prost and `FastMessage` on the same generated structs in one process.
//!
//! `swap-bench time BLOCKS [FILTER]` prints one CSV row per sample.
//! `swap-bench count SHAPE OP ARM N` repeats one operation for callgrind.
//! `swap-bench list` prints every SHAPE, OP and ARM.

use std::collections::HashMap;
use std::hint::black_box;

use bytes::{Bytes, BytesMut};
use prost_swap::hashed::{cases, records};
use prost_swap::ordered;
use protobuf_tonic::FastMessage;

/// A message as an application uses it.
trait Shape: FastMessage + 'static {
    /// Builds the message from borrowed values, as a handler would.
    fn build(size: usize) -> Self;
    /// Reads every field.
    fn read(&self) -> u64;
}

fn text(value: &str) -> u64 {
    value.len() as u64 + u64::from(value.as_bytes().first().copied().unwrap_or(0))
}

fn build_meta() -> cases::Meta {
    cases::Meta {
        id: 81_237,
        ts: 1_700_000_000_123,
        trace: "4bf92f3577b34da6a3ce929d0e0e4736".into(),
    }
}

fn read_meta(meta: &cases::Meta) -> u64 {
    (meta.id ^ meta.ts) as u64 ^ text(&meta.trace)
}

fn headers(size: usize) -> HashMap<String, String> {
    (0..size)
        .map(|n| (format!("x-header-{n}"), format!("value number {n}")))
        .collect()
}

fn read_headers(map: &HashMap<String, String>) -> u64 {
    map.iter()
        .map(|(key, value)| text(key) ^ text(value))
        .fold(0, u64::wrapping_add)
}

fn tags(size: usize) -> Vec<String> {
    (0..size)
        .map(|n| ["alpha", "beta-tag", "a somewhat longer tag"][n % 3].to_owned())
        .collect()
}

fn read_tags(tags: &[String]) -> u64 {
    tags.iter().map(|tag| text(tag)).fold(0, u64::wrapping_add)
}

fn ids(size: usize) -> Vec<i64> {
    (0..size as i64).map(|n| n * n * 37).collect()
}

fn read_ids(ids: &[i64]) -> u64 {
    ids.iter().fold(0, |sum, id| sum ^ *id as u64)
}

impl Shape for cases::Empty {
    fn build(_: usize) -> Self {
        Self {}
    }
    fn read(&self) -> u64 {
        0
    }
}

impl Shape for cases::Id {
    fn build(_: usize) -> Self {
        Self { id: 123_456_789 }
    }
    fn read(&self) -> u64 {
        self.id as u64
    }
}

impl Shape for cases::Scalars {
    fn build(_: usize) -> Self {
        Self {
            id: 42_000_000,
            seq: 77,
            ok: true,
            status: cases::Status::Ok.into(),
            ts: 1_700_000_000_123,
            lat: 51.5,
        }
    }
    fn read(&self) -> u64 {
        (self.id ^ self.ts) as u64
            ^ u64::from(self.seq)
            ^ u64::from(self.ok)
            ^ self.status as u64
            ^ self.lat.to_bits()
    }
}

impl Shape for cases::Name {
    fn build(_: usize) -> Self {
        Self {
            name: "Ada Lovelace".into(),
        }
    }
    fn read(&self) -> u64 {
        text(&self.name)
    }
}

impl Shape for cases::Blob {
    fn build(size: usize) -> Self {
        Self {
            payload: vec![7; size],
        }
    }
    fn read(&self) -> u64 {
        self.payload.len() as u64 + u64::from(self.payload[0])
    }
}

/// `Blob` generated with `.bytes(".")`.
impl Shape for ordered::cases::Blob {
    fn build(size: usize) -> Self {
        Self {
            payload: vec![7; size].into(),
        }
    }
    fn read(&self) -> u64 {
        self.payload.len() as u64 + u64::from(self.payload[0])
    }
}

impl Shape for cases::Envelope {
    fn build(_: usize) -> Self {
        Self {
            meta: Some(build_meta()),
            body: "a short message body".into(),
        }
    }
    fn read(&self) -> u64 {
        self.meta.as_ref().map_or(0, read_meta) ^ text(&self.body)
    }
}

impl Shape for cases::Node {
    fn build(size: usize) -> Self {
        (0..size as i32).fold(Self::default(), |child, n| Self {
            n,
            child: Some(child.into()),
        })
    }
    fn read(&self) -> u64 {
        let mut sum = self.n as u64;
        let mut node = self;
        while let Some(child) = &node.child {
            node = child;
            sum += node.n as u64;
        }
        sum
    }
}

impl Shape for cases::Ids {
    fn build(size: usize) -> Self {
        Self { ids: ids(size) }
    }
    fn read(&self) -> u64 {
        read_ids(&self.ids)
    }
}

impl Shape for cases::Tags {
    fn build(size: usize) -> Self {
        Self { tags: tags(size) }
    }
    fn read(&self) -> u64 {
        read_tags(&self.tags)
    }
}

impl Shape for cases::Headers {
    fn build(size: usize) -> Self {
        Self { h: headers(size) }
    }
    fn read(&self) -> u64 {
        read_headers(&self.h)
    }
}

impl Shape for cases::Result {
    fn build(_: usize) -> Self {
        Self {
            kind: Some(cases::result::Kind::Ok("it worked".into())),
        }
    }
    fn read(&self) -> u64 {
        match &self.kind {
            Some(cases::result::Kind::Ok(text_) | cases::result::Kind::Err(text_)) => text(text_),
            None => 0,
        }
    }
}

impl Shape for cases::Rpc {
    fn build(size: usize) -> Self {
        Self {
            id: 991,
            method: "GetShelf".into(),
            path: "/library.v1.Library/GetShelf".into(),
            user: "user-1234567890".into(),
            meta: Some(build_meta()),
            ids: ids(size * 2),
            tags: tags(size),
            headers: headers(size),
            extra: vec![1; 24],
        }
    }
    fn read(&self) -> u64 {
        self.id as u64
            ^ text(&self.method)
            ^ text(&self.path)
            ^ text(&self.user)
            ^ self.meta.as_ref().map_or(0, read_meta)
            ^ read_ids(&self.ids)
            ^ read_tags(&self.tags)
            ^ read_headers(&self.headers)
            ^ self.extra.len() as u64
    }
}

impl Shape for records::Page {
    fn build(size: usize) -> Self {
        let record = |n: usize| {
            let id = n as i64;
            records::Record {
                id: 1_000_000 + id,
                name: format!("Customer {n}"),
                email: format!("customer.{n}@example.com"),
                state: records::State::Open.into(),
                created: Some(records::Stamp {
                    seconds: 1_700_000_000 + id,
                    nanos: 120_000_000,
                }),
                updated: Some(records::Stamp {
                    seconds: 1_710_000_000 + id,
                    nanos: 7,
                }),
                labels: vec!["priority".into(), "emea".into()],
                price: Some(records::Price {
                    currency: "EUR".into(),
                    units: 1999 + id,
                    rate: 1.25,
                }),
                active: n % 2 == 0,
                scores: vec![1, 20, 300, 4000],
            }
        };
        Self {
            records: (0..size).map(record).collect(),
            next_page_token: "CAoQAg==".into(),
            total: 123_456,
        }
    }
    fn read(&self) -> u64 {
        let stamp = |stamp: &Option<records::Stamp>| {
            stamp
                .as_ref()
                .map_or(0, |stamp| stamp.seconds as u64 ^ stamp.nanos as u64)
        };
        let mut sum = text(&self.next_page_token) ^ self.total as u64;
        for record in &self.records {
            sum = sum
                .wrapping_add(record.id as u64)
                .wrapping_add(text(&record.name) ^ text(&record.email))
                .wrapping_add(record.state as u64 ^ u64::from(record.active))
                .wrapping_add(stamp(&record.created) ^ stamp(&record.updated))
                .wrapping_add(read_tags(&record.labels))
                .wrapping_add(record.price.as_ref().map_or(0, |price| {
                    text(&price.currency) ^ price.units as u64 ^ price.rate.to_bits()
                }))
                .wrapping_add(record.scores.iter().fold(0, |sum, n| sum ^ *n as u64));
        }
        sum
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Arm {
    Prost,
    /// Prost again. Its ratio to `Prost` is the noise of the comparison.
    Control,
    /// Prost reading a slice instead of `Bytes`. Decoding only.
    Slice,
    Fast,
}

const ARMS: [(&str, Arm); 4] = [
    ("prost", Arm::Prost),
    ("control", Arm::Control),
    ("slice", Arm::Slice),
    ("fast", Arm::Fast),
];

/// `encode` appends to a reused `BytesMut`, as Tonic's encoder does.
const OPS: [&str; 5] = [
    "decode",
    "decode_read_drop",
    "encode",
    "encode_to_vec",
    "build_encode",
];

fn applies(op: &str, arm: Arm) -> bool {
    arm != Arm::Slice || op.starts_with("decode")
}

fn cpu_ns() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is valid for writes and the clock exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    now.tv_sec as u64 * 1_000_000_000 + now.tv_nsec as u64
}

#[inline(never)]
fn decode<T: Shape>(wire: &Bytes, arm: Arm) -> T {
    match arm {
        Arm::Prost | Arm::Control => T::decode(wire.clone()),
        Arm::Slice => T::decode(&wire[..]),
        Arm::Fast => T::fast_decode(wire.clone()),
    }
    .expect("valid input")
}

#[inline(never)]
fn encode<T: Shape>(value: &T, arm: Arm, buffer: &mut BytesMut) {
    buffer.clear();
    match arm {
        Arm::Fast => value.fast_encode(buffer),
        _ => value.encode(buffer).expect("BytesMut grows"),
    }
}

#[inline(never)]
fn encode_to_vec<T: Shape>(value: &T, arm: Arm) -> Vec<u8> {
    match arm {
        Arm::Fast => value.fast_encode_to_vec(),
        _ => value.encode_to_vec(),
    }
}

/// Runs one operation `n` times and returns its CPU time.
fn sample<T: Shape>(size: usize, op: &str, arm: Arm, n: usize) -> u64 {
    let value = T::build(size);
    let wire = Bytes::from(value.encode_to_vec());
    let mut buffer = BytesMut::with_capacity(8 << 10);
    encode(&value, arm, &mut buffer);
    match op {
        "decode" => {
            // Drops are not timed. Few enough values are alive to fit in L2.
            let batch = ((256 << 10) / (wire.len() + 64)).clamp(1, 1024).min(n);
            let mut values: Vec<T> = Vec::with_capacity(batch);
            let mut total = 0;
            let mut left = n;
            while left > 0 {
                let start = cpu_ns();
                for _ in 0..batch.min(left) {
                    values.push(decode(black_box(&wire), arm));
                }
                total += cpu_ns() - start;
                black_box(&values);
                left -= values.len();
                values.clear();
            }
            total
        }
        "decode_read_drop" => {
            let start = cpu_ns();
            for _ in 0..n {
                black_box(decode::<T>(black_box(&wire), arm).read());
            }
            cpu_ns() - start
        }
        "encode" => {
            let start = cpu_ns();
            for _ in 0..n {
                encode(black_box(&value), arm, &mut buffer);
                black_box(&buffer);
            }
            cpu_ns() - start
        }
        "encode_to_vec" => {
            let start = cpu_ns();
            for _ in 0..n {
                black_box(encode_to_vec(black_box(&value), arm));
            }
            cpu_ns() - start
        }
        "build_encode" => {
            let start = cpu_ns();
            for _ in 0..n {
                encode(&T::build(black_box(size)), arm, &mut buffer);
                black_box(&buffer);
            }
            cpu_ns() - start
        }
        _ => panic!("unknown operation {op}"),
    }
}

struct Entry {
    name: &'static str,
    size: usize,
    bytes: fn(usize) -> usize,
    sample: fn(usize, &str, Arm, usize) -> u64,
}

const fn entry<T: Shape>(name: &'static str, size: usize) -> Entry {
    Entry {
        name,
        size,
        bytes: |size| T::build(size).encoded_len(),
        sample: sample::<T>,
    }
}

const SHAPES: &[Entry] = &[
    entry::<cases::Empty>("empty", 0),
    entry::<cases::Id>("id", 0),
    entry::<cases::Scalars>("scalars", 0),
    entry::<cases::Name>("name", 0),
    entry::<cases::Result>("oneof", 0),
    entry::<cases::Envelope>("envelope", 0),
    entry::<cases::Node>("node_8", 8),
    entry::<cases::Ids>("ids_16", 16),
    entry::<cases::Ids>("ids_1024", 1024),
    entry::<cases::Tags>("tags_16", 16),
    entry::<cases::Headers>("headers_8", 8),
    entry::<cases::Rpc>("rpc", 4),
    entry::<cases::Blob>("blob_vec_4k", 4096),
    entry::<ordered::cases::Blob>("blob_bytes_4k", 4096),
    entry::<records::Page>("page_small", 1),
    entry::<records::Page>("page_1k", 9),
    entry::<records::Page>("page_10k", 88),
    entry::<records::Page>("page_100k", 875),
];

fn time(blocks: usize, filter: &str) {
    println!("shape,wire_bytes,op,arm,block,n,ns_per_op");
    for shape in SHAPES.iter().filter(|shape| shape.name.contains(filter)) {
        let bytes = (shape.bytes)(shape.size);
        for op in OPS {
            // One sample takes about a millisecond of Prost's time.
            let mut n = 1;
            while n < 1 << 20 && (shape.sample)(shape.size, op, Arm::Prost, n) < 500_000 {
                n *= 2;
            }
            for block in 0..blocks {
                // Each arm runs first, second, third and last equally often.
                for turn in 0..ARMS.len() {
                    let at = if block % 8 < 4 {
                        turn
                    } else {
                        ARMS.len() - 1 - turn
                    };
                    let (name, arm) = ARMS[(at + block) % ARMS.len()];
                    if applies(op, arm) {
                        let ns = (shape.sample)(shape.size, op, arm, n) as f64 / n as f64;
                        println!("{},{bytes},{op},{name},{block},{n},{ns:.3}", shape.name);
                    }
                }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["time", blocks] => time(blocks.parse().expect("BLOCKS"), ""),
        ["time", blocks, filter] => time(blocks.parse().expect("BLOCKS"), filter),
        ["count", shape, op, arm, n] => {
            let shape = SHAPES.iter().find(|s| s.name == shape).expect("SHAPE");
            let (_, arm) = *ARMS.iter().find(|(name, _)| *name == arm).expect("ARM");
            black_box((shape.sample)(shape.size, op, arm, n.parse().expect("N")));
        }
        ["list"] => {
            for shape in SHAPES {
                for op in OPS {
                    for (name, _) in ARMS.iter().filter(|(_, arm)| applies(op, *arm)) {
                        println!("{} {op} {name}", shape.name);
                    }
                }
            }
        }
        _ => {
            eprintln!("usage: swap-bench time BLOCKS [FILTER] | count SHAPE OP ARM N | list");
            std::process::exit(2);
        }
    }
}
