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

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct Str {
    #[prost(string, tag = "1")]
    s: String,
}
impl Shape for Str {
    fn build(size: usize) -> Self {
        Self {
            s: "x".repeat(size),
        }
    }
    fn read(&self) -> u64 {
        text(&self.s)
    }
}

macro_rules! extra {
    ($($name:ident { $($(#[$a:meta])* $f:ident: $t:ty = $v:expr,)* })*) => {$(
        #[derive(Clone, PartialEq, prost::Message, FastMessage)]
        struct $name { $($(#[$a])* $f: $t,)* }
        impl Shape for $name {
            fn build(size: usize) -> Self { let _ = size; Self { $($f: ($v)(size),)* } }
            fn read(&self) -> u64 { black_box(self); 1 }
        }
    )*};
}
extra! {
    Wrap { #[prost(message, optional, tag = "1")] m: Option<cases::Id> = |_| Some(cases::Id { id: 77 }), }
    OneTag { #[prost(string, repeated, tag = "1")] m: Vec<String> = |_| vec!["one tag".into()], }
    OneNum { #[prost(int32, repeated, tag = "1")] m: Vec<i32> = |_| vec![300], }
    OneMsg { #[prost(message, repeated, tag = "1")] m: Vec<cases::Name> = |_| vec![cases::Name { name: "one tag".into() }], }
    Kv { #[prost(map = "string, string", tag = "1")] m: HashMap<String, String> = |_| [("key".to_owned(), "value".to_owned())].into(), }
    Pick { #[prost(oneof = "PickKind", tags = "1, 2")] m: Option<PickKind> = |_| Some(PickKind::A(cases::Name { name: "Ada Lovelace".into() })), }
    BytesId {
        #[prost(bytes = "bytes", tag = "1")] b: Bytes = |n| vec![7; n].into(),
        #[prost(int64, tag = "2")] id: i64 = |_| 123_456,
    }
    IdBytes {
        #[prost(int64, tag = "1")] id: i64 = |_| 123_456,
        #[prost(bytes = "bytes", tag = "2")] b: Bytes = |n| vec![7; n].into(),
    }
    Opts {
        #[prost(string, optional, tag = "1")] s: Option<String> = |_| Some("Ada".into()),
        #[prost(int64, optional, tag = "2")] id: Option<i64> = |_| Some(0),
        #[prost(bool, optional, tag = "3")] b: Option<bool> = |_| None,
    }
    Absent {
        #[prost(string, tag = "1")] a: String = |_| String::new(),
        #[prost(string, repeated, tag = "2")] b: Vec<String> = |_| vec![],
        #[prost(message, optional, tag = "3")] c: Option<cases::Id> = |_| None,
        #[prost(message, repeated, tag = "4")] d: Vec<cases::Id> = |_| vec![],
        #[prost(int64, tag = "5")] e: i64 = |_| 5,
        #[prost(int64, repeated, tag = "6")] f: Vec<i64> = |_| vec![],
        #[prost(string, tag = "7")] g: String = |_| String::new(),
        #[prost(bool, tag = "8")] h: bool = |_| false,
        #[prost(string, tag = "9")] i: String = |_| String::new(),
        #[prost(double, tag = "10")] j: f64 = |_| 0.0,
    }
    AllAbsent {
        #[prost(string, tag = "1")] a: String = |_| String::new(),
        #[prost(string, repeated, tag = "2")] b: Vec<String> = |_| vec![],
        #[prost(message, optional, tag = "3")] c: Option<cases::Id> = |_| None,
    }
    HasTs {
        #[prost(message, optional, tag = "1")] a: Option<prost_types::Timestamp> = |_| Some(prost_types::Timestamp { seconds: 1_700_000_000, nanos: 5 }),
    }
}
/// Prost only, as with an `extern_path` type.
#[derive(Clone, PartialEq, prost::Message)]
struct Plain0 {
    #[prost(string, tag = "1")]
    a: String,
    #[prost(int64, tag = "2")]
    b: i64,
}
fn plain0() -> Plain0 {
    Plain0 {
        a: "Ada".into(),
        b: 7,
    }
}
extra! {
    BytesMid {
        #[prost(string, tag = "1")] a: String = |_| "Ada".into(),
        #[prost(bytes = "bytes", tag = "2")] b: Bytes = |n| vec![7; n].into(),
        #[prost(int64, tag = "3")] id: i64 = |_| 123_456,
    }
    BytesList { #[prost(bytes = "bytes", repeated, tag = "1")] b: Vec<Bytes> = |n| vec![vec![7; n].into(); 4], }
    BytesOpt { #[prost(bytes = "bytes", optional, tag = "1")] b: Option<Bytes> = |n| Some(vec![7; n].into()), }
    HasForeign { #[prost(message, optional, tag = "1")] a: Option<Plain0> = |_| Some(plain0()), }
    ManyForeign { #[prost(message, repeated, tag = "1")] a: Vec<Plain0> = |_| vec![plain0(); 8], }
    Tags3 { #[prost(string, repeated, tag = "1")] a: Vec<String> = |n| tags(n), }
    Ids3 { #[prost(int64, repeated, tag = "1")] a: Vec<i64> = |n| ids(n), }
    Msgs3 { #[prost(message, repeated, tag = "1")] a: Vec<cases::Meta> = |n| vec![build_meta(); n], }
    Wide {
        #[prost(string, tag = "1")] a1: String = |_| String::new(),
        #[prost(string, tag = "2")] a2: String = |_| String::new(),
        #[prost(string, tag = "3")] a3: String = |_| String::new(),
        #[prost(string, tag = "4")] a4: String = |_| String::new(),
        #[prost(int64, tag = "5")] a5: i64 = |_| 0,
        #[prost(int64, tag = "6")] a6: i64 = |_| 0,
        #[prost(int64, tag = "7")] a7: i64 = |_| 0,
        #[prost(int64, tag = "8")] a8: i64 = |_| 1,
        #[prost(string, repeated, tag = "9")] b1: Vec<String> = |_| vec![],
        #[prost(string, repeated, tag = "10")] b2: Vec<String> = |_| vec![],
        #[prost(message, optional, tag = "11")] b3: Option<cases::Id> = |_| None,
        #[prost(message, optional, tag = "12")] b4: Option<cases::Id> = |_| None,
        #[prost(bool, tag = "13")] c1: bool = |_| false,
        #[prost(bool, tag = "14")] c2: bool = |_| false,
        #[prost(bool, tag = "15")] c3: bool = |_| false,
        #[prost(bool, tag = "16")] c4: bool = |_| false,
        #[prost(double, tag = "17")] d1: f64 = |_| 0.0,
        #[prost(double, tag = "18")] d2: f64 = |_| 0.0,
        #[prost(string, tag = "19")] d3: String = |_| String::new(),
        #[prost(string, tag = "20")] d4: String = |_| "Ada".into(),
    }
    Dense {
        #[prost(string, tag = "1")] a1: String = |_| "Ada Lovelace".into(),
        #[prost(string, tag = "2")] a2: String = |_| "Ada Lovelace".into(),
        #[prost(string, tag = "3")] a3: String = |_| "Ada Lovelace".into(),
        #[prost(string, tag = "4")] a4: String = |_| "Ada Lovelace".into(),
        #[prost(int64, tag = "5")] a5: i64 = |_| 123_456,
        #[prost(int64, tag = "6")] a6: i64 = |_| 123_456,
        #[prost(int64, tag = "7")] a7: i64 = |_| 123_456,
        #[prost(int64, tag = "8")] a8: i64 = |_| 1,
        #[prost(string, repeated, tag = "9")] b1: Vec<String> = |_| vec!["tag".into()],
        #[prost(string, repeated, tag = "10")] b2: Vec<String> = |_| vec!["tag".into()],
        #[prost(message, optional, tag = "11")] b3: Option<cases::Id> = |_| Some(cases::Id { id: 77 }),
        #[prost(message, optional, tag = "12")] b4: Option<cases::Id> = |_| Some(cases::Id { id: 77 }),
        #[prost(bool, tag = "13")] c1: bool = |_| true,
        #[prost(bool, tag = "14")] c2: bool = |_| true,
        #[prost(bool, tag = "15")] c3: bool = |_| true,
        #[prost(bool, tag = "16")] c4: bool = |_| true,
        #[prost(double, tag = "17")] d1: f64 = |_| 0.5,
        #[prost(double, tag = "18")] d2: f64 = |_| 0.5,
        #[prost(string, tag = "19")] d3: String = |_| "Ada Lovelace".into(),
        #[prost(string, tag = "20")] d4: String = |_| "Ada".into(),
    }
    Half {
        #[prost(string, tag = "1")] a1: String = |_| "Ada".into(),
        #[prost(string, tag = "2")] a2: String = |_| "Ada".into(),
        #[prost(string, tag = "3")] a3: String = |_| String::new(),
        #[prost(string, tag = "4")] a4: String = |_| String::new(),
        #[prost(int64, tag = "5")] a5: i64 = |_| 123_456,
        #[prost(int64, tag = "6")] a6: i64 = |_| 123_456,
        #[prost(int64, tag = "7")] a7: i64 = |_| 0,
        #[prost(int64, tag = "8")] a8: i64 = |_| 1,
        #[prost(string, repeated, tag = "9")] b1: Vec<String> = |_| vec![],
        #[prost(string, repeated, tag = "10")] b2: Vec<String> = |_| vec![],
        #[prost(message, optional, tag = "11")] b3: Option<cases::Id> = |_| Some(cases::Id { id: 77 }),
        #[prost(message, optional, tag = "12")] b4: Option<cases::Id> = |_| None,
        #[prost(bool, tag = "13")] c1: bool = |_| true,
        #[prost(bool, tag = "14")] c2: bool = |_| true,
        #[prost(bool, tag = "15")] c3: bool = |_| false,
        #[prost(bool, tag = "16")] c4: bool = |_| false,
        #[prost(double, tag = "17")] d1: f64 = |_| 0.0,
        #[prost(double, tag = "18")] d2: f64 = |_| 0.0,
        #[prost(string, tag = "19")] d3: String = |_| String::new(),
        #[prost(string, tag = "20")] d4: String = |_| "Ada".into(),
    }
}
#[derive(Clone, PartialEq, prost::Oneof, FastMessage)]
enum PickKind {
    #[prost(message, tag = "1")]
    A(cases::Name),
    #[prost(message, tag = "2")]
    B(cases::Id),
}
impl Shape for prost_types::Timestamp {
    fn build(_: usize) -> Self {
        Self {
            seconds: 1_700_000_000,
            nanos: 5,
        }
    }
    fn read(&self) -> u64 {
        self.seconds as u64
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
const OPS: [&str; 9] = [
    "unary_decode",
    "unary_encode",
    "stream_decode",
    "stream_encode",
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
fn sample<T: Shape + Send>(size: usize, op: &str, arm: Arm, n: usize) -> u64 {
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
        "unary_decode" | "unary_encode" | "stream_decode" | "stream_encode" => match arm {
            Arm::Fast => framed(size, op, protobuf_tonic::FastProstCodec::<T, T>::default, n),
            _ => framed(size, op, tonic_prost::ProstCodec::<T, T>::default, n),
        },
        _ => panic!("unknown operation {op}"),
    }
}

struct One(Option<Bytes>);
impl http_body::Body for One {
    type Data = Bytes;
    type Error = std::convert::Infallible;
    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        std::task::Poll::Ready(self.0.take().map(|b| Ok(http_body::Frame::data(b))))
    }
}

fn drain(body: impl http_body::Body<Data = Bytes, Error = tonic::Status>) {
    let mut body = std::pin::pin!(body);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    while let std::task::Poll::Ready(Some(frame)) = body.as_mut().poll_frame(&mut cx) {
        drop(black_box(frame.expect("encodes")));
    }
}

/// Through tonic's own `EncodeBody` and `Streaming`, values dropped.
fn framed<T: Shape + Send, C>(size: usize, op: &str, codec: fn() -> C, n: usize) -> u64
where
    C: tonic::codec::Codec<Encode = T, Decode = T>,
    C::Decoder: Send + 'static,
{
    use tonic::codec::{EncodeBody, Streaming};
    let stream = op.starts_with("stream");
    let value = T::build(size);
    let wire = value.encode_to_vec();
    let batch = ((128 << 10) / (wire.len() + 64)).clamp(1, 256).min(n);
    let per = if stream { batch } else { 1 };
    let mut body = Vec::new();
    for _ in 0..per {
        body.push(0);
        body.extend((wire.len() as u32).to_be_bytes());
        body.extend(&wire);
    }
    let body = Bytes::from(body);
    let mut total = 0;
    let mut done = 0;
    while done < n {
        if op.ends_with("decode") {
            let start = cpu_ns();
            for _ in 0..batch / per {
                let mut stream =
                    Streaming::new_request(codec().decoder(), One(Some(body.clone())), None, None);
                let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                loop {
                    let next = std::pin::pin!(stream.message());
                    match next.poll(&mut cx) {
                        std::task::Poll::Ready(Ok(Some(m))) => drop(black_box(m)),
                        std::task::Poll::Ready(Ok(None)) => break,
                        _ => panic!("decode"),
                    }
                }
            }
            total += cpu_ns() - start;
        } else {
            let values: Vec<T> = (0..batch).map(|_| T::build(size)).collect();
            let start = cpu_ns();
            if stream {
                let source = tokio_stream::iter(values.into_iter().map(Ok));
                drain(EncodeBody::new_client(
                    codec().encoder(),
                    source,
                    None,
                    None,
                ));
            } else {
                for value in values {
                    let source = tokio_stream::once(Ok(value));
                    drain(EncodeBody::new_client(
                        codec().encoder(),
                        source,
                        None,
                        None,
                    ));
                }
            }
            total += cpu_ns() - start;
        }
        done += batch;
    }
    total * n as u64 / done as u64
}

struct Entry {
    name: &'static str,
    size: usize,
    bytes: fn(usize) -> usize,
    sample: fn(usize, &str, Arm, usize) -> u64,
}

const fn entry<T: Shape + Send>(name: &'static str, size: usize) -> Entry {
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
    entry::<Str>("str_100", 100),
    entry::<Str>("str_1k", 1000),
    entry::<Str>("str_4k", 4096),
    entry::<Str>("str_64k", 65536),
    entry::<cases::Blob>("blob_vec_100", 100),
    entry::<cases::Blob>("blob_vec_1k", 1000),
    entry::<cases::Blob>("blob_vec_64k", 65536),
    entry::<ordered::cases::Blob>("blob_bytes_100", 100),
    entry::<ordered::cases::Blob>("blob_bytes_1k", 1000),
    entry::<ordered::cases::Blob>("blob_bytes_64k", 65536),
    entry::<cases::Result>("oneof", 0),
    entry::<Wrap>("wrap_id", 0),
    entry::<OneTag>("one_tag", 0),
    entry::<OneNum>("one_num", 0),
    entry::<OneMsg>("one_msg", 0),
    entry::<Kv>("kv", 0),
    entry::<Pick>("oneof_msg", 0),
    entry::<BytesId>("bytes20_id", 20),
    entry::<BytesId>("bytes100_id", 100),
    entry::<BytesId>("bytes4k_id", 4096),
    entry::<IdBytes>("id_bytes20", 20),
    entry::<IdBytes>("id_bytes100", 100),
    entry::<IdBytes>("id_bytes4k", 4096),
    entry::<Opts>("opts", 0),
    entry::<Absent>("absent_9of10", 0),
    entry::<AllAbsent>("all_absent", 0),
    entry::<HasTs>("has_ts", 0),
    entry::<BytesMid>("bmid100", 100),
    entry::<BytesMid>("bmid4k", 4096),
    entry::<BytesList>("blist100", 100),
    entry::<BytesList>("blist4k", 4096),
    entry::<BytesOpt>("bopt100", 100),
    entry::<HasForeign>("foreign_1", 0),
    entry::<ManyForeign>("foreign_8", 0),
    entry::<Tags3>("tags_x3", 3),
    entry::<Ids3>("ids_x3", 3),
    entry::<Msgs3>("msgs_x3", 3),
    entry::<Tags3>("tags_x2", 2),
    entry::<Ids3>("ids_x2", 2),
    entry::<Msgs3>("msgs_x2", 2),
    entry::<Wide>("wide_20", 0),
    entry::<Dense>("dense_20", 0),
    entry::<Half>("half_20", 0),
    entry::<prost_types::Timestamp>("timestamp", 0),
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
        for op in OPS
            .into_iter()
            .filter(|op| std::env::var("OPS").map_or(true, |f| f.split(',').any(|f| *op == f)))
        {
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
        ["time", blocks, filter] if filter.contains(',') => {
            for one in filter.split(',') {
                time(blocks.parse().expect("BLOCKS"), one);
            }
        }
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
