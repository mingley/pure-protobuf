//! One codec per protobuf field type, and the field shapes built on them.
//!
//! Without optimization, a function inlined by force leaves all of its locals
//! in the frame of its caller. A message with many fields then needs 30 KB of
//! stack per level, and a hundred levels of input overflow the 2 MB of a Tokio
//! worker. So the decoder forces nothing inline in debug builds.

use super::read::{CONTINUATION, Cur, Cx};
use super::write::{Flat, Writer};
use bytes::Bytes;
use pbrs::rt::{self, PackedCodec};
use prost::encoding::{DecodeContext, WireType};
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasher, Hash};
use std::marker::PhantomData;
use std::sync::LazyLock;

/// A message that `#[derive(FastMessage)]` can read and write directly.
pub trait Wire: Sized {
    /// Merge fields until the input ends, or until the key `close` if it is
    /// not 0. `depth` is prost's remaining recursion count.
    fn merge<'a>(
        &mut self,
        cur: Cur<'a>,
        depth: u32,
        close: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>>;
    /// Whether the message is little more than one shared `bytes` field.
    /// Prost splits that off the receive buffer with no work to save.
    const SHARED: bool = false;
    /// Write all fields, last one first.
    fn write(&self, w: &mut Writer<'_>);
    /// Whether the message has a few plain fields and nothing that needs a
    /// computed length. [`Self::tiny`] is then always true.
    const FLAT: bool = false;
    /// Whether setting up the back-to-front encoder costs more than it
    /// saves. Must not take longer for larger values.
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn tiny(&self) -> bool {
        false
    }
    /// Whether tiny values go to [`Self::write_flat`]. Prost encodes the
    /// others.
    const IN_PLACE: bool = false;
    /// Whether a tiny value has only numbers, which are quicker to write
    /// than to measure.
    const NUMBERS: bool = false;
    /// Write all fields, first one first.
    #[inline]
    fn write_flat(&self, _: &mut Flat<'_>) {}
}

impl<M: Wire> Wire for Box<M> {
    #[inline]
    fn merge<'a>(
        &mut self,
        cur: Cur<'a>,
        depth: u32,
        close: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        (**self).merge(cur, depth, close, cx)
    }
    #[inline]
    fn write(&self, w: &mut Writer<'_>) {
        (**self).write(w);
    }
    const FLAT: bool = M::FLAT;
    #[inline]
    fn write_flat(&self, w: &mut Flat<'_>) {
        (**self).write_flat(w);
    }
}

/// A oneof enum with direct support.
pub trait WireOneof: Sized {
    /// Merge the variant whose full key is `tag`. Prost gives every oneof an
    /// inherent `merge`.
    fn merge_oneof<'a>(
        slot: &mut Option<Self>,
        tag: u32,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>>;
    /// Write the current variant.
    fn write(&self, w: &mut Writer<'_>);
    /// As [`Wire::FLAT`]: every variant is a plain field.
    const FLAT: bool = false;
    /// As [`Wire::tiny`].
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn tiny(&self) -> bool {
        true
    }
    /// Write the current variant, front to back.
    #[inline]
    fn write_flat(&self, _: &mut Flat<'_>) {}
}

/// How to read and write one protobuf field type.
pub trait Ty: Copy {
    /// The Rust type of the value.
    type T;
    /// Wire type of an unpacked value.
    const WIRE: u32;
    /// Read the value after its key.
    fn merge<'a>(
        self,
        value: &mut Self::T,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>>;
    /// Write the value and the key before it.
    fn put(self, value: &Self::T, tag: u32, w: &mut Writer<'_>);
}

/// A type that [`Wire::write_flat`] can write.
pub trait Plain: Ty {
    /// Whether every value of the type may be part of a tiny message.
    const TINY: bool = true;
    /// Write the value after its key.
    fn value_flat(self, value: &Self::T, w: &mut Flat<'_>);
    /// Write the key and the value.
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put_flat(self, value: &Self::T, tag: u32, w: &mut Flat<'_>) {
        w.tag(tag);
        self.value_flat(value, w);
    }
}

/// A numeric type, which can be packed.
pub trait Packed: Ty {
    /// Append all values of one run.
    fn merge_packed(self, values: &mut Vec<Self::T>, run: Cur<'_>) -> Option<()>;
    /// Write the values without a length.
    fn put_packed(self, values: &[Self::T], w: &mut Writer<'_>);
}

/// Whether a varint of ten bytes ends in a byte above 1. Prost rejects
/// it. The run decoder in pbrs drops the extra bits, as Google's does.
fn overflows(bytes: &[u8]) -> bool {
    const LANES: usize = 32;
    let mut rest = bytes;
    // Skip blocks where no nine continuation bytes start.
    while let Some(block) = rest.first_chunk::<{ LANES + 8 }>() {
        let mut nine = [0x80; LANES];
        for shift in 0..9 {
            for (lane, byte) in nine.iter_mut().zip(block.iter().skip(shift)) {
                *lane &= byte;
            }
        }
        if nine.iter().fold(0, |bits, lane| bits | lane) != 0 {
            break;
        }
        rest = rest.get(LANES..).unwrap_or_default();
    }
    overflows_from(rest)
}

fn overflows_from(bytes: &[u8]) -> bool {
    // Bit `i` of `continued` is the continuation bit of byte `i - 9` of
    // the current word, so the low nine bits belong to earlier bytes.
    let mut continued = 0_u64;
    let mut check = |word: u64| {
        let ones = (word & CONTINUATION) >> 7;
        let mask = ones.wrapping_mul(0x0102_0408_1020_4080) >> 56;
        continued |= mask << 9;
        // Keep a bit only if it starts nine set bits.
        let mut nine = continued & (continued >> 1);
        nine &= nine >> 2;
        nine &= nine >> 4;
        nine &= continued >> 8;
        continued >>= 8;
        // Set the top bit of every byte above 1. No sum carries.
        let large = (((word >> 1) & !CONTINUATION) + !CONTINUATION) & CONTINUATION;
        let large = (large >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        nine & large != 0
    };
    let (words, tail) = bytes.as_chunks::<8>();
    if words.iter().any(|&word| check(u64::from_le_bytes(word))) {
        return true;
    }
    let mut last = [0; 8];
    for (to, from) in last.iter_mut().zip(tail) {
        *to = *from;
    }
    check(u64::from_le_bytes(last))
}

#[inline]
fn merge_varints<P: PackedCodec>(
    values: &mut Vec<P::Elem>,
    run: Cur<'_>,
    from_wire: impl Fn(u64) -> P::Elem,
) -> Option<()> {
    let bytes = run.as_slice();
    if bytes.len() < 16 {
        values.reserve(bytes.iter().filter(|&&byte| byte < 0x80).count());
        let mut cur = run;
        while cur.remaining() != 0 {
            let (value, rest) = cur.varint()?;
            values.push(from_wire(value));
            cur = rest;
        }
        return Some(());
    }
    if overflows(bytes) {
        return None;
    }
    P::decode(bytes, values).ok()
}

macro_rules! varint {
    ($($(#[$doc:meta])* $name:ident($t:ty, $packed:ident): |$from:ident| $from_wire:expr, |$to:ident| $to_wire:expr;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name;

        impl Ty for $name {
            type T = $t;
            const WIRE: u32 = 0;
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn merge<'a>(self, value: &mut $t, cur: Cur<'a>, _: u32, _: &mut Cx<'a>) -> Option<Cur<'a>> {
                let ($from, rest) = cur.varint()?;
                *value = $from_wire;
                Some(rest)
            }
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn put(self, &$to: &$t, tag: u32, w: &mut Writer<'_>) {
                w.varint_field($to_wire, tag);
            }
        }

        impl Plain for $name {
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn value_flat(self, &$to: &$t, w: &mut Flat<'_>) {
                w.varint($to_wire);
            }
        }

        impl Packed for $name {
            fn merge_packed(self, values: &mut Vec<$t>, run: Cur<'_>) -> Option<()> {
                merge_varints::<rt::$packed>(values, run, |$from| $from_wire)
            }
            fn put_packed(self, values: &[$t], w: &mut Writer<'_>) {
                w.varints(values, |$to| $to_wire);
            }
        }
    )*};
}

varint! {
    /// `int32` and enumerations.
    Int32(i32, VarintI32): |v| v as i32, |v| v as u64;
    /// `int64`.
    Int64(i64, VarintI64): |v| v as i64, |v| v as u64;
    /// `uint32`.
    Uint32(u32, VarintU32): |v| v as u32, |v| u64::from(v);
    /// `uint64`.
    Uint64(u64, VarintU64): |v| v, |v| v;
    /// `sint32`.
    Sint32(i32, ZigZag32): |v| ((v as u32) >> 1) as i32 ^ -((v & 1) as i32), |v| u64::from(((v << 1) ^ (v >> 31)) as u32);
    /// `sint64`.
    Sint64(i64, ZigZag64): |v| (v >> 1) as i64 ^ -((v & 1) as i64), |v| ((v << 1) ^ (v >> 63)) as u64;
    /// `bool`.
    Bool(bool, Bools): |v| v != 0, |v| u64::from(v);
}

macro_rules! fixed {
    ($($(#[$doc:meta])* $name:ident($t:ty, $wire:literal);)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug)]
        pub struct $name;

        impl Ty for $name {
            type T = $t;
            const WIRE: u32 = $wire;
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn merge<'a>(self, value: &mut $t, cur: Cur<'a>, _: u32, _: &mut Cx<'a>) -> Option<Cur<'a>> {
                let (bytes, rest) = cur.array()?;
                *value = <$t>::from_le_bytes(bytes);
                Some(rest)
            }
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn put(self, value: &$t, tag: u32, w: &mut Writer<'_>) {
                w.fixed_field(value.to_le_bytes(), tag);
            }
        }

        impl Plain for $name {
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn value_flat(self, value: &$t, w: &mut Flat<'_>) {
                w.fixed(value.to_le_bytes());
            }
        }

        impl Packed for $name {
            fn merge_packed(self, values: &mut Vec<$t>, run: Cur<'_>) -> Option<()> {
                let (chunks, tail) = run.as_slice().as_chunks();
                if !tail.is_empty() {
                    return None;
                }
                values.extend(chunks.iter().map(|&bytes| <$t>::from_le_bytes(bytes)));
                Some(())
            }
            fn put_packed(self, values: &[$t], w: &mut Writer<'_>) {
                const N: usize = 128;
                if cfg!(target_endian = "little") {
                    // SAFETY: these number types have no padding, and any
                    // byte is a valid `u8`.
                    w.bytes(unsafe {
                        std::slice::from_raw_parts(values.as_ptr().cast(), size_of_val(values))
                    });
                    return;
                }
                for block in values.rchunks(N) {
                    let mut bytes = [[0; size_of::<$t>()]; N];
                    for (bytes, value) in bytes.iter_mut().zip(block) {
                        *bytes = value.to_le_bytes();
                    }
                    w.bytes(bytes.as_flattened().get(..size_of_val(block)).unwrap_or_default());
                }
            }
        }
    )*};
}

fixed! {
    /// `float`.
    Float(f32, 5);
    /// `double`.
    Double(f64, 1);
    /// `fixed32`.
    Fixed32(u32, 5);
    /// `fixed64`.
    Fixed64(u64, 1);
    /// `sfixed32`.
    Sfixed32(i32, 5);
    /// `sfixed64`.
    Sfixed64(i64, 1);
}

/// `string`.
#[derive(Clone, Copy, Debug)]
pub struct Str;

impl Ty for Str {
    type T = String;
    const WIRE: u32 = 2;
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn merge<'a>(
        self,
        value: &mut String,
        cur: Cur<'a>,
        _: u32,
        _: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        let (field, rest) = cur.delimited()?;
        *value = string(field.as_slice())?;
        Some(rest)
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(self, value: &String, tag: u32, w: &mut Writer<'_>) {
        w.bytes_field(value.as_bytes(), tag);
    }
}

#[inline]
fn string(bytes: &[u8]) -> Option<String> {
    let copied = if bytes.len() <= 32 {
        let mut out = Vec::with_capacity(bytes.len());
        // SAFETY: the new allocation holds `len` bytes and overlaps
        // nothing, and the copy initializes them.
        let ascii = unsafe {
            let bits = super::write::copy_short(bytes.as_ptr(), out.as_mut_ptr(), bytes.len());
            out.set_len(bytes.len());
            bits & CONTINUATION == 0
        };
        if !ascii && std::str::from_utf8(bytes).is_err() {
            return None;
        }
        out
    } else {
        let valid = if bytes.len() < 64 {
            std::str::from_utf8(bytes).is_ok()
        } else {
            simdutf8::basic::from_utf8(bytes).is_ok()
        };
        if !valid {
            return None;
        }
        bytes.to_vec()
    };
    // SAFETY: just validated.
    Some(unsafe { String::from_utf8_unchecked(copied) })
}

/// `bytes` as `Vec<u8>`.
#[derive(Clone, Copy, Debug)]
pub struct BytesVec;

impl Ty for BytesVec {
    type T = Vec<u8>;
    const WIRE: u32 = 2;
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn merge<'a>(
        self,
        value: &mut Vec<u8>,
        cur: Cur<'a>,
        _: u32,
        _: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        let (field, rest) = cur.delimited()?;
        *value = field.as_slice().to_vec();
        Some(rest)
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(self, value: &Vec<u8>, tag: u32, w: &mut Writer<'_>) {
        w.bytes_field(value, tag);
    }
}

/// `bytes` as [`Bytes`].
#[derive(Clone, Copy, Debug)]
pub struct BytesShared;

impl Ty for BytesShared {
    type T = Bytes;
    const WIRE: u32 = 2;
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn merge<'a>(
        self,
        value: &mut Bytes,
        cur: Cur<'a>,
        _: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        let (field, rest) = cur.delimited()?;
        *value = cx.share(field.as_slice())?;
        Some(rest)
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(self, value: &Bytes, tag: u32, w: &mut Writer<'_>) {
        w.bytes_field(value, tag);
    }
}

/// A Rust type for `bytes` fields.
pub trait BytesValue: Sized {
    /// Its codec.
    type Codec: Ty<T = Self>;
    /// The codec value.
    const CODEC: Self::Codec;
}

impl BytesValue for Vec<u8> {
    type Codec = BytesVec;
    const CODEC: BytesVec = BytesVec;
}

impl BytesValue for Bytes {
    type Codec = BytesShared;
    const CODEC: BytesShared = BytesShared;
}

/// The codec for a `bytes` field whose Rust type the attribute leaves out.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn any_bytes<T: BytesValue>() -> AnyBytes<T> {
    AnyBytes(PhantomData)
}

/// See [`any_bytes`].
#[derive(Debug)]
pub struct AnyBytes<T>(PhantomData<fn() -> T>);

impl<T> Clone for AnyBytes<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for AnyBytes<T> {}

impl<T: BytesValue> Ty for AnyBytes<T> {
    type T = T;
    const WIRE: u32 = 2;
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn merge<'a>(
        self,
        value: &mut T,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        T::CODEC.merge(value, cur, depth, cx)
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(self, value: &T, tag: u32, w: &mut Writer<'_>) {
        T::CODEC.put(value, tag, w);
    }
}

impl<T: BytesValue<Codec: Plain>> Plain for AnyBytes<T> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn value_flat(self, value: &T, w: &mut Flat<'_>) {
        T::CODEC.value_flat(value, w);
    }
}

macro_rules! plain_bytes {
    ($($name:ident: $t:ty,)*) => {$(
        impl Plain for $name {
            #[cfg_attr(not(debug_assertions), inline(always))]
            fn value_flat(self, value: &$t, w: &mut Flat<'_>) {
                w.bytes(value.as_ref());
            }
        }
    )*};
}
plain_bytes! {
    Str: String,
    BytesVec: Vec<u8>,
    BytesShared: Bytes,
}

/// A message field whose type has direct support.
#[derive(Debug)]
pub struct Native<M>(PhantomData<fn() -> M>);
/// A message field that prost reads and writes.
#[derive(Debug)]
pub struct Foreign<M>(PhantomData<fn() -> M>);
/// A group field with this field number.
#[derive(Clone, Copy, Debug)]
pub struct Group<K>(pub K, pub u32);

impl<M> Clone for Native<M> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<M> Copy for Native<M> {}
impl<M> Clone for Foreign<M> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<M> Copy for Foreign<M> {}

/// The two encodings of a message field.
pub trait MessageTy: Ty {
    /// Read fields through the end-group key of `number`.
    fn merge_group<'a>(
        self,
        value: &mut Self::T,
        number: u32,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>>;
    /// Write the fields between the two group keys.
    fn put_group(self, value: &Self::T, w: &mut Writer<'_>);
}

impl<M: Wire> Ty for Native<M> {
    type T = M;
    const WIRE: u32 = 2;
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn merge<'a>(
        self,
        value: &mut M,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        let (field, rest) = cur.delimited()?;
        value.merge(field, depth.checked_sub(1)?, 0, cx)?;
        Some(rest)
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(self, value: &M, tag: u32, w: &mut Writer<'_>) {
        let before = w.len();
        value.write(w);
        w.varint_field((w.len() - before) as u64, tag);
    }
}

impl<M: Wire> Plain for Native<M> {
    const TINY: bool = M::FLAT;
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn value_flat(self, value: &M, w: &mut Flat<'_>) {
        w.delimited(|w| value.write_flat(w));
    }
}

impl<M: Wire> MessageTy for Native<M> {
    fn merge_group<'a>(
        self,
        value: &mut M,
        number: u32,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        cx.in_group = true;
        value.merge(cur, depth.checked_sub(1)?, number << 3 | 4, cx)
    }
    fn put_group(self, value: &M, w: &mut Writer<'_>) {
        value.write(w);
    }
}

/// `CONTEXTS[depth]` has `depth` levels left.
static CONTEXTS: LazyLock<Vec<DecodeContext>> = LazyLock::new(|| {
    /// Records the context of a nested message.
    #[derive(Debug, Default)]
    struct Probe(Option<DecodeContext>);

    impl prost::Message for Probe {
        fn encode_raw(&self, _: &mut impl bytes::BufMut) {}
        fn merge_field(
            &mut self,
            _: u32,
            wire_type: WireType,
            buf: &mut impl bytes::Buf,
            ctx: DecodeContext,
        ) -> Result<(), prost::DecodeError> {
            self.0 = Some(ctx);
            // Not `skip_field`, which fails in the last context.
            let mut value = 0;
            prost::encoding::int32::merge(wire_type, &mut value, buf, DecodeContext::default())
        }
        fn encoded_len(&self) -> usize {
            0
        }
        fn clear(&mut self) {}
    }

    let mut contexts = vec![DecodeContext::default()];
    // With prost's `no-recursion-limit` every context is the same one.
    while UNLIMITED_DEPTH.is_none() {
        let Some(last) = contexts.last() else { break };
        let mut probe = Probe::default();
        let field: &[u8] = &[2, 8, 0];
        let wire = WireType::LengthDelimited;
        // At the limit this fails before it reaches the probe.
        let merged =
            prost::encoding::message::merge(wire, &mut probe, &mut { field }, last.clone());
        let Some(next) = merged.ok().and(probe.0) else {
            break;
        };
        contexts.push(next);
    }
    contexts.reverse();
    contexts
});

/// Set if the application turned prost's recursion limit off. The context
/// then has nothing to count.
const UNLIMITED_DEPTH: Option<u32> = if size_of::<DecodeContext>() == 0 {
    Some(u32::MAX)
} else {
    None
};

/// Prost's recursion count for a new decode.
pub(super) const DEPTH: u32 = match UNLIMITED_DEPTH {
    Some(depth) => depth,
    None => 100,
};

#[cfg(test)]
pub(super) fn contexts() -> &'static [DecodeContext] {
    &CONTEXTS
}

fn context(depth: u32) -> DecodeContext {
    // Without a limit there is one context for every depth.
    let index = CONTEXTS.len().min(depth as usize + 1) - 1;
    CONTEXTS.get(index).cloned().unwrap_or_default()
}

impl<M: prost::Message + Default> Ty for Foreign<M> {
    type T = M;
    const WIRE: u32 = 2;
    #[inline(never)]
    fn merge<'a>(self, value: &mut M, cur: Cur<'a>, depth: u32, _: &mut Cx<'a>) -> Option<Cur<'a>> {
        let mut buf = cur.as_slice();
        let wire = WireType::LengthDelimited;
        prost::encoding::message::merge(wire, value, &mut buf, context(depth)).ok()?;
        Some(cur.split(cur.remaining() - buf.len())?.1)
    }
    #[inline(never)]
    fn put(self, value: &M, tag: u32, w: &mut Writer<'_>) {
        // Prost writes `encoded_len` as the length, whatever follows.
        let len = value.encoded_len();
        w.foreign(len, value);
        w.varint_field(len as u64, tag);
    }
}

impl<M: prost::Message + Default> Plain for Foreign<M> {
    #[inline]
    fn value_flat(self, value: &M, w: &mut Flat<'_>) {
        let len = value.encoded_len();
        w.varint(len as u64);
        w.foreign(len, value);
    }
}

impl<M: prost::Message + Default> MessageTy for Foreign<M> {
    fn merge_group<'a>(
        self,
        value: &mut M,
        number: u32,
        cur: Cur<'a>,
        depth: u32,
        _: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        let mut buf = cur.as_slice();
        let wire = WireType::StartGroup;
        prost::encoding::group::merge(number, wire, value, &mut buf, context(depth)).ok()?;
        Some(cur.split(cur.remaining() - buf.len())?.1)
    }
    fn put_group(self, value: &M, w: &mut Writer<'_>) {
        w.foreign(value.encoded_len(), value);
    }
}

impl<K: MessageTy> Ty for Group<K> {
    type T = K::T;
    const WIRE: u32 = 3;
    fn merge<'a>(
        self,
        value: &mut K::T,
        cur: Cur<'a>,
        depth: u32,
        cx: &mut Cx<'a>,
    ) -> Option<Cur<'a>> {
        self.0.merge_group(value, self.1, cur, depth, cx)
    }
    fn put(self, value: &K::T, tag: u32, w: &mut Writer<'_>) {
        w.tag(tag + 1);
        self.0.put_group(value, w);
        w.tag(tag);
    }
}

// Choose `Native` or `Foreign` for a field type without specialization.
// Generated code calls `(&probe).kind()` with both traits in scope. The
// by-value candidate for `&Probe<T>` is `NativeKind`, which exists only if
// `T: Wire`. Otherwise method lookup borrows once more and finds
// `ForeignKind`.

/// The type of a field, without a value.
#[derive(Debug)]
pub struct Probe<T>(PhantomData<fn() -> T>);

/// The type of a field.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn probe<T>(_: &T) -> Probe<T> {
    Probe(PhantomData)
}
/// The type inside an optional field.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn probe_optional<T>(_: &Option<T>) -> Probe<T> {
    Probe(PhantomData)
}
/// The type inside a repeated field.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn probe_repeated<T>(_: &Vec<T>) -> Probe<T> {
    Probe(PhantomData)
}
/// The value type of a map field.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn probe_hash_map<K, V, S>(_: &HashMap<K, V, S>) -> Probe<V> {
    Probe(PhantomData)
}
/// The value type of a map field.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn probe_btree_map<K, V>(_: &BTreeMap<K, V>) -> Probe<V> {
    Probe(PhantomData)
}
/// The type inside a oneof variant, from its constructor.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn probe_variant<T, E>(_: fn(T) -> E) -> Probe<T> {
    Probe(PhantomData)
}

