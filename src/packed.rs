//! Packed repeated scalars: eager-validate, lazy-materialize, memcpy encode.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "fixed-width packed try_into after a length check; OnceLock poison is a bug"
)]

use crate::error::ParseError;
use crate::lazy::Wire;
use crate::repeated::{Repeated, RepeatedMut, RepeatedView};
use crate::wire::{
    Spare, bulk_decode_varints, decode_varint, decode_zigzag32, decode_zigzag64, encode_varint,
    encode_zigzag32, encode_zigzag64,
};
#[cfg(not(pbrs_std))]
use alloc::{boxed::Box, vec::Vec};

#[path = "packed/store.rs"]
mod store;
#[cfg(test)]
#[path = "packed/wire_tests.rs"]
mod wire_tests;

use store::{Caches, Run};

pub trait PackedCodec: Sized {
    type Elem: Copy + Default + PartialEq;
    /// Fixed-width packing has a unique encoding; varints must be recoded canonical.
    const MEMCPY_SAFE: bool = false;
    /// A validated full-width varint run can be borrowed if its encodings are minimal.
    /// Opting in requires decode and encode to preserve every varint value and
    /// produce nonempty output for all nonempty input accepted by validation.
    #[doc(hidden)]
    const REUSE_CANONICAL_VARINTS: bool = false;
    /// Validated int32 runs can be reused after checking minimal encoding
    /// and sign extension. Other codecs may normalize the same bytes differently.
    #[doc(hidden)]
    const REUSE_CANONICAL_INT32: bool = false;
    /// For uint32 and ZigZag32, a decode followed by an encode preserves
    /// the low 32 bits. Reuse minimal varints when no narrowing is needed.
    #[doc(hidden)]
    const REUSE_CANONICAL_UINT32: bool = false;
    /// A protobuf bool uses one byte, either zero or one.
    #[doc(hidden)]
    const REUSE_CANONICAL_BOOL: bool = false;
    /// Decoded values are already the wire payload, so [`Self::wire_bytes`]
    /// returns them for every slice.
    #[doc(hidden)]
    const BORROWS_WIRE: bool = false;
    #[doc(hidden)]
    fn wire_bytes(_elems: &[Self::Elem]) -> Option<&[u8]> {
        None
    }
    /// Borrow a decoded view of a validated run without a decoded cache.
    #[doc(hidden)]
    fn borrowed_values(_buf: &[u8]) -> Option<&[Self::Elem]> {
        None
    }
    fn validate(buf: &[u8]) -> Result<(), ParseError>;

    /// Appends values from one packed payload, without its field tag or length.
    ///
    /// For multiple packed occurrences of a field, pass each complete
    /// payload separately and reuse the vector. With [`VarintI64`],
    /// `[0x80, 1]` encodes 128 in one payload. A varint ending in `0x80`
    /// is incomplete even when the next payload starts with `1`.
    ///
    /// The built-in varint codecs can append a valid prefix before reporting
    /// an error. To discard that prefix and keep earlier values, save the
    /// length before decoding and truncate the vector on failure.
    ///
    /// ```
    /// use pbrs::rt::{PackedCodec, VarintI64};
    ///
    /// let mut ids = vec![42];
    /// let start = ids.len();
    /// // The second integer is missing its final byte.
    /// if VarintI64::decode(&[7, 0x80], &mut ids).is_err() {
    ///     assert_eq!(ids, [42, 7]);
    ///     ids.truncate(start);
    /// }
    /// // Decode an independent payload, then append another occurrence.
    /// VarintI64::decode(&[1], &mut ids)?;
    /// VarintI64::decode(&[0x80, 1], &mut ids)?;
    /// assert_eq!(ids, [42, 1, 128]);
    /// # Ok::<(), pbrs::ParseError>(())
    /// ```
    fn decode(buf: &[u8], out: &mut Vec<Self::Elem>) -> Result<(), ParseError>;
    /// Decode a payload that passed [`Self::validate`] into a new vector.
    /// Set `edit` to leave room for more values, as repeated pushes would.
    #[doc(hidden)]
    fn decode_validated(buf: &[u8], edit: bool) -> Vec<Self::Elem> {
        let _ = edit;
        let mut out = Vec::new();
        let _ = Self::decode(buf, &mut out);
        out
    }
    fn encode(elems: &[Self::Elem], out: &mut Vec<u8>);
}

/// Byte length of a fixed-width packed run, fail-closed on overflow
/// (PB07-F2: `usize` multiply wraps on 32-bit targets for multi-GiB
/// vectors; truncating the slice would silently corrupt output).
fn packed_byte_len(elems_len: usize, width: usize) -> usize {
    elems_len
        .checked_mul(width)
        .expect("packed encode length overflow")
}

fn reserve_packed_i64(elems: &[i64], out: &mut Vec<u8>) {
    const INITIAL: usize = 8;
    if elems.len() <= INITIAL || out.capacity() != 0 {
        return;
    }
    if elems.len() <= 2 * INITIAL {
        // Nine values must outgrow eight bytes. If none of the first
        // nine needs more than eight bytes, that first growth always
        // goes to sixteen. Otherwise use the estimate below.
        let bits = elems[..=INITIAL].iter().fold(0, |bits, &v| bits | v);
        if (bits as u64) < 1 << 56 {
            out.reserve(2 * INITIAL);
            return;
        }
    }
    // Inspect at most nine values. Starting at a power of two alone can
    // over-reserve when the first varint takes nine or ten bytes.
    let mut used = 0;
    let mut capacity = 0;
    for (index, &value) in elems.iter().enumerate() {
        // Zero needs one byte. Negative int64 values use all 64 bits.
        let bits = 64 - (value as u64 | 1).leading_zeros();
        used += bits.div_ceil(7) as usize;
        if used > capacity {
            // Model Vec<u8>'s initial eight bytes and geometric growth.
            // The estimate affects only the reservation, never the output.
            capacity = used.max(INITIAL).max(capacity * 2);
            if capacity >= 10 {
                // Each remaining ID adds at least one byte. An i64 slice
                // has at most isize::MAX / 8 elements, so doubling is safe.
                let minimum = used + (elems.len() - index - 1);
                while capacity < minimum {
                    capacity *= 2;
                }
                out.reserve(capacity);
                break;
            }
        }
    }
}

// Negative int32 values sign-extend to ten bytes each. Check signs in
// groups so a long run need not take a second scalar pass.
fn reserve_negative_i32(elems: &[i32], out: &mut Vec<u8>) {
    let mut rest = elems;
    while let Some((chunk, tail)) = rest.split_first_chunk::<32>() {
        // The sign bit survives AND only if every value is negative.
        if chunk.iter().fold(-1, |bits, &v| bits & v) >= 0 {
            break;
        }
        rest = tail;
    }
    // With a suffix, reserve just the capacity the scalar loop would
    // reach by the first nonnegative value (10, 20, 40, ...).
    let skipped = elems.len() - rest.len();
    let slots = rest
        .iter()
        .position(|&v| v >= 0)
        .map_or(elems.len(), |n| (skipped + n + 1).next_power_of_two());
    // Rounding and multiplying can exceed Vec's limit on 32-bit.
    if slots <= isize::MAX as usize / 10 {
        out.reserve(slots * 10);
    }
}

