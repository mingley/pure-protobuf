//! Compares every kind of field with prost on random and damaged input.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test assertions"
)]

use super::__private::decode_only;
use super::{FastMessage, read, ty, write};
use bytes::{Buf, BufMut, Bytes, BytesMut};
use prost::Message;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Debug;

/// Has prost's code only, like a type from another crate.
#[derive(Clone, PartialEq, prost::Message)]
struct Outside {
    #[prost(int32, tag = "1")]
    n: i32,
    #[prost(string, tag = "2")]
    s: String,
    #[prost(message, optional, boxed, tag = "3")]
    next: Option<Box<Outside>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, prost::Enumeration, FastMessage)]
#[repr(i32)]
enum Color {
    // Not 0, as in a proto2 enum.
    Red = 3,
    Blue = 0,
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct Leaf {
    #[prost(sint64, tag = "1")]
    a: i64,
    #[prost(string, tag = "2")]
    b: String,
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct Shared {
    #[prost(bytes = "bytes", tag = "1")]
    one: Bytes,
    #[prost(bytes = "bytes", repeated, tag = "2")]
    many: Vec<Bytes>,
    #[prost(message, optional, boxed, tag = "3")]
    next: Option<Box<Shared>>,
}

#[derive(Clone, PartialEq, prost::Oneof, FastMessage)]
enum Choice {
    #[prost(string, tag = "21")]
    Text(String),
    #[prost(message, tag = "22")]
    Leaf(Leaf),
    #[prost(message, tag = "23")]
    Tree(Box<Everything>),
    #[prost(message, tag = "24")]
    Outside(Outside),
    #[prost(group, tag = "25")]
    Group(Leaf),
    #[prost(enumeration = "Color", tag = "26")]
    Color(i32),
    #[prost(fixed64, tag = "27")]
    Fixed(u64),
    #[prost(message, tag = "28")]
    Wrapped(i64),
    #[prost(message, tag = "29")]
    Nothing(()),
}

#[derive(Clone, PartialEq, prost::Oneof, FastMessage)]
enum Single {
    #[prost(bytes, tag = "1000")]
    Only(Vec<u8>),
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct Everything {
    #[prost(int32, tag = "1")]
    i32_: i32,
    #[prost(int64, optional, tag = "2")]
    i64_: Option<i64>,
    #[prost(uint32, required, tag = "3")]
    u32_: u32,
    #[prost(uint64, tag = "4")]
    u64_: u64,
    #[prost(sint32, repeated, tag = "5")]
    s32: Vec<i32>,
    #[prost(sint64, repeated, packed = "false", tag = "6")]
    s64: Vec<i64>,
    #[prost(fixed32, repeated, tag = "7")]
    f32_: Vec<u32>,
    #[prost(double, tag = "8")]
    double: f64,
    #[prost(float, repeated, packed = "false", tag = "9")]
    floats: Vec<f32>,
    #[prost(bool, repeated, tag = "10")]
    flags: Vec<bool>,
    #[prost(enumeration = "Color", tag = "11")]
    color: i32,
    #[prost(enumeration = "Color", repeated, tag = "12")]
    colors: Vec<i32>,
    #[prost(string, repeated, tag = "13")]
    strings: Vec<String>,
    #[prost(bytes = "vec", optional, tag = "14")]
    bytes: Option<Vec<u8>>,
    #[prost(message, optional, boxed, tag = "15")]
    tree: Option<Box<Everything>>,
    #[prost(message, repeated, tag = "16")]
    leaves: Vec<Leaf>,
    #[prost(message, optional, tag = "17")]
    outside: Option<Outside>,
    #[prost(group, repeated, tag = "18")]
    groups: Vec<Everything>,
    #[prost(group, optional, tag = "19")]
    outside_group: Option<Outside>,
    #[prost(message, required, tag = "20")]
    required: Leaf,
    #[prost(oneof = "Choice", tags = "21, 22, 23, 24, 25, 26, 27, 28, 29")]
    choice: Option<Choice>,
    #[prost(map = "string, message", tag = "30")]
    map: HashMap<String, Leaf>,
    #[prost(btree_map = "sint32, enumeration(Color)", tag = "31")]
    tree_map: BTreeMap<i32, i32>,
    #[prost(btree_map = "bool, message", tag = "32")]
    outside_map: BTreeMap<bool, Outside>,
    #[prost(int32, optional, tag = "33", default = "-7")]
    with_default: Option<i32>,
    #[prost(string, required, tag = "34", default = "hello")]
    text_default: String,
    #[prost(double, required, tag = "35", default = "inf")]
    float_default: f64,
    #[prost(uint64, repeated, tag = "2047")]
    far: Vec<u64>,
    #[prost(oneof = "Single", tags = "1000")]
    single: Option<Single>,
    #[prost(sfixed64, tag = "536870911")]
    last: i64,
}

/// Maps of these numbers must not get another wire type: prost before
/// 0.14.6 reads such an entry anyway, through the fallback.
const MAPS: [u32; 3] = [30, 31, 32];
const NUMBERS: [u32; 39] = [
    1,
    2,
    3,
    4,
    5,
    6,
    7,
    8,
    9,
    10,
    11,
    12,
    13,
    14,
    15,
    16,
    17,
    18,
    19,
    20,
    21,
    22,
    23,
    24,
    25,
    26,
    27,
    28,
    29,
    30,
    31,
    32,
    33,
    34,
    35,
    1000,
    2047,
    536_870_911,
    40,
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 33) as usize % n
    }
    fn number(&mut self) -> u64 {
        let shift = self.below(64);
        self.next() >> shift
    }
    /// Sometimes longer than necessary, and rarely out of range.
    fn varint(&mut self, value: u64, out: &mut Vec<u8>) {
        prost::encoding::encode_varint(value, out);
        if self.below(16) == 0 {
            let len = out.len();
            out[len - 1] |= 0x80;
            out.extend(std::iter::repeat_n(0x80, self.below(4)));
            out.push(u8::from(self.below(32) == 0));
        }
    }
    fn text(&mut self) -> Vec<u8> {
        let len = [0, 1, 3, 7, 8, 15, 16, 17, 31, 33, 63, 64, 70, 200][self.below(14)];
        let mut text: Vec<u8> = (0..len).map(|_| b'a' + self.below(26) as u8).collect();
        if len > 3 && self.below(4) == 0 {
            let at = self.below(len - 3);
            text[at..at + 3].copy_from_slice("€".as_bytes());
            if self.below(8) == 0 {
                text[at + 1] = 0xff;
            }
        }
        text
    }
    /// Fields that suit `Everything` more often than not.
    fn fields(&mut self, depth: usize, out: &mut Vec<u8>) {
        let mut number = NUMBERS[self.below(NUMBERS.len())];
        for _ in 0..self.below(if depth == 0 { 12 } else { 5 }) {
            // Runs of the same field, fields in order, and jumps.
            match self.below(3) {
                0 => {}
                1 => number = number % 35 + 1,
                _ => number = NUMBERS[self.below(NUMBERS.len())],
            }
            let wire = match number {
                1..=4 | 6 | 11 | 26 | 33 => 0,
                8 | 27 | 35 | 536_870_911 => 1,
                9 => 5,
                18 | 19 | 25 => 3,
                40 => [0, 1, 2, 3, 5][self.below(5)],
                5 | 7 | 10 | 12 | 2047 if self.below(3) == 0 => {
                    if number == 7 {
                        5
                    } else {
                        0
                    }
                }
                _ => 2,
            };
            let wire = if self.below(200) == 0 && !MAPS.contains(&number) {
                self.below(8) as u32
            } else {
                wire
            };
            self.varint(u64::from(number << 3 | wire), out);
            match wire {
                0 => {
                    let value = self.number();
                    self.varint(value, out);
                }
                1 => out.put_u64_le(self.next()),
                5 => out.put_u32_le(self.next() as u32),
                3 => {
                    if depth < 4 {
                        self.fields(depth + 1, out);
                    }
                    let end = if self.below(100) == 0 { 5 } else { number };
                    self.varint(u64::from(end << 3 | 4), out);
                }
                _ => {
                    let mut body = Vec::new();
                    match number {
                        5 | 10 | 12 | 2047 => {
                            for _ in 0..self.below(30) {
                                let value = self.number();
                                self.varint(value, &mut body);
                            }
                        }
                        7 => {
                            body.extend((0..4 * self.below(9)).map(|i| i as u8));
                            if self.below(50) == 0 {
                                body.push(0);
                            }
                        }
                        13 | 14 | 21 | 34 | 1000 => body = self.text(),
                        16 | 20 | 22 | 17 | 24 | 30..=32 | 28 => self.small(number, &mut body),
                        _ if depth < 4 => self.fields(depth + 1, &mut body),
                        _ => {}
                    }
                    self.varint(body.len() as u64, out);
                    out.extend(body);
                }
            }
        }
    }
    /// Fields of the messages with one number and one text, and map entries.
    fn small(&mut self, number: u32, out: &mut Vec<u8>) {
        for _ in 0..self.below(4) {
            let tag = self.below(4) as u64;
            match (tag, number) {
                (1, 30) => {
                    let text = self.text();
                    self.varint(10, out);
                    self.varint(text.len() as u64, out);
                    out.extend(text);
                }
                (2, 30 | 32) => {
                    let mut body = Vec::new();
                    self.small(16, &mut body);
                    self.varint(18, out);
                    self.varint(body.len() as u64, out);
                    out.extend(body);
                }
                (2, 31) | (1 | 3, _) => {
                    self.varint(tag << 3, out);
                    let value = self.number();
                    self.varint(value, out);
                }
                (2, _) => {
                    let text = self.text();
                    self.varint(18, out);
                    self.varint(text.len() as u64, out);
                    out.extend(text);
                }
                _ => {}
            }
        }
    }
}

/// Equal, or equal but for a NaN. Maps print in any order, so that case
/// compares the characters.
fn same<M: PartialEq + Debug>(a: &M, b: &M) -> bool {
    let sorted = |message: &M| {
        let mut text = format!("{message:?}").into_bytes();
        text.sort_unstable();
        text
    };
    a == b || (format!("{a:?}").contains("NaN") && sorted(a) == sorted(b))
}

/// Prost and the fast path agree on `input`. Returns whether it is valid.
fn agree<M>(input: &[u8], strict: bool) -> bool
where
    M: FastMessage + ty::Wire + PartialEq + Debug,
{
    let expected = M::decode(input);
    let direct = decode_only::<M>(input);
    if let Some(direct) = &direct {
        let expected = expected.as_ref().expect("prost rejects this input");
        assert!(
            same(direct, expected),
            "{direct:?}\n{expected:?}\n{input:?}"
        );
    } else if strict {
        assert!(expected.is_err(), "prost accepts {input:?}: {expected:?}");
    }
    let shared = M::fast_decode(Bytes::copy_from_slice(input));
    match (&shared, &expected) {
        (Ok(shared), Ok(expected)) => assert!(same(shared, expected)),
        _ => assert_eq!(format!("{shared:?}"), format!("{expected:?}")),
    }
    let Ok(message) = expected else {
        return false;
    };
    let wire = message.encode_to_vec();
    assert_eq!(message.fast_encode_to_vec(), wire, "{message:?}");
    let mut buf = BytesMut::from(&b"before"[..]);
    message.fast_encode(&mut buf);
    assert_eq!(&buf[6..], wire);
    let mut exact = vec![0; wire.len()];
    message.fast_encode(&mut &mut exact[..]);
    assert_eq!(exact, wire);
    // No chunk is large enough for a whole message.
    let mut halves = (vec![0; wire.len() / 2], vec![0; wire.len().div_ceil(2)]);
    message.fast_encode(&mut (&mut halves.0[..]).chain_mut(&mut halves.1[..]));
    halves.0.append(&mut halves.1);
    assert_eq!(halves.0, wire);
    true
}

const ROUNDS: usize = if cfg!(miri) { 40 } else { 30_000 };

#[test]
fn random_messages_match_prost() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut valid = 0;
    for _ in 0..ROUNDS {
        let mut input = Vec::new();
        rng.fields(0, &mut input);
        valid += usize::from(agree::<Everything>(&input, true));
    }
    // The generator is only useful if it reaches past the first field.
    assert!(valid > ROUNDS / 3, "{valid} of {ROUNDS} inputs are valid");
    assert!(valid < ROUNDS, "no input is damaged");
}