/// See [`Probe`].
pub trait NativeKind<T> {
    /// The codec for the probed type.
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn kind(&self) -> Native<T> {
        Native(PhantomData)
    }
}
impl<T: Wire> NativeKind<T> for Probe<T> {}

/// See [`Probe`].
pub trait ForeignKind<T> {
    /// The codec for the probed type.
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn kind(&self) -> Foreign<T> {
        Foreign(PhantomData)
    }
}
impl<T: prost::Message + Default> ForeignKind<T> for &Probe<T> {}

/// Whether a field without presence is left out. As in prost, a negative
/// zero is left out and a NaN is not.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn is_zero<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Merge an optional field.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn optional<'a, K: Ty<T: Default>>(
    ty: K,
    slot: &mut Option<K::T>,
    cur: Cur<'a>,
    depth: u32,
    cx: &mut Cx<'a>,
) -> Option<Cur<'a>> {
    ty.merge(slot.get_or_insert_default(), cur, depth, cx)
}

/// Number of consecutive length-delimited fields with the key `tag`,
/// starting after the first key. Stops at `limit`.
#[inline(never)]
fn count_run(tag: u32, mut cur: Cur<'_>, limit: usize) -> usize {
    let mut n = 1;
    while n < limit
        && let Some((_, rest)) = cur.delimited()
        && let Some(rest) = rest.next_is(tag)
    {
        n += 1;
        cur = rest;
    }
    n
}