// Write the leading one-byte values together and leave the rest to
// encode_varint, including sign extension for negative int32 values.
#[inline(never)]
fn encode_i32_prefix<'a>(elems: &'a [i32], out: &mut Vec<u8>) -> &'a [i32] {
    if elems.len() < 2 || out.capacity() != 0 {
        return elems;
    }
    if elems[0] < 0 {
        reserve_negative_i32(elems, out);
        return elems;
    }
    // Up to eight one-byte values fit the initial allocation. Test
    // the first eight together before looking for a longer run.
    if elems.len() <= 8 || elems[..8].iter().fold(0, |bits, &v| bits | v) as u32 >= 128 {
        return elems;
    }
    let mut count = elems.len();
    for (index, &next) in elems.iter().enumerate().skip(8) {
        if (next as u32) < 128 {
            continue;
        }
        count = index;
        // Match scalar growth through the first wider ID. Only a
        // ten-byte negative after eight singles can exceed twice
        // the prefix capacity. Vec grows straight to 18 in that case.
        let needed = count + crate::wire::varint_len(next as u64) as usize;
        let capacity = if count == 8 && next < 0 {
            needed
        } else {
            needed.next_power_of_two()
        };
        out.reserve(capacity);
        break;
    }
    let (prefix, rest) = elems.split_at(count);
    out.extend(prefix.iter().map(|&v| v as u8));
    rest
}

// Runs of 16 bytes or more go to the bulk decoder. Return the number
// of leading one-byte IDs consumed from an 8–15 byte run.
#[inline]
fn decode_short_i32(buf: &[u8], out: &mut Vec<i32>) -> usize {
    const CONT: u64 = u64::from_ne_bytes([0x80; 8]);
    let first = buf.first_chunk::<8>().unwrap();
    if u64::from_ne_bytes(*first) & CONT != 0 || out.capacity() != 0 {
        return 0;
    }
    let last = buf.last_chunk::<8>().unwrap();
    let prefix = if u64::from_ne_bytes(*last) & CONT == 0 {
        buf
    } else if last[7] < 0x80 {
        // The remaining 1–7 bytes end at a terminator and cannot
        // overflow. Leave them to the scalar loop at a known boundary.
        first.as_slice()
    } else {
        return 0;
    };
    // Eight singles plus any complete tail grow to 16 slots anyway.
    out.reserve(buf.len().next_power_of_two());
    out.extend(prefix.iter().copied().map(i32::from));
    prefix.len()
}

// Start a fresh short uint32 vector at the capacity scalar pushes
// would reach. Keep caller storage and incomplete tails on the old path.
#[inline]
fn reserve_short_u32(buf: &[u8], out: &mut Vec<u32>) {
    if out.capacity() != 0 || *buf.last().unwrap() >= 0x80 {
        return;
    }
    if buf.len() <= 8 {
        // A terminated 5–8 byte run cannot overflow a varint. Overlay the
        // two words so each continuation byte counts exactly once.
        let lo = u32::from_le_bytes(*buf.first_chunk::<4>().unwrap());
        let hi = u32::from_le_bytes(*buf.last_chunk::<4>().unwrap());
        let bits = u64::from(lo) | (u64::from(hi) << (8 * (buf.len() - 4)));
        // Each byte contributes zero or one. Multiplying by repeated
        // ones sums those flags in the high byte with no carries.
        let ones = 0x0101_0101_0101_0101;
        let flags = (bits >> 7) & ones;
        let extra = (flags.wrapping_mul(ones) >> 56) as usize;
        *out = Vec::with_capacity(if buf.len() - extra > 4 { 8 } else { 4 });
        return;
    }
    // For 9–15 bytes with no adjacent continuation bits in the first
    // eight, at least four integers end by byte seven or eight. A
    // terminated tail of at most eight bytes guarantees a fifth value.
    let first = u64::from_ne_bytes(*buf.first_chunk::<8>().unwrap());
    if first & (first >> 8) & 0x8080_8080_8080_8080 == 0 {
        *out = Vec::with_capacity(8);
    }
}

// A u32 takes at most five bytes. Starting from eight bytes, an empty
// Vec<u8> therefore doubles at every scalar growth. Count one guaranteed
// extra byte for each multibyte value in a bounded prefix. Rounding that
// lower bound up reaches only a capacity the scalar writer would reach.
#[inline]
fn reserve_packed_u32(elems: &[u32], out: &mut Vec<u8>) {
    if out.capacity() != 0 || elems.len() <= 4 {
        return;
    }
    let extra = elems.iter().take(8).filter(|&&v| v >= 128).count();
    // A u32 slice fits in isize::MAX bytes, so the addition and rounding fit.
    let minimum = elems.len() + extra;
    if minimum > 8 {
        // This output has no allocation yet. Construct the first buffer
        // directly and keep the growth bound of the scalar writer.
        *out = Vec::with_capacity(minimum.next_power_of_two());
    }
}

macro_rules! varint_codec {
    ($name:ident, $elem:ty, |$raw:ident| $from:expr_2021, $to:expr_2021, $reuse:ident
        $(, reserve = $reserve:ident)? $(, prefix = $prefix:ident)? $(, short = $short:ident)?
        $(, reserve_short = $reserve_short:ident)?
    ) => {
        #[derive(Clone, Copy, Debug)]
        pub enum $name {}
        impl $name {
            /// Decoding reads only the low 32 bits of each varint.
            const NARROW: bool = Self::REUSE_CANONICAL_INT32 || Self::REUSE_CANONICAL_UINT32;
        }
        impl PackedCodec for $name {
            type Elem = $elem;
            const $reuse: bool = true;
            #[inline]
            fn borrowed_values(buf: &[u8]) -> Option<&[$elem]> {
                let [byte] = buf else { return None; };
                // A single-byte run has just 128 possible values. Use the
                // same conversion as the normal decoder, including ZigZag.
                static VALUES: [$elem; 128] = {
                    let mut values = [0; 128];
                    let mut index = 0;
                    while index < values.len() {
                        let $raw = index as u64;
                        values[index] = $from;
                        index += 1;
                    }
                    values
                };
                VALUES.get(usize::from(*byte)).map(core::slice::from_ref)
            }
            fn validate(buf: &[u8]) -> Result<(), ParseError> {
                crate::wire::validate_varints(buf)
            }
            fn decode(buf: &[u8], out: &mut Vec<$elem>) -> Result<(), ParseError> {
                // Keep short runs inlinable by handling large fields separately.
                let mut i = 0;
                if buf.len() >= 16 || (buf.len() >= 8 && out.capacity() != 0) {
                    i = bulk_decode_varints::<{ Self::NARROW }, _, _>(buf, out, Spare::Unchecked, |$raw| $from);
                }
                $(else if buf.len() >= 8 {
                    i = $short(buf, out);
                })?
                $(else if buf.len() >= 5 {
                    $reserve_short(buf, out);
                })?
                while i < buf.len() {
                    let $raw = decode_varint(buf, &mut i)?;
                    out.push($from);
                }
                Ok(())
            }
            fn decode_validated(buf: &[u8], edit: bool) -> Vec<$elem> {
                let spare = if edit { Spare::Growth } else { Spare::Bounded };
                crate::wire::decode_fresh_varints::<{ Self::NARROW }, _>(buf, spare, |$raw| $from)
            }
            fn encode(elems: &[$elem], out: &mut Vec<u8>) {
                $(let elems = $prefix(elems, out);)?
                $($reserve(elems, out);)?
                for e in elems {
                    encode_varint(out, $to(*e));
                }
            }
        }
    };
}