#[test]
fn damaged_messages_match_prost() {
    let mut rng = Rng(77);
    for _ in 0..ROUNDS / 2 {
        let mut input = Vec::new();
        rng.fields(0, &mut input);
        if input.is_empty() {
            continue;
        }
        match rng.below(3) {
            0 => input.truncate(rng.below(input.len())),
            1 => {
                let at = rng.below(input.len());
                input[at] = rng.next() as u8;
            }
            _ => {
                let at = rng.below(input.len());
                input.insert(at, rng.next() as u8);
            }
        }
        agree::<Everything>(&input, false);
        agree::<Shared>(&input, true);
        agree::<Leaf>(&input, true);
        agree::<Outside2>(&input, true);
    }
}

/// `Outside` with both derives.
#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct Outside2 {
    #[prost(int32)]
    n: i32,
    #[prost(string)]
    s: String,
    #[prost(message, optional, boxed, tag = "3")]
    next: Option<Box<Outside2>>,
}

fn nested(levels: usize, inner: &[u8], group: bool) -> Vec<u8> {
    let mut body = inner.to_vec();
    for _ in 0..levels {
        let mut outer = Vec::new();
        if group {
            outer.extend([0x93, 0x01]);
            outer.extend(&body);
            outer.extend([0x94, 0x01]);
        } else {
            outer.push(0x7a);
            prost::encoding::encode_varint(body.len() as u64, &mut outer);
            outer.extend(&body);
        }
        body = outer;
    }
    body
}