/// Merge this and any directly following elements of a repeated field.
#[inline]
pub fn repeated<'a, K: Ty<T: Default>>(
    ty: K,
    values: &mut Vec<K::T>,
    tag: u32,
    mut cur: Cur<'a>,
    depth: u32,
    cx: &mut Cx<'a>,
) -> Option<Cur<'a>> {
    loop {
        if K::WIRE == 2 && values.len() == values.capacity() {
            // Exactly the elements that follow, so the input bounds it.
            values.reserve(count_run(tag, cur, usize::MAX));
        }
        values.push(K::T::default());
        cur = ty.merge(values.last_mut()?, cur, depth, cx)?;
        match cur.next_is(tag) {
            Some(rest) => cur = rest,
            None => return Some(cur),
        }
    }
}

/// Merge one packed run.
#[inline]
pub fn packed<'a, K: Packed>(ty: K, values: &mut Vec<K::T>, cur: Cur<'a>) -> Option<Cur<'a>> {
    let (run, rest) = cur.delimited()?;
    ty.merge_packed(values, run)?;
    Some(rest)
}

/// Read one map entry.
#[cfg_attr(not(debug_assertions), inline(always))]
fn entry<'a, K: Ty<T: Default>, V: Ty>(
    (key_ty, value_ty): (K, V),
    mut value: V::T,
    cur: Cur<'a>,
    depth: u32,
    cx: &mut Cx<'a>,
) -> Option<(K::T, V::T, Cur<'a>)> {
    let (mut cur, rest) = cur.delimited()?;
    let depth = depth.checked_sub(1)?;
    let mut key = K::T::default();
    loop {
        let (tag, field) = cur.tag()?;
        cur = if tag == (8 | K::WIRE) {
            key_ty.merge(&mut key, field, depth, cx)?
        } else if tag == (16 | V::WIRE) {
            value_ty.merge(&mut value, field, depth, cx)?
        } else if tag == 0 {
            field.finish(0)?;
            return Some((key, value, rest));
        } else {
            super::read::skip(tag, field, depth, matches!(tag >> 3, 1 | 2))?
        };
    }
}