varint_codec!(
    VarintI32,
    i32,
    |v| v as i32,
    |e: i32| e as u64,
    REUSE_CANONICAL_INT32,
    prefix = encode_i32_prefix,
    short = decode_short_i32
);
varint_codec!(
    VarintU32,
    u32,
    |v| v as u32,
    |e: u32| e as u64,
    REUSE_CANONICAL_UINT32,
    reserve = reserve_packed_u32,
    reserve_short = reserve_short_u32
);
varint_codec!(
    VarintI64,
    i64,
    |v| v as i64,
    |e: i64| e as u64,
    REUSE_CANONICAL_VARINTS,
    reserve = reserve_packed_i64
);
varint_codec!(VarintU64, u64, |v| v, |e: u64| e, REUSE_CANONICAL_VARINTS);
// ZigZag is reversible over the full width of its unsigned wire value.
varint_codec!(
    ZigZag32,
    i32,
    |v| decode_zigzag32(v),
    encode_zigzag32,
    REUSE_CANONICAL_UINT32
);
varint_codec!(
    ZigZag64,
    i64,
    |v| decode_zigzag64(v),
    encode_zigzag64,
    REUSE_CANONICAL_VARINTS
);

fn can_reuse_varints<C: PackedCodec>() -> bool {
    C::REUSE_CANONICAL_VARINTS
        || C::REUSE_CANONICAL_INT32
        || C::REUSE_CANONICAL_UINT32
        || C::REUSE_CANONICAL_BOOL
}

// Every single-byte integer fits both widths. On a bool only 0 and 1
// survive conversion unchanged.
fn canonical_single_bytes<C: PackedCodec>(buf: &[u8]) -> bool {
    if C::REUSE_CANONICAL_BOOL {
        buf.iter().fold(0, |mask, byte| mask | byte) <= 1
    } else {
        buf.is_ascii()
    }
}

// Uint32 and ZigZag32 need four preceding continuation bits to
// detect narrowing. Check sixteen candidates at a time and overlap
// the last window so its final lane ends at the last byte.
fn first_u32_exception(buf: &[u8]) -> Option<usize> {
    if let Some(i) = buf[..4].windows(2).position(|p| p[0] >= 0x80 && p[1] == 0) {
        return Some(i + 1);
    }
    let mut rest = buf;
    while let Some(block) = rest.first_chunk::<20>() {
        let mut flags = [0u8; 16];
        for (flag, w) in flags.iter_mut().zip(block.windows(5)) {
            let overlong = (w[3] >= 0x80) & (w[4] == 0);
            let four = w[0] & w[1] & w[2] & w[3];
            *flag = u8::from(overlong | ((four >= 0x80) & (w[4] >= 16)));
        }
        let mask = u128::from_le_bytes(flags);
        if mask != 0 {
            return Some(buf.len() - rest.len() + 4 + mask.trailing_zeros() as usize / 8);
        }
        if rest.len() == 20 {
            break;
        }
        rest = &rest[16.min(rest.len() - 20)..];
    }
    None
}

/// Locate a redundant zero or possible narrowing in a validated run.
/// After four continuations, only three positive bits remain for i32
/// and four for u32. Signed negatives need a separate sign check.
fn first_varint_check<C: PackedCodec>(buf: &[u8]) -> Option<usize> {
    if C::REUSE_CANONICAL_UINT32 && buf.len() >= 20 {
        return first_u32_exception(buf);
    }
    if C::REUSE_CANONICAL_VARINTS {
        return crate::wire::first_inexact_byte(buf);
    }
    let limit = if C::REUSE_CANONICAL_INT32 { 8u8 } else { 16 };
    const HIGH_BITS: u64 = 0x8080_8080_8080_8080;
    const LOW_BITS: u64 = 0x7f7f_7f7f_7f7f_7f7f;
    let mut previous = 0u64;
    let mut chunks = buf.chunks_exact(8);
    for (index, chunk) in (&mut chunks).enumerate() {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        // Align each byte with its nth predecessor, including across words.
        let prior = |n: u32| (word << (8 * n)) | (previous >> (64 - 8 * n));
        // Adding 128 - limit to the low seven bits sets each high
        // bit at the limit, without carrying between lanes.
        let zero = !(word | ((word & LOW_BITS) + LOW_BITS));
        let fours = prior(1) & prior(2) & prior(3) & prior(4);
        let bias = u64::from_le_bytes([128 - limit; 8]);
        let narrows = (word | ((word & LOW_BITS) + bias)) & fours;
        let invalid = ((zero & prior(1)) | narrows) & HIGH_BITS;
        if invalid != 0 {
            return Some(index * 8 + invalid.trailing_zeros() as usize / 8);
        }
        previous = word;
    }
    let mut previous = previous >> 32;
    let tail = chunks.remainder();
    for (index, &byte) in tail.iter().enumerate() {
        if (previous & 0x8000_0000 != 0 && byte == 0)
            || (previous & 0x8080_8080 == 0x8080_8080 && byte >= limit)
        {
            return Some(buf.len() - tail.len() + index);
        }
        previous = (previous >> 8) | (u64::from(byte) << 24);
    }
    None
}

/// An empty buffer records that we can borrow the validated run.
#[inline(never)]
fn normalize_varints<C: PackedCodec>(field: &Packed<C>, buf: &[u8]) -> Vec<u8> {
    if (C::REUSE_CANONICAL_INT32 || C::REUSE_CANONICAL_UINT32 || C::REUSE_CANONICAL_BOOL)
        && canonical_single_bytes::<C>(buf)
    {
        return Vec::new();
    }
    if C::REUSE_CANONICAL_BOOL {
        return field.encode_values();
    }
    if C::REUSE_CANONICAL_INT32 {
        let mut tail = buf;
        while let Some(index) = first_varint_check::<C>(tail) {
            // A negative int32 is sign extended through the tenth byte.
            // Its fifth byte carries the sign bit and three more ones.
            let [0xf8..=0xff, 0xff, 0xff, 0xff, 0xff, 1, rest @ ..] = &tail[index..] else {
                return field.encode_values();
            };
            tail = rest;
        }
        return Vec::new();
    }
    let Some(index) = first_varint_check::<C>(buf) else {
        return Vec::new();
    };
    // Rewind to the start of the affected varint and rewrite the suffix.
    let prefix = buf.split_at(index).0;
    let mut pos = index - prefix.iter().rev().take_while(|&&b| b >= 0x80).count();
    let mut out = Vec::with_capacity(buf.len());
    out.extend_from_slice(buf.split_at(pos).0);
    while pos < buf.len() {
        let value = decode_varint(buf, &mut pos).expect("validated packed varint");
        encode_varint(
            &mut out,
            if C::REUSE_CANONICAL_UINT32 {
                value as u32 as u64
            } else {
                value
            },
        );
    }
    out
}