#[test]
#[cfg_attr(miri, ignore = "a hundred levels take minutes")]
fn recursion_limit_matches_prost() {
    let unknown: &[u8] = &[0xc0, 0x02, 0x00];
    let outside: &[u8] = &[0x8a, 0x01, 0x04, 0x1a, 0x02, 0x1a, 0x00];
    let entry: &[u8] = &[0xf2, 0x01, 0x02, 0x12, 0x00];
    let mut accepted = 0;
    let first = 90;
    for levels in first..102 {
        for inner in [&[8, 1][..], unknown, outside, entry] {
            for group in [false, true] {
                let input = nested(levels, inner, group);
                accepted += usize::from(agree::<Everything>(&input, true));
            }
        }
    }
    assert!(accepted > 0 && accepted < (102 - first) * 8, "{accepted}");
    // Unknown groups count too.
    for levels in first..102 {
        let mut input = [0xc3, 0x02].repeat(levels);
        input.extend([0xc4, 0x02].repeat(levels));
        agree::<Everything>(&input, true);
    }
}

/// Input decides how deep the decoder recurses, also in debug builds.
#[test]
#[cfg_attr(miri, ignore = "a hundred levels take minutes")]
fn the_deepest_input_needs_little_stack() {
    let input = nested(99, &[8, 1], false);
    let decode = move || {
        let message = decode_only::<Everything>(&input).unwrap();
        assert_eq!(message.fast_encode_to_vec(), message.encode_to_vec());
    };
    let thread = std::thread::Builder::new().stack_size(768 * 1024);
    thread.spawn(decode).unwrap().join().unwrap();
}