/// Bytes that a map can reserve before it holds as many.
const MAP_RESERVE: usize = 1 << 16;

/// Merge this and any directly following entries of a `HashMap` field.
#[inline]
pub fn hash_map<'a, K: Ty<T: Default + Eq + Hash>, V: Ty, S: BuildHasher>(
    types: (K, V),
    default: impl Fn() -> V::T,
    map: &mut HashMap<K::T, V::T, S>,
    tag: u32,
    mut cur: Cur<'a>,
    depth: u32,
    cx: &mut Cx<'a>,
) -> Option<Cur<'a>> {
    loop {
        if map.len() == map.capacity() {
            // Entries can repeat one key, and then prost needs room for one
            // value. Past a fixed size, distinct keys have to come first.
            let limit = MAP_RESERVE / size_of::<(K::T, V::T)>().max(1);
            map.reserve(count_run(tag, cur, map.len().max(limit).max(8)));
        }
        let (key, value, rest) = entry(types, default(), cur, depth, cx)?;
        map.insert(key, value);
        match rest.next_is(tag) {
            Some(rest) => cur = rest,
            None => return Some(rest),
        }
    }
}

/// Merge one entry of a `BTreeMap` field.
#[inline]
pub fn btree_map<'a, K: Ty<T: Default + Ord>, V: Ty>(
    types: (K, V),
    default: impl Fn() -> V::T,
    map: &mut BTreeMap<K::T, V::T>,
    _: u32,
    cur: Cur<'a>,
    depth: u32,
    cx: &mut Cx<'a>,
) -> Option<Cur<'a>> {
    let (key, value, rest) = entry(types, default(), cur, depth, cx)?;
    map.insert(key, value);
    Some(rest)
}