#[derive(Clone, Copy, Debug)]
pub enum Bools {}
impl PackedCodec for Bools {
    type Elem = bool;
    const REUSE_CANONICAL_BOOL: bool = true;
    #[inline]
    fn borrowed_values(buf: &[u8]) -> Option<&[bool]> {
        // Eight one-byte booleans have just 256 distinct patterns,
        // even when a producer encodes true as a value other than one.
        static FLAGS: [[bool; 8]; 256] = {
            let mut flags = [[false; 8]; 256];
            let mut pattern = 0;
            while pattern < flags.len() {
                let mut bit = 0;
                while bit < 8 {
                    flags[pattern][bit] = pattern & (1 << bit) != 0;
                    bit += 1;
                }
                pattern += 1;
            }
            flags
        };
        if let [byte @ 0..=127] = buf {
            return Some(core::slice::from_ref(&FLAGS[usize::from(*byte != 0)][0]));
        }
        if buf.len() > 8 {
            return None;
        }
        if let Some(bytes) = buf.first_chunk::<8>() {
            let word = u64::from_le_bytes(*bytes);
            if word & 0x8080_8080_8080_8080 != 0 {
                return None;
            }
            // Adding 127 sets the high bit of every nonzero lane. With
            // no continuation bits the lanes cannot carry into a neighbor.
            // Multiplication gathers bit 8*i into bit 56+i for all lanes.
            let flags = ((word + 0x7f7f_7f7f_7f7f_7f7f) >> 7) & 0x0101_0101_0101_0101;
            let pattern = flags.wrapping_mul(0x0102_0408_1020_4080) >> 56;
            return Some(&FLAGS[pattern as usize]);
        }
        let mut pattern = 0;
        for &byte in buf.iter().rev() {
            if byte >= 128 {
                return None;
            }
            pattern = (pattern << 1) | usize::from(byte != 0);
        }
        Some(&FLAGS[pattern][..buf.len()])
    }
    fn validate(buf: &[u8]) -> Result<(), ParseError> {
        crate::wire::validate_varints(buf)
    }
    fn decode(buf: &[u8], out: &mut Vec<bool>) -> Result<(), ParseError> {
        if buf.is_ascii() {
            out.extend(buf.iter().map(|&byte| byte != 0));
            return Ok(());
        }
        // Only overlong or nonstandard encodings get here.
        let mut i = 0;
        while i < buf.len() {
            out.push(decode_varint(buf, &mut i)? != 0);
        }
        Ok(())
    }
    fn encode(elems: &[bool], out: &mut Vec<u8>) {
        // Canonical booleans always occupy one byte.
        out.extend(elems.iter().copied().map(u8::from));
    }
}

macro_rules! fixed_codec {
    ($name:ident, $elem:ty, $width:expr_2021, $read:expr_2021) => {
        #[derive(Clone, Copy, Debug)]
        pub enum $name {}
        impl PackedCodec for $name {
            type Elem = $elem;
            const MEMCPY_SAFE: bool = true;
            const BORROWS_WIRE: bool = cfg!(target_endian = "little");
            #[cfg(target_endian = "little")]
            #[inline]
            fn wire_bytes(elems: &[$elem]) -> Option<&[u8]> {
                Some(Self::le_bytes(elems))
            }
            // An aligned payload already has the layout of its values.
            #[cfg(target_endian = "little")]
            #[inline]
            fn borrowed_values(buf: &[u8]) -> Option<&[$elem]> {
                const { assert!(core::mem::size_of::<$elem>() == $width) };
                let values = buf.as_ptr().cast::<$elem>();
                if !values.is_aligned() || buf.len() % $width != 0 {
                    return None;
                }
                // SAFETY: the pointer is aligned, the length covers whole
                // elements inside the borrow, and every bit pattern is a
                // valid value of the six types that use this macro.
                Some(unsafe { core::slice::from_raw_parts(values, buf.len() / $width) })
            }
            fn validate(buf: &[u8]) -> Result<(), ParseError> {
                if buf.len() % $width != 0 {
                    return Err(ParseError::new("truncated packed fixed"));
                }
                Ok(())
            }
            fn decode(buf: &[u8], out: &mut Vec<$elem>) -> Result<(), ParseError> {
                if buf.len() % $width != 0 {
                    return Err(ParseError::new("truncated packed fixed"));
                }
                let n = buf.len() / $width;
                out.reserve(n);
                #[cfg(target_endian = "little")]
                {
                    let start = out.len();
                    // SAFETY: $elem is a fixed-width POD; protobuf wire is LE.
                    unsafe {
                        let dest = out.as_mut_ptr().add(start) as *mut u8;
                        core::ptr::copy_nonoverlapping(buf.as_ptr(), dest, buf.len());
                        out.set_len(start + n);
                    }
                }
                #[cfg(target_endian = "big")]
                {
                    for c in buf.chunks_exact($width) {
                        out.push($read(c));
                    }
                }
                Ok(())
            }
            fn encode(elems: &[$elem], out: &mut Vec<u8>) {
                #[cfg(target_endian = "little")]
                {
                    let bytes = Self::le_bytes(elems);
                    crate::copy_counts::note_emit(bytes.len());
                    out.extend_from_slice(bytes);
                }
                #[cfg(target_endian = "big")]
                {
                    crate::copy_counts::note_emit(packed_byte_len(elems.len(), $width));
                    for e in elems {
                        out.extend_from_slice(&e.to_le_bytes());
                    }
                }
            }
        }

        #[cfg(target_endian = "little")]
        impl $name {
            #[inline]
            fn le_bytes(elems: &[$elem]) -> &[u8] {
                const { assert!(core::mem::size_of::<$elem>() == $width) };
                let byte_len = packed_byte_len(elems.len(), $width);
                // SAFETY: only the six padding-free integer and float types
                // below use this macro. The initialized slice covers byte_len
                // bytes, u8 requires no extra alignment, and the shared byte
                // view cannot outlive the shared borrow of elems (section 4.2).
                unsafe { core::slice::from_raw_parts(elems.as_ptr().cast(), byte_len) }
            }
        }

        impl Packed<$name> {
            /// Borrow a nonempty packed payload for generated sizing and writing.
            #[doc(hidden)]
            #[inline]
            pub fn fixed_run_bytes(&self) -> Option<&[u8]> {
                #[cfg(target_endian = "little")]
                {
                    let bytes = match &self.inner {
                        Field::Empty => return None,
                        Field::Values(values) => $name::le_bytes(values),
                        Field::Boxed(inner) => match inner.run.as_slice() {
                            Some(wire) => wire,
                            None => $name::le_bytes(inner.caches.decoded()?),
                        },
                    };
                    (!bytes.is_empty()).then_some(bytes)
                }
                #[cfg(target_endian = "big")]
                self.packed_bytes()
            }

            /// Borrow a large first run only when it covers a substantial part
            /// of the original shared frame. Keep later merges on the slice path.
            #[doc(hidden)]
            pub fn append_fixed_span(
                &mut self,
                wire: Option<&Wire>,
                data: &[u8],
                start: usize,
                end: usize,
            ) -> Result<(), ParseError> {
                let payload = &data[start..end];
                if payload.len() >= crate::wire::SHARED_SEND_THRESHOLD && self.inner.is_empty_slot()
                {
                    if let Some(parent) = wire.filter(|w| w.is_shared()) {
                        let span = parent.window(start, end);
                        // Apply the same root-length bound as a segmented send.
                        if span.shared_for_encode().is_some() {
                            return self.append_wire(span);
                        }
                    }
                }
                self.append_fixed_run(payload)
            }

            /// Generated parsers can retain one run and size the first merge exactly.
            #[doc(hidden)]
            pub fn append_fixed_run(&mut self, buf: &[u8]) -> Result<(), ParseError> {
                $name::validate(buf)?;
                if buf.is_empty() {
                    return Ok(());
                }
                if self.inner.is_empty_slot() {
                    return self.inner.start_fixed(buf);
                }
                // Retain the offset limit even when we skip building a Wire.
                u32::try_from(buf.len()).expect("Wire offset exceeds u32");
                let inner = match &mut self.inner {
                    Field::Values(values) => return $name::decode(buf, values),
                    field => field.boxed_mut(),
                };
                if inner.caches.decoded().is_some() {
                    inner.run = Run::None;
                    inner.caches.clear_encoded();
                    let items = inner.caches.decoded_mut().expect("packed decoded");
                    return $name::decode(buf, items);
                }
                let first = inner.run.take();
                let Some(first) = first.as_slice() else {
                    inner.run = Run::detached(buf);
                    return Ok(());
                };
                // Both inputs are valid fixed-width payloads. Divide before
                // adding so the sum fits even on 32-bit targets.
                let mut items = Vec::with_capacity(first.len() / $width + buf.len() / $width);
                $name::decode(first, &mut items)?;
                $name::decode(buf, &mut items)?;
                inner.caches.set_decoded(items);
                Ok(())
            }
        }
    };
}