#[test]
fn context_table_covers_every_depth() {
    let table = ty::contexts();
    assert!(table.len() == 1 || table.len() == ty::DEPTH as usize + 1);
}

#[test]
fn overlong_and_overflowing_varints_match_prost() {
    let step = if cfg!(miri) { 5 } else { 1 };
    for tag in [0x08, 0x10, 0x3a, 0x2a, 0x52, 0x62]
        .into_iter()
        .step_by(step)
    {
        for len in (1..12).rev().step_by(step) {
            for last in [0, 1, 2, 0x7f, 0x80] {
                let mut value = vec![0x80; len];
                value[len - 1] = last;
                for before in [0, 1, 7, 8, 9] {
                    let mut body = vec![1; before];
                    body.extend(&value);
                    body.extend([5, 6]);
                    let mut input = vec![tag];
                    if tag & 7 == 2 {
                        input.push(body.len() as u8);
                        input.extend(&body);
                    } else {
                        input.extend(&value);
                    }
                    agree::<Everything>(&input, true);
                }
            }
        }
    }
}

#[test]
fn varints_round_trip_at_every_width() {
    let step = if cfg!(miri) { 9 } else { 1 };
    for shift in (0..64).step_by(step) {
        for value in [1_u64 << shift, (1 << shift) - 1, u64::MAX >> shift] {
            let message = Everything {
                i64_: Some(value as i64),
                u64_: value,
                far: vec![value; 70],
                s64: vec![value as i64],
                ..Everything::default()
            };
            let wire = message.encode_to_vec();
            assert_eq!(message.fast_encode_to_vec(), wire);
            assert_eq!(decode_only::<Everything>(&wire).unwrap(), message);
        }
    }
}