/// Merge a oneof variant: into the value if it is already this variant,
/// as prost does for messages, and otherwise into a new value.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn variant<'a, K: Ty<T: Default>, E>(
    ty: K,
    slot: &mut Option<E>,
    make: fn(K::T) -> E,
    get: impl FnOnce(&mut E) -> Option<&mut K::T>,
    cur: Cur<'a>,
    depth: u32,
    cx: &mut Cx<'a>,
) -> Option<Cur<'a>> {
    if let Some(value) = slot.as_mut().and_then(get) {
        return ty.merge(value, cur, depth, cx);
    }
    let mut value = K::T::default();
    let cur = ty.merge(&mut value, cur, depth, cx)?;
    *slot = Some(make(value));
    Some(cur)
}

/// Write a repeated field.
#[inline]
pub fn put_repeated<K: Ty>(ty: K, values: &[K::T], tag: u32, w: &mut Writer<'_>) {
    for value in values.iter().rev() {
        ty.put(value, tag, w);
    }
}

/// Write a packed field.
#[inline]
pub fn put_packed<K: Packed>(ty: K, values: &[K::T], tag: u32, w: &mut Writer<'_>) {
    if values.is_empty() {
        return;
    }
    let before = w.len();
    ty.put_packed(values, w);
    w.varint_field((w.len() - before) as u64, tag);
}