fixed_codec!(FixedU32, u32, 4, |c: &[u8]| u32::from_le_bytes(
    c.try_into().unwrap()
));
fixed_codec!(FixedI32, i32, 4, |c: &[u8]| i32::from_le_bytes(
    c.try_into().unwrap()
));
fixed_codec!(FixedU64, u64, 8, |c: &[u8]| u64::from_le_bytes(
    c.try_into().unwrap()
));
fixed_codec!(FixedI64, i64, 8, |c: &[u8]| i64::from_le_bytes(
    c.try_into().unwrap()
));
fixed_codec!(Ieee32, f32, 4, |c: &[u8]| f32::from_bits(
    u32::from_le_bytes(c.try_into().unwrap())
));
fixed_codec!(Ieee64, f64, 8, |c: &[u8]| f64::from_bits(
    u64::from_le_bytes(c.try_into().unwrap())
));

pub type PackedI32 = Packed<VarintI32>;
pub type PackedU32 = Packed<VarintU32>;
pub type PackedI64 = Packed<VarintI64>;
pub type PackedU64 = Packed<VarintU64>;
pub type PackedS32 = Packed<ZigZag32>;
pub type PackedS64 = Packed<ZigZag64>;
pub type PackedFx32 = Packed<FixedU32>;
pub type PackedSfx32 = Packed<FixedI32>;
pub type PackedFx64 = Packed<FixedU64>;
pub type PackedSfx64 = Packed<FixedI64>;
pub type PackedF32 = Packed<Ieee32>;
pub type PackedF64 = Packed<Ieee64>;
pub type PackedBool = Packed<Bools>;

struct PackedInner<C: PackedCodec> {
    run: Run,
    caches: Caches<C::Elem>,
}

/// Packed repeated scalars. All zero bytes are a valid empty field.
pub struct Packed<C: PackedCodec> {
    inner: Field<C>,
}

#[repr(usize)]
enum Field<C: PackedCodec> {
    Empty = 0,
    /// Values of a codec that [borrows](PackedCodec::BORROWS_WIRE) its wire
    /// bytes from them. They need no caches, so the vector sits in the message
    /// and is the only allocation.
    Values(Vec<C::Elem>),
    /// Unread wire bytes, or varints and their caches.
    Boxed(Box<PackedInner<C>>),
}

impl<C: PackedCodec> Field<C> {
    #[inline]
    fn is_empty_slot(&self) -> bool {
        matches!(self, Self::Empty)
    }

    #[cfg(test)]
    fn boxed(&self) -> Option<&PackedInner<C>> {
        match self {
            Self::Boxed(inner) => Some(inner),
            _ => None,
        }
    }

    /// Store values under the layout that their codec uses.
    #[inline]
    fn from_values(values: Vec<C::Elem>) -> Self {
        if C::BORROWS_WIRE {
            Self::Values(values)
        } else {
            Self::Boxed(PackedInner::from_values(values))
        }
    }

    /// Copy the first run of a fixed-width field into an empty slot. The run
    /// is validated.
    ///
    /// The values go straight to a vector, which an edit can then reuse. A
    /// large run stays behind a reference count, so cloning an unedited field
    /// does not copy it.
    #[inline]
    fn start_fixed(&mut self, payload: &[u8]) -> Result<(), ParseError> {
        const SHARED: usize = 1024;
        if payload.len() >= SHARED || !C::BORROWS_WIRE {
            self.fill(Self::Boxed(PackedInner::from_run(Run::detached(payload))));
            return Ok(());
        }
        let mut values = Vec::with_capacity(payload.len() / size_of::<C::Elem>());
        C::decode(payload, &mut values)?;
        self.fill(Self::Values(values));
        Ok(())
    }

    /// Write to an empty slot, which has nothing to drop.
    #[inline(always)]
    fn fill(&mut self, field: Self) {
        debug_assert!(self.is_empty_slot());
        core::mem::forget(core::mem::replace(self, field));
    }

    /// Box the field so that a run can join it.
    #[inline]
    #[expect(clippy::unreachable, reason = "the line above filled the slot")]
    fn boxed_mut(&mut self) -> &mut PackedInner<C> {
        if !matches!(self, Self::Boxed(_)) {
            *self = Self::Boxed(match core::mem::replace(self, Self::Empty) {
                Self::Values(values) => PackedInner::from_values(values),
                _ => Box::default(),
            });
        }
        match self {
            Self::Boxed(inner) => inner,
            _ => unreachable!("just boxed"),
        }
    }
}

impl<C: PackedCodec> Default for Packed<C> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<C: PackedCodec> Packed<C> {
    #[inline]
    pub fn new() -> Self {
        Self {
            inner: Field::Empty,
        }
    }

    #[inline]
    pub fn validate_bytes(buf: &[u8]) -> Result<(), ParseError> {
        C::validate(buf)
    }

    // Keep the transfer next to the caller's collection so the temporary
    // Repeated box can disappear. Empty fields need no cache.
    #[inline]
    pub fn from_repeated(r: Repeated<C::Elem>) -> Self {
        let values = r.into_vec();
        if values.is_empty() {
            return Self::new();
        }
        Self {
            inner: Field::from_values(values),
        }
    }

    pub fn packed_bytes(&self) -> Option<&[u8]> {
        let inner = match &self.inner {
            Field::Empty => return None,
            Field::Values(values) => return C::wire_bytes(values).filter(|b| !b.is_empty()),
            Field::Boxed(inner) => inner,
        };
        if let Some(bytes) = inner.run.as_slice() {
            if C::MEMCPY_SAFE {
                return Some(bytes);
            }
            if can_reuse_varints::<C>() {
                if (!C::REUSE_CANONICAL_BOOL && bytes.len() == 1)
                    || (bytes.len() <= Run::INLINE && canonical_single_bytes::<C>(bytes))
                {
                    return Some(bytes);
                }
                let normalized = inner.caches.encode_with(|| normalize_varints(self, bytes));
                return Some(if normalized.is_empty() {
                    bytes
                } else {
                    normalized
                });
            }
        }
        if self.is_empty() {
            return None;
        }
        Some(inner.caches.encode_with(|| self.encode_values()))
    }