#[test]
fn large_messages_cross_the_scratch_buffer() {
    let sizes = [1025, 9000, 1000, 1023, 1024, 4060, 8160, 8192, 20_000];
    let counts = [3, 1, 40];
    // Miri takes a millisecond for each varint.
    let (sizes, counts, shrink) = if cfg!(miri) {
        (&sizes[..2], &counts[..1], 50)
    } else {
        (&sizes[..], &counts[..], 1)
    };
    for &size in sizes {
        for &count in counts {
            let leaf = Leaf {
                a: -5,
                b: "z".repeat(size / count),
            };
            let message = Everything {
                leaves: vec![leaf.clone(); count],
                far: (0..size as u64 / shrink).collect(),
                f32_: vec![7; size / shrink as usize],
                tree: Some(Box::new(Everything {
                    strings: vec!["y".repeat(size)],
                    ..Everything::default()
                })),
                choice: Some(Choice::Leaf(leaf)),
                ..Everything::default()
            };
            assert!(agree::<Everything>(&message.encode_to_vec(), true));
        }
    }
}

#[test]
fn negative_zero_and_nan_match_prost() {
    for double in [-0.0, f64::NAN, 1.5] {
        let message = Everything {
            double,
            ..Everything::default()
        };
        assert_eq!(message.fast_encode_to_vec(), message.encode_to_vec());
    }
}

#[test]
fn shared_bytes_alias_the_input() {
    let message = Shared {
        one: Bytes::from_static(b"payload"),
        many: vec![Bytes::new(), Bytes::from_static(b"more")],
        next: None,
    };
    let input = Bytes::from(message.encode_to_vec());
    let decoded = Shared::fast_decode(input.clone()).unwrap();
    assert_eq!(decoded, message);
    assert!(input.as_ptr_range().contains(&decoded.one.as_ptr()));
    assert!(input.as_ptr_range().contains(&decoded.many[1].as_ptr()));
}

#[test]
fn a_moved_buffer_restarts_the_decode() {
    let input = Shared {
        one: vec![1; 100].into(),
        ..Shared::default()
    }
    .encode_to_vec();
    let mut promote = || Bytes::copy_from_slice(&input);
    let mut cx = read::Cx {
        in_group: false,
        backing: read::Backing::Lazy {
            base: input.as_ptr(),
            promote: &mut promote,
        },
    };
    assert!(!super::read(&mut Shared::default(), &input, &mut cx));
    assert!(matches!(cx.backing, read::Backing::Moved(_)));
}

#[test]
fn copy_handles_every_short_length() {
    let from: Vec<u8> = (0..80).collect();
    for len in 0..from.len() {
        let mut to = vec![0xff; len + 2];
        // SAFETY: `to` has room for `len` bytes after the first.
        unsafe { write::copy(from.as_ptr(), to.as_mut_ptr().add(1), len) };
        assert_eq!(to[1..=len], from[..len]);
        assert_eq!((to[0], to[len + 1]), (0xff, 0xff));
    }
}

/// Send messages through the tonic codec and compare the frames and values
/// with those of tonic's prost codec.
#[tokio::test]
async fn frames_match_prost() {
    use tonic::codec::{Codec, EncodeBody, Streaming};

    let mut codec = super::FastProstCodec::<Shared, Shared>::default();
    let messages: Vec<Shared> = (0..20)
        .map(|i| Shared {
            one: vec![i as u8; i * 97].into(),
            many: vec![vec![1; i % 3].into(); i],
            next: (i % 2 == 0).then(Box::default),
        })
        .collect();
    let mut body = || {
        let items = messages.clone().into_iter().map(Ok);
        EncodeBody::new_client(codec.encoder(), tokio_stream::iter(items), None, None)
    };
    use futures_util::TryStreamExt;
    let mut codec = super::FastProstCodec::<Shared, Shared>::default();
    let stream = Streaming::new_request(codec.decoder(), body(), None, None);
    let decoded: Vec<Shared> = stream.try_collect().await.unwrap();
    assert_eq!(decoded, messages);
}