/// Whether a tiny message may have this many messages of a type.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn few<K: Plain>(_: K, len: usize) -> bool {
    len == 0 || K::TINY && len == 1
}

/// Whether a tiny message may have this many numbers or strings.
#[cfg_attr(not(debug_assertions), inline(always))]
pub fn few_scalars(len: usize) -> bool {
    len <= 4
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn put_entry<K: Ty<T: Default + PartialEq>, V: Ty<T: PartialEq>>(
    (key_ty, value_ty): (K, V),
    default: &V::T,
    key: &K::T,
    value: &V::T,
    tag: u32,
    w: &mut Writer<'_>,
) {
    let before = w.len();
    if value != default {
        value_ty.put(value, 16 | V::WIRE, w);
    }
    if *key != K::T::default() {
        key_ty.put(key, 8 | K::WIRE, w);
    }
    w.varint_field((w.len() - before) as u64, tag);
}

/// Write a `HashMap` field so that it reads in iteration order.
#[inline]
pub fn put_hash_map<K: Ty<T: Default + PartialEq>, V: Ty<T: PartialEq>, S>(
    types: (K, V),
    default: impl Fn() -> V::T,
    map: &HashMap<K::T, V::T, S>,
    tag: u32,
    w: &mut Writer<'_>,
) {
    if map.is_empty() {
        return;
    }
    let default = default();
    // The iterator only runs forward.
    let entries: Vec<_> = map.iter().collect();
    for (key, value) in entries.into_iter().rev() {
        put_entry(types, &default, key, value, tag, w);
    }
}

/// Write a `BTreeMap` field.
#[inline]
pub fn put_btree_map<K: Ty<T: Default + PartialEq>, V: Ty<T: PartialEq>>(
    types: (K, V),
    default: impl Fn() -> V::T,
    map: &BTreeMap<K::T, V::T>,
    tag: u32,
    w: &mut Writer<'_>,
) {
    if map.is_empty() {
        return;
    }
    let default = default();
    for (key, value) in map.iter().rev() {
        put_entry(types, &default, key, value, tag, w);
    }
}