    fn encode_values(&self) -> Vec<u8> {
        let mut out = Vec::new();
        C::encode(self.as_slice(), &mut out);
        out
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        let i = match &self.inner {
            Field::Empty => return true,
            Field::Values(values) => return values.is_empty(),
            Field::Boxed(inner) => inner,
        };
        if let Some(v) = i.caches.decoded() {
            v.is_empty()
        } else {
            i.run.as_slice().is_none_or(<[u8]>::is_empty)
        }
    }

    /// Generated parsers can merge a packed varint run from the input slice.
    #[doc(hidden)]
    #[inline]
    pub fn append_varint_run(
        &mut self,
        wire: &mut Option<Wire>,
        data: &[u8],
        start: usize,
        end: usize,
    ) -> Result<(), ParseError> {
        // Short or final borrowed runs can stay lazy without copying
        // the parent. Keep the offset checks for frames above u32::MAX.
        if data.len() > u32::MAX as usize {
            return self.append_wire(Wire::ensure(wire, data).window(start, end));
        }
        if !self.inner.is_empty_slot()
            || end - start <= Run::INLINE
            || (wire.is_none() && end == data.len())
        {
            return self.append_bytes(&data[start..end]);
        }
        self.start_varint_run(Wire::ensure(wire, data), start, end)
    }

    // Decide whether to keep the window before creating it. Even a
    // temporary Bytes slice can allocate a refcount for the whole frame.
    fn start_varint_run(
        &mut self,
        parent: &Wire,
        start: usize,
        end: usize,
    ) -> Result<(), ParseError> {
        let payload = &parent.as_slice()[start..end];
        C::validate(payload)?;
        if !payload.is_empty() {
            let run = if parent.should_window_span(payload.len()) {
                Run::Wire(parent.window(start, end))
            } else {
                Run::detached(payload)
            };
            self.inner = Field::Boxed(PackedInner::from_run(run));
        }
        Ok(())
    }

    /// Append a packed payload without its field tag or length.
    ///
    /// Fixed-width codecs decode directly. Other codecs copy the first
    /// run for lazy decoding. Subsequent runs merge from the borrowed slice.
    /// If you already have a [`Wire`], use [`Self::append_wire`].
    ///
    /// A validation error leaves the field unchanged. If a custom codec
    /// fails during decoding after validation, the field is left empty.
    #[inline]
    pub fn append_bytes(&mut self, buf: &[u8]) -> Result<(), ParseError> {
        C::validate(buf)?;
        if buf.is_empty() {
            return Ok(());
        }
        if !C::MEMCPY_SAFE {
            // Retain Wire's length bound even on a merge with no copy.
            u32::try_from(buf.len()).expect("Wire offset exceeds u32");
        }
        if !C::MEMCPY_SAFE && self.inner.is_empty_slot() && buf.len() > Run::INLINE {
            // Copy the payload before making the box, so the box is written once.
            self.inner = Field::Boxed(PackedInner::from_run(Run::Wire(Wire::from_slice(buf))));
            return Ok(());
        }
        if C::BORROWS_WIRE && !matches!(self.inner, Field::Boxed(_)) {
            return C::decode(buf, self.force_vec());
        }
        let inner = self.inner.boxed_mut();
        if !C::MEMCPY_SAFE && inner.run.is_none() && inner.caches.decoded_mut().is_none() {
            if !inner.run.append_inline(buf) {
                inner.run = Run::Wire(Wire::from_slice(buf));
            }
            return Ok(());
        }
        inner.append_validated(buf)
    }

    /// Append a packed payload, keeping the first run for lazy decoding.
    ///
    /// Small runs in a large shared frame copy just their payload according
    /// to [`Wire::should_window_span`]. Private windows keep their backing.
    ///
    /// As with [`Self::append_bytes`], a validation error preserves the field.
    /// Merging runs may decode the earlier payload. A decode error in
    /// either run clears the field and returns that error.
    ///
    /// Later runs reuse the field allocation. If you know how many values
    /// to expect and plan to read them all, [reserve](Self::reserve) room
    /// up front. This makes even the first run decode immediately.
    ///
    /// ```
    /// use pbrs::rt::{PackedI64, Wire};
    ///
    /// let mut ids = PackedI64::new();
    /// ids.reserve(3);
    /// ids.append_wire(Wire::from_slice(&[7, 0x80, 1]))?;
    /// ids.append_wire(Wire::from_slice(&[42]))?;
    /// assert!(ids.iter().copied().eq([7, 128, 42]));
    /// # Ok::<(), pbrs::ParseError>(())
    /// ```
    pub fn append_wire(&mut self, w: Wire) -> Result<(), ParseError> {
        C::validate(w.as_slice())?;
        if w.as_slice().is_empty() {
            return Ok(());
        }
        match &mut self.inner {
            Field::Empty if C::MEMCPY_SAFE => {
                let payload = w.as_slice();
                if payload.len() > Run::INLINE && w.should_window_span(payload.len()) {
                    self.inner = Field::Boxed(PackedInner::from_run(Run::Wire(w)));
                } else {
                    return self.inner.start_fixed(payload);
                }
            }
            Field::Values(values) => return C::decode(w.as_slice(), values),
            Field::Empty => {
                self.inner = Field::Boxed(PackedInner::from_run(Run::retain(w)));
            }
            Field::Boxed(i) if i.caches.decoded().is_none() && i.run.is_none() => {
                i.run = Run::retain(w);
            }
            Field::Boxed(inner) => return inner.append_validated(w.as_slice()),
        }
        Ok(())
    }

    pub fn push(&mut self, v: C::Elem) {
        self.force_vec().push(v);
    }

    /// Reserves space for at least `additional` more values.
    ///
    /// If you know the count and plan to read every value, reserve before
    /// the first [payload](Self::append_bytes). A nonzero reservation
    /// decodes any pending payload and makes subsequent appends decode
    /// immediately. Reserving zero leaves the field unchanged.
    ///
    /// The count is in values. Here each payload takes three bytes.
    /// The first holds two values and the second holds three.
    ///
    /// ```
    /// use pbrs::rt::PackedI64;
    ///
    /// let mut ids = PackedI64::new();
    /// ids.reserve(5);
    /// ids.append_bytes(&[7, 0x80, 1])?;
    /// ids.append_bytes(&[1, 2, 3])?;
    /// assert!(ids.iter().copied().eq([7, 128, 1, 2, 3]));
    /// # Ok::<(), pbrs::ParseError>(())
    /// ```
    pub fn reserve(&mut self, additional: usize) {
        if additional == 0 {
            return;
        }
        self.force_vec().reserve(additional);
    }

    pub fn clear(&mut self) {
        self.inner = Field::Empty;
    }