#[test]
fn well_known_types_match_prost() {
    use prost_types::value::Kind;
    let value = prost_types::Struct {
        fields: [
            ("a", Kind::NumberValue(1.5)),
            ("b", Kind::StringValue("x".into())),
            ("c", Kind::NullValue(0)),
            (
                "d",
                Kind::ListValue(prost_types::ListValue {
                    values: vec![Kind::BoolValue(true).into()],
                }),
            ),
        ]
        .map(|(name, kind)| (name.to_owned(), kind.into()))
        .into(),
    };
    assert!(agree::<prost_types::Struct>(&value.encode_to_vec(), true));
    let time = prost_types::Timestamp {
        seconds: -1,
        nanos: 999,
    };
    assert!(agree::<prost_types::Timestamp>(&time.encode_to_vec(), true));
    for input in [&[][..], &[8, 5], &[16, 5], &[10, 1, b'x'], &[8], &[12]] {
        agree::<i64>(input, true);
        agree::<bool>(input, true);
        agree::<String>(input, true);
        agree::<Bytes>(input, true);
        agree::<()>(input, true);
    }
}

#[test]
fn empty_input_is_the_default() {
    assert!(agree::<Everything>(&[], true));
    assert!(!Bytes::new().has_remaining());
}

/// Written by hand, with a length that is off by `ERROR`.
#[derive(Clone, Debug, Default, PartialEq, FastMessage)]
struct WrongLength<const ERROR: isize> {
    #[prost(string, tag = "1")]
    text: String,
    /// More than a few elements select the back-to-front encoder.
    #[prost(string, repeated, tag = "2")]
    more: Vec<String>,
}

impl<const ERROR: isize> Message for WrongLength<ERROR> {
    fn encode_raw(&self, buf: &mut impl BufMut) {
        prost::encoding::string::encode(1, &self.text, buf);
        prost::encoding::string::encode_repeated(2, &self.more, buf);
    }
    fn merge_field(
        &mut self,
        tag: u32,
        wire_type: prost::encoding::WireType,
        buf: &mut impl Buf,
        ctx: prost::encoding::DecodeContext,
    ) -> Result<(), prost::DecodeError> {
        match tag {
            1 => prost::encoding::string::merge(wire_type, &mut self.text, buf, ctx),
            _ => prost::encoding::string::merge_repeated(wire_type, &mut self.more, buf, ctx),
        }
    }
    fn encoded_len(&self) -> usize {
        let len = prost::encoding::string::encoded_len(1, &self.text)
            + prost::encoding::string::encoded_len_repeated(2, &self.more);
        len.saturating_add_signed(ERROR)
    }
    fn clear(&mut self) {}
}

#[test]
fn a_wrong_encoded_len_stays_in_bounds() {
    fn check<const ERROR: isize>(size: usize) {
        for more in [0, 9] {
            let message = WrongLength::<ERROR> {
                text: "w".repeat(size),
                more: vec!["more".into(); more],
            };
            // Prost trusts the length only for its first allocation.
            let mut wire = Vec::new();
            message.encode_raw(&mut wire);
            assert_eq!(message.fast_encode_to_vec(), wire);
        }
    }
    check::<-3>(40);
    check::<3>(40);
    check::<3>(10_000);
    let short = std::panic::catch_unwind(|| check::<-3>(10_000));
    assert!(short.is_err(), "the region was too small");
}

/// Prost's code only, with a length that is off by `error`.
#[derive(Clone, Debug, Default, PartialEq)]
struct WrongOutside {
    text: String,
    error: isize,
}

impl Message for WrongOutside {
    fn encode_raw(&self, buf: &mut impl BufMut) {
        prost::encoding::string::encode(1, &self.text, buf);
    }
    fn merge_field(
        &mut self,
        _: u32,
        wire_type: prost::encoding::WireType,
        buf: &mut impl Buf,
        ctx: prost::encoding::DecodeContext,
    ) -> Result<(), prost::DecodeError> {
        prost::encoding::string::merge(wire_type, &mut self.text, buf, ctx)
    }
    fn encoded_len(&self) -> usize {
        prost::encoding::string::encoded_len(1, &self.text).saturating_add_signed(self.error)
    }
    fn clear(&mut self) {}
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct HasOutside {
    #[prost(message, optional, tag = "1")]
    one: Option<WrongOutside>,
    #[prost(int32, tag = "2")]
    n: i32,
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct HasOutsides {
    #[prost(message, repeated, tag = "1")]
    many: Vec<WrongOutside>,
}

#[test]
fn a_wrong_nested_length_matches_prost() {
    for error in [-3, 0, 3] {
        for size in [5, 200] {
            let outside = WrongOutside {
                text: "w".repeat(size),
                error,
            };
            let one = HasOutside {
                one: Some(outside.clone()),
                n: 7,
            };
            let many = HasOutsides {
                many: vec![outside; 6],
            };
            let mut wire = Vec::new();
            one.encode_raw(&mut wire);
            assert_eq!(one.fast_encode_to_vec(), wire, "{error} {size}");
            wire.clear();
            many.encode_raw(&mut wire);
            assert_eq!(many.fast_encode_to_vec(), wire, "{error} {size}");
        }
    }
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct Shallow {
    #[prost(message, optional, tag = "1")]
    leaf: Option<Leaf>,
    #[prost(message, optional, tag = "2")]
    outside: Option<Outside>,
    #[prost(uint64, tag = "3")]
    n: u64,
}

#[test]
fn nested_lengths_of_every_width_match_prost() {
    // The in-place encoder leaves one byte for a nested length.
    for size in (0..300).chain(16_300..16_400).step_by(3) {
        let message = Shallow {
            leaf: Some(Leaf {
                a: -5,
                b: "n".repeat(size),
            }),
            outside: Some(Outside {
                s: "o".repeat(size),
                ..Outside::default()
            }),
            n: u64::MAX >> (size % 64),
        };
        let wire = message.encode_to_vec();
        assert_eq!(message.fast_encode_to_vec(), wire, "{size}");
        let mut buf = BytesMut::from(&b"head"[..]);
        message.fast_encode(&mut buf);
        assert_eq!(buf[4..], wire, "{size}");
    }
}

#[derive(Clone, PartialEq, prost::Message, FastMessage)]
struct LastBytes {
    #[prost(string, tag = "1")]
    a: String,
    #[prost(int32, tag = "2")]
    b: i32,
    #[prost(group, optional, tag = "3")]
    group: Option<Shared>,
    #[prost(bytes = "bytes", tag = "4")]
    last: Bytes,
}

/// Decode as from a receive buffer that becomes shared on demand. Returns
/// what is left of the buffer.
fn decode_lazily<'a>(
    input: &'a Bytes,
    promote: &'a mut dyn FnMut() -> Bytes,
) -> (Option<LastBytes>, read::Backing<'a>) {
    let mut cx = read::Cx {
        in_group: false,
        backing: read::Backing::Lazy {
            base: input.as_ptr(),
            promote,
        },
    };
    let mut message = LastBytes::default();
    let accepted = super::read(&mut message, input, &mut cx);
    (accepted.then_some(message), cx.backing)
}

#[test]
fn the_last_field_takes_the_buffer() {
    let message = LastBytes {
        a: "first".into(),
        last: vec![7; 100].into(),
        ..LastBytes::default()
    };
    let once = message.encode_to_vec();
    // A second value replaces the first, which dies during the decode.
    for input in [once.clone(), once.repeat(2)] {
        let input = Bytes::from(input);
        let mut promote = || input.clone();
        let (decoded, backing) = decode_lazily(&input, &mut promote);
        let decoded = decoded.unwrap();
        assert!(matches!(backing, read::Backing::Taken));
        assert_eq!(decoded, message);
        assert_eq!(decoded.last.as_ptr_range().end, input.as_ptr_range().end);
    }
}

#[test]
fn a_group_cut_off_after_bytes_keeps_its_input() {
    let mut input = vec![3 << 3 | 3, 1 << 3 | 2, 100];
    input.extend([1; 100]);
    let input = Bytes::from(input);
    let mut promote = || input.clone();
    let (decoded, backing) = decode_lazily(&input, &mut promote);
    assert_eq!(decoded, None);
    // Prost describes the error from this.
    assert!(matches!(backing, read::Backing::Shared(bytes) if bytes == input));
    let expected = LastBytes::decode(input.clone()).unwrap_err();
    let actual = LastBytes::fast_decode(input).unwrap_err();
    assert_eq!(actual.to_string(), expected.to_string());
}

/// Prost keeps one value for a repeated key, so many copies of an entry must
/// not make room for as many values.
#[test]
fn repeated_map_keys_do_not_reserve_room() {
    let entries = if cfg!(miri) { 300 } else { 100_000 };
    let mut input = vec![0xf2, 0x01, 0x00].repeat(entries);
    assert!(agree::<Everything>(&input, true));
    let message = decode_only::<Everything>(&input).unwrap();
    assert_eq!(message.map.len(), 1);
    assert!(message.map.capacity() < 4096, "{}", message.map.capacity());
    // Distinct keys still all fit.
    for key in 0..200_u8 {
        input.extend([
            0xf2,
            0x01,
            0x04,
            0x0a,
            0x02,
            b'a' + key / 26,
            b'a' + key % 26,
        ]);
    }
    assert_eq!(decode_only::<Everything>(&input).unwrap().map.len(), 201);
}

/// An encoder that an application writes itself.
#[derive(Clone, Debug, Default, PartialEq)]
struct Handmade(Outside);

impl Message for Handmade {
    fn encode_raw(&self, _: &mut impl BufMut) {
        panic!("the codec has to call `fast_encode`");
    }
    fn merge_field(
        &mut self,
        tag: u32,
        wire_type: prost::encoding::WireType,
        buf: &mut impl Buf,
        ctx: prost::encoding::DecodeContext,
    ) -> Result<(), prost::DecodeError> {
        self.0.merge_field(tag, wire_type, buf, ctx)
    }
    fn encoded_len(&self) -> usize {
        self.0.encoded_len()
    }
    fn clear(&mut self) {
        self.0.clear();
    }
}

impl FastMessage for Handmade {
    fn fast_encode<B: BufMut>(&self, buf: &mut B) {
        self.0.encode_raw(buf);
    }
}

#[tokio::test]
async fn the_codec_calls_a_handwritten_encoder() {
    use futures_util::TryStreamExt;
    use tonic::codec::{Codec, EncodeBody, Streaming};

    let message = Handmade(Outside {
        n: 5,
        ..Outside::default()
    });
    let mut codec = super::FastProstCodec::<Handmade, Handmade>::default();
    let items = tokio_stream::iter([Ok(message.clone())]);
    let body = EncodeBody::new_client(codec.encoder(), items, None, None);
    let stream = Streaming::new_request(codec.decoder(), body, None, None);
    let decoded: Vec<Handmade> = stream.try_collect().await.unwrap();
    assert_eq!(decoded, [message]);
}

/// Counts how many of it exist on this thread, and rejects every field.
#[derive(Debug)]
struct Counted;

thread_local! {
    static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Default for Counted {
    fn default() -> Self {
        COUNTED.set(COUNTED.get() + 1);
        Self
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        COUNTED.set(COUNTED.get() - 1);
    }
}

impl Message for Counted {
    fn encode_raw(&self, _: &mut impl BufMut) {}
    fn merge_field(
        &mut self,
        _: u32,
        _: prost::encoding::WireType,
        _: &mut impl Buf,
        _: prost::encoding::DecodeContext,
    ) -> Result<(), prost::DecodeError> {
        assert_eq!(COUNTED.get(), 1, "the first partial message still exists");
        prost::encoding::decode_varint(&mut &[][..]).map(|_| ())
    }
    fn encoded_len(&self) -> usize {
        0
    }
    fn clear(&mut self) {}
}

impl ty::Wire for Counted {
    fn merge<'a>(
        &mut self,
        _: read::Cur<'a>,
        _: u32,
        _: u32,
        _: &mut read::Cx<'a>,
    ) -> Option<read::Cur<'a>> {
        None
    }
    fn write(&self, _: &mut write::Writer<'_>) {}
}

impl FastMessage for Counted {
    fn __decode_frame(buf: &mut tonic::codec::DecodeBuf<'_>) -> Result<Self, prost::DecodeError> {
        super::__private::decode_frame(buf)
    }
}

/// The fallback to prost must not double the memory of a rejected message.
#[tokio::test]
async fn a_rejected_message_is_dropped_before_the_fallback() {
    use futures_util::TryStreamExt;
    use tonic::codec::{Codec, EncodeBody, Streaming};

    let input = Bytes::from_static(&[8, 1]);
    assert!(super::__private::decode::<Counted>(input).is_err());

    let mut codec = super::FastProstCodec::<Leaf, Counted>::default();
    let items = tokio_stream::iter([Ok(Leaf {
        a: 1,
        ..Leaf::default()
    })]);
    let body = EncodeBody::new_client(codec.encoder(), items, None, None);
    let stream = Streaming::new_request(codec.decoder(), body, None, None);
    let decoded: Result<Vec<Counted>, _> = stream.try_collect().await;
    assert!(decoded.is_err());
    assert_eq!(COUNTED.get(), 0);
}