    #[inline]
    pub fn as_view(&self) -> RepeatedView<'_, C::Elem> {
        RepeatedView::from_slice(self.as_slice())
    }

    pub fn as_mut(&mut self) -> RepeatedMut<'_, C::Elem> {
        RepeatedMut::from_vec(self.force_vec())
    }

    pub fn iter(&self) -> core::slice::Iter<'_, C::Elem> {
        self.as_slice().iter()
    }

    #[inline]
    fn as_slice(&self) -> &[C::Elem] {
        let i = match &self.inner {
            Field::Empty => return &[],
            Field::Values(values) => return values,
            Field::Boxed(inner) => inner,
        };
        if let Some(values) = i.caches.decoded() {
            return values;
        }
        i.first_slice()
    }

    /// The vector behind [`Self::as_mut`], for generated accessors.
    #[doc(hidden)]
    #[inline]
    pub fn as_mut_vec(&mut self) -> &mut Vec<C::Elem> {
        self.force_vec()
    }

    #[inline]
    #[expect(clippy::unreachable, reason = "the line above filled the slot")]
    fn force_vec(&mut self) -> &mut Vec<C::Elem> {
        if self.inner.is_empty_slot() {
            // A fresh field has no cached encoding or wire data.
            self.inner.fill(Field::from_values(Vec::new()));
        }
        match &mut self.inner {
            Field::Empty => unreachable!("just filled"),
            Field::Values(values) => values,
            Field::Boxed(i) => {
                // Fixed-width writers often borrow decoded values directly.
                // Discard any cached bytes without rebuilding an empty cell.
                i.caches.clear_encoded();
                // Repeated writes can keep using the decoded vector, even
                // after serializing it. Only a lazy or missing vector needs
                // preparation before the first edit.
                if !i.run.is_none() || i.caches.decoded_mut().is_none() {
                    i.materialize_for_write();
                }
                i.caches.decoded_mut().expect("packed decoded")
            }
        }
    }
}

impl<C: PackedCodec> Default for PackedInner<C> {
    fn default() -> Self {
        Self {
            run: Run::None,
            caches: Caches::default(),
        }
    }
}

impl<C: PackedCodec> PackedInner<C> {
    // Keep cache initialization outside the caller's reduction loop.
    #[inline(never)]
    fn first_slice(&self) -> &[C::Elem] {
        if let Some(view) = self.run.single_byte().and_then(C::borrowed_values) {
            return view;
        }
        self.read_run()
    }

    #[inline(never)]
    fn read_run(&self) -> &[C::Elem] {
        let wire = self.run.as_slice();
        if let Some(view) = wire.and_then(C::borrowed_values) {
            return view;
        }
        self.caches
            .decode_with(|| wire.map_or_else(Vec::new, |buf| C::decode_validated(buf, false)))
    }

    // The complete vector is still private. Initialize its cache directly,
    // keeping allocation and cache construction out of the setter.
    #[inline(never)]
    fn from_values(values: Vec<C::Elem>) -> Box<Self> {
        // Box::default can initialize the empty caches in place and
        // avoid staging the entire field on the stack.
        let mut inner = Box::<Self>::default();
        inner.caches.set_decoded(values);
        inner
    }

    fn from_run(run: Run) -> Box<Self> {
        let mut inner = Box::<Self>::default();
        inner.run = run;
        inner
    }

    // Keep the allocation, but take the values out of the field. Publish
    // them only after both runs decode. A custom decoder can write a
    // prefix and then fail or panic.
    #[inline(never)]
    fn append_validated(&mut self, buf: &[u8]) -> Result<(), ParseError> {
        self.caches.clear_encoded();
        // Complete validated varints can stay on the wire while the
        // combined payload fits. Other codecs keep per-run decoding.
        if can_reuse_varints::<C>()
            && self.caches.decoded_mut().is_none()
            && self.run.append_inline(buf)
        {
            return Ok(());
        }
        let mut items = if let Some(v) = self.caches.take_decoded() {
            self.run = Run::None;
            v
        } else if let Some(first) = self.run.take().as_slice() {
            let mut v = Vec::new();
            C::decode(first, &mut v)?;
            v
        } else {
            Vec::new()
        };
        C::decode(buf, &mut items)?;
        self.caches.set_decoded(items);
        Ok(())
    }

    // Keep lazy decoding out of the common edit path.
    #[inline(never)]
    fn materialize_for_write(&mut self) {
        if self.caches.decoded_mut().is_none() {
            // A failed append can leave neither a wire value nor a vector.
            let run = self.run.take();
            let v = run
                .as_slice()
                .map_or_else(Vec::new, |buf| C::decode_validated(buf, true));
            self.caches.set_decoded(v);
        } else {
            self.run = Run::None;
        }
    }

    // Keep the work of cloning a populated field off the empty path.
    #[inline(never)]
    fn clone_boxed(&self) -> Box<Self> {
        let mut copy = Box::new(Self {
            run: self.run.clone(),
            caches: Caches::default(),
        });
        // An unread run stays lazy. The new cache is still private, so
        // existing values can initialize it directly.
        if let Some(values) = self.caches.decoded() {
            copy.caches.set_decoded(values.clone());
        }
        copy
    }
}

impl<C: PackedCodec> Clone for Packed<C> {
    #[inline]
    fn clone(&self) -> Self {
        Self {
            inner: match &self.inner {
                Field::Empty => Field::Empty,
                Field::Values(values) => Field::Values(values.clone()),
                Field::Boxed(inner) => Field::Boxed(inner.clone_boxed()),
            },
        }
    }
}

impl<C: PackedCodec> crate::rt::MergeStorage for Packed<C> {
    fn merge_storage(&mut self, from: &Self) {
        if self.is_empty() {
            *self = from.clone();
        } else {
            self.force_vec().extend_from_slice(from.as_slice());
        }
    }
}

impl<C: PackedCodec> PartialEq for Packed<C> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<C: PackedCodec> core::fmt::Debug for Packed<C>
where
    C::Elem: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self.as_slice(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::encode_varint;

    #[test]
    fn canonical_u32_runs_reuse_the_input_across_window_boundaries() {
        fn check<C: PackedCodec>(bytes: &[u8]) {
            let mut field = Packed::<C>::new();
            field.append_wire(Wire::from_slice(bytes)).unwrap();
            let inner = field.inner.boxed().unwrap();
            let input = inner.run.as_slice().unwrap();
            let output = field.packed_bytes().unwrap();
            assert_eq!(output, bytes);
            assert!(core::ptr::eq(input, output));
            assert!(inner.caches.decoded().is_none());
        }
        for len in [19, 20, 21, 35, 36, 37] {
            let mut bytes = vec![1; len - 6];
            bytes.extend([0xff, 0xff, 0xff, 0xff, 0x0f, 0]);
            check::<VarintU32>(&bytes);
            check::<ZigZag32>(&bytes);
        }
    }

    #[test]
    fn wide_runs_are_reused_only_when_reencoding_changes_nothing() {
        let step = if cfg!(miri) { 37 } else { 1 };
        for prefix in (0..140).step_by(step) {
            for tenth in [0, 1, 2, 64, 127] {
                for suffix in [&[][..], &[0], &[0x80, 0], &[1; 70]] {
                    let mut bytes = vec![0; prefix];
                    bytes.extend([0xff; 9]);
                    bytes.push(tenth);
                    bytes.extend_from_slice(suffix);
                    let expected = if tenth != 1 {
                        Some(prefix + 9)
                    } else {
                        (suffix == [0x80, 0]).then_some(prefix + 11)
                    };
                    assert_eq!(first_varint_check::<VarintU64>(&bytes), expected);
                    assert_eq!(first_varint_check::<ZigZag64>(&bytes), expected);
                    let mut packed = Packed::<VarintU64>::new();
                    packed.append_bytes(&bytes).unwrap();
                    let mut canonical = Vec::new();
                    VarintU64::encode(packed.as_slice(), &mut canonical);
                    assert_eq!(packed.packed_bytes().unwrap().to_vec(), canonical);
                }
            }
        }
    }

    #[test]
    fn packed_checks_find_the_first_exception_across_overlapping_blocks() {
        // Shift the affected byte through every lane and across the scalar
        // and vector paths. A second overlong value must never mask the first.
        for prefix in 0..40 {
            for suffix in [0, 1, 13, 15, 16, 17, 32] {
                for fifth in [0, 1, 7, 8, 15, 16, 127, 128, 255] {
                    let mut bytes = vec![0; prefix];
                    bytes.extend([0x80, 0x80, 0x80, 0x80, fifth]);
                    if fifth >= 0x80 {
                        bytes.push(1);
                    }
                    bytes.extend(core::iter::repeat_n(0, suffix));
                    bytes.extend([0x80, 0]);
                    let expected = |narrows: bool| {
                        Some(if narrows || fifth == 0 {
                            prefix + 4
                        } else {
                            bytes.len() - 1
                        })
                    };
                    assert_eq!(
                        first_varint_check::<VarintI32>(&bytes),
                        expected(fifth >= 8)
                    );
                    assert_eq!(
                        first_varint_check::<VarintU32>(&bytes),
                        expected(fifth >= 16)
                    );
                    assert_eq!(first_varint_check::<VarintU64>(&bytes), expected(false));
                }
            }
        }
    }

    #[test]
    fn truncated_varint_fails() {
        let mut buf = Vec::new();
        encode_varint(&mut buf, 300);
        buf.pop();
        let last = buf.len() - 1;
        buf[last] |= 0x80;
        assert!(VarintI32::validate(&buf).is_err());
    }

    #[test]
    fn truncated_fixed_fails() {
        assert!(FixedU32::validate(&[1, 2, 3]).is_err());
        assert!(FixedU32::validate(&[1, 2, 3, 4]).is_ok());
    }

    #[test]
    fn append_bytes_fixed_decodes() {
        let mut fx = PackedFx32::new();
        let mut buf = Vec::new();
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        fx.append_bytes(&buf).unwrap();
        assert_eq!(fx.as_view().len(), 2);
        assert_eq!(fx.as_view().get(0).unwrap(), 1);
        assert_eq!(fx.as_view().get(1).unwrap(), 2);
    }

    #[test]
    fn append_keeps_wire_until_mut() {
        let mut buf = Vec::new();
        encode_varint(&mut buf, 1);
        encode_varint(&mut buf, 2);
        let mut p = PackedI32::new();
        p.append_wire(Wire::from_slice(&buf)).unwrap();
        assert_eq!(p.packed_bytes(), Some(buf.as_slice()));
        assert_eq!(p.as_view().len(), 2);
        p.push(3);
        assert_eq!(p.as_view().len(), 3);
        let mut fx = PackedFx32::new();
        fx.append_wire(Wire::from_slice(&1u32.to_le_bytes()))
            .unwrap();
        assert!(fx.packed_bytes().is_some());
        fx.push(2);
        assert_eq!(fx.packed_bytes().map(|p| p.len()), Some(8));
    }

    #[test]
    fn empty_eq_and_zeroed() {
        let z: PackedI32 = unsafe { core::mem::zeroed() };
        assert!(z.is_empty());
        assert_eq!(z, PackedI32::new());
        drop(z);
    }

    #[test]
    fn packed_byte_len_passthrough() {
        assert_eq!(super::packed_byte_len(0, 8), 0);
        assert_eq!(super::packed_byte_len(3, 4), 12);
        assert_eq!(
            super::packed_byte_len(usize::MAX / 8, 8),
            usize::MAX / 8 * 8
        );
    }

    #[test]
    #[should_panic(expected = "packed encode length overflow")]
    fn packed_byte_len_overflow_fails_closed() {
        let _ = super::packed_byte_len(usize::MAX / 8 + 1, 8);
    }

    /// Scalar one-varint-at-a-time decode (reference for the SIMD loops).
    fn scalar_decode_u64(buf: &[u8]) -> Result<Vec<u64>, ParseError> {
        let mut i = 0;
        let mut out = Vec::new();
        while i < buf.len() {
            out.push(decode_varint(buf, &mut i)?);
        }
        Ok(out)
    }

    #[test]
    fn simd_bulk_decode_matches_scalar() {
        // Shapes hitting every bulk path: all-singles, all-pairs, mixed,
        // and pair runs split across 16-byte chunk boundaries.
        let mut bufs: Vec<Vec<u8>> = Vec::new();
        bufs.push((0..64u8).collect());
        let mut pairs = Vec::new();
        for i in 0..32u8 {
            pairs.push(0x80 | (i & 0x7f));
            pairs.push(i & 0x7f);
        }
        bufs.push(pairs);
        let mut mixed = Vec::new();
        for i in 0..24u8 {
            mixed.push(i);
            mixed.push(0x80 | i);
            mixed.push(0x01);
        }
        bufs.push(mixed);
        for prefix in [7usize, 15, 17, 31] {
            let mut v = vec![0x11u8; prefix];
            for i in 0..16u8 {
                v.push(0x80 | i);
                v.push(0x02);
            }
            bufs.push(v);
        }
        // Canonical encodings of 0..256 (packed_256 shape) plus an
        // overlong pair and a truncated tail variant.
        let mut p256 = Vec::new();
        for i in 0..256u64 {
            encode_varint(&mut p256, i);
        }
        bufs.push(p256.clone());
        let mut overlong = p256.clone();
        overlong.extend_from_slice(&[0x80, 0x00]);
        bufs.push(overlong);
        let mut trunc = p256;
        trunc.push(0x80);
        bufs.push(trunc);

        for buf in &bufs {
            let expect = scalar_decode_u64(buf);
            let mut i32_out = Vec::new();
            let i32_res = VarintI32::decode(buf, &mut i32_out);
            let mut u64_out = Vec::new();
            let u64_res = VarintU64::decode(buf, &mut u64_out);
            let mut zz_out = Vec::new();
            let zz_res = ZigZag32::decode(buf, &mut zz_out);
            let mut b_out = Vec::new();
            let b_res = Bools::decode(buf, &mut b_out);
            match &expect {
                Ok(values) => {
                    assert!(i32_res.is_ok());
                    assert!(u64_res.is_ok());
                    assert!(zz_res.is_ok());
                    assert!(b_res.is_ok());
                    assert_eq!(u64_out, *values);
                    assert_eq!(
                        i32_out,
                        values.iter().map(|v| *v as i32).collect::<Vec<_>>()
                    );
                    assert_eq!(
                        zz_out,
                        values
                            .iter()
                            .map(|v| decode_zigzag32(*v))
                            .collect::<Vec<_>>()
                    );
                    assert_eq!(b_out, values.iter().map(|v| *v != 0).collect::<Vec<_>>());
                }
                Err(_) => {
                    assert!(i32_res.is_err());
                    assert!(u64_res.is_err());
                    assert!(zz_res.is_err());
                    assert!(b_res.is_err());
                }
            }
        }
    }
}
