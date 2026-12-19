//! Binary wire codec. No schema.
#![allow(
    clippy::unwrap_used,
    reason = "fixed32/64 try_into and 16-byte SIMD chunk after a length check"
)]

use crate::error::ParseError;
use crate::internal::MAX_MESSAGE_BYTES;
#[cfg(not(pbrs_std))]
use alloc::{boxed::Box, vec::Vec};
use bytes::{BufMut, Bytes, BytesMut};
#[cfg(target_arch = "aarch64")]
use core::arch::aarch64::*;
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::*;

/// Byte sink for binary encode. Implemented for every [`BufMut`] (`Vec<u8>`,
/// `BytesMut`, tonic `EncodeBuf`).
///
/// `push` / `extend_from_slice` match generated `write_to` bodies so those
/// methods can target `EncodeBuf` without a per-message `Vec`.
pub trait WireOut {
    fn put_u8(&mut self, b: u8);
    fn put_slice(&mut self, data: &[u8]);

    #[inline]
    fn push(&mut self, b: u8) {
        self.put_u8(b);
    }

    #[inline]
    fn extend_from_slice(&mut self, data: &[u8]) {
        self.put_slice(data);
    }

    /// Hand a large field buffer to the sink without copying. The default
    /// copies, so every existing sink (and old generated code, which never
    /// calls this) behaves exactly as before. Segmented sinks override it to
    /// retain `b` and emit it as its own segment (PK-11).
    #[inline]
    fn put_shared(&mut self, b: &Bytes) {
        self.put_slice(b);
    }

    /// Whether `put_shared` retains without copying. Sinks that override
    /// `put_shared` must override this to `true`; the default `false`
    /// keeps callers from paying for a shareable handle (e.g. a `Bytes`
    /// clone, which can promote a unique buffer) that would only be
    /// copied back out.
    #[inline]
    fn supports_shared(&self) -> bool {
        false
    }

    /// Run `write` against a contiguous buffer that becomes part of this sink.
    ///
    /// The default encodes into a temporary buffer and copies it in. Sinks
    /// that already have a `BytesMut` override this and skip that copy.
    /// This generic helper requires a sized sink; the other methods remain
    /// available through `dyn WireOut`.
    #[inline]
    fn write_contiguous<R>(&mut self, write: impl FnOnce(&mut BytesMut) -> R) -> R
    where
        Self: Sized,
    {
        let mut buf = BytesMut::new();
        let result = write(&mut buf);
        self.put_slice(&buf);
        result
    }
}

impl<T: BufMut + ?Sized> WireOut for T {
    #[inline]
    fn put_u8(&mut self, b: u8) {
        <T as BufMut>::put_u8(self, b);
    }

    #[inline]
    fn put_slice(&mut self, data: &[u8]) {
        crate::copy_counts::note_emit(data.len());
        <T as BufMut>::put_slice(self, data);
    }
}

pub const WIRE_VARINT: u32 = 0;
pub const WIRE_I64: u32 = 1;
pub const WIRE_LEN: u32 = 2;
pub const WIRE_SGROUP: u32 = 3;
pub const WIRE_EGROUP: u32 = 4;
pub const WIRE_I32: u32 = 5;

/// Largest legal protobuf field number (2^29 - 1).
///
/// Shared by tag decode and table validation so the bound lives in one place.
pub const MAX_FIELD_NUMBER: u32 = 536_870_911;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnknownField {
    Varint { number: u32, value: u64 },
    Fixed64 { number: u32, value: u64 },
    LengthDelimited { number: u32, value: Vec<u8> },
    Group { number: u32, fields: UnknownFields },
    Fixed32 { number: u32, value: u32 },
}

/// An empty unknown-field list occupies one pointer.
/// Named `fields` so generated `self.unknown.fields.push(...)` keeps working.
#[expect(
    clippy::box_collection,
    reason = "unknown fields stay a boxed vec so empty messages stay small"
)]
#[derive(Clone, Debug)]
pub struct FieldList(Option<Box<Vec<UnknownField>>>);

impl Default for FieldList {
    #[inline]
    fn default() -> Self {
        Self(None)
    }
}

impl PartialEq for FieldList {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}
impl Eq for FieldList {}

impl FieldList {
    const EMPTY: &'static [UnknownField] = &[];

    #[inline]
    pub fn as_slice(&self) -> &[UnknownField] {
        self.0.as_ref().map_or(Self::EMPTY, |v| v.as_slice())
    }

    pub fn push(&mut self, value: UnknownField) {
        self.0
            .get_or_insert_with(|| Box::new(Vec::new()))
            .push(value);
    }

    pub fn extend<I: IntoIterator<Item = UnknownField>>(&mut self, iter: I) {
        let mut iter = iter.into_iter();
        let Some(first) = iter.next() else {
            return;
        };
        let v = self.0.get_or_insert_with(|| Box::new(Vec::new()));
        v.push(first);
        v.extend(iter);
    }

    #[inline]
    pub fn iter(&self) -> core::slice::Iter<'_, UnknownField> {
        self.as_slice().iter()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|v| v.is_empty())
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// Retain matching records in their existing order, without allocating.
    pub fn retain(&mut self, keep: impl FnMut(&UnknownField) -> bool) {
        if let Some(fields) = self.0.as_mut() {
            fields.retain(keep);
        }
    }
}

impl<'a> IntoIterator for &'a FieldList {
    type Item = &'a UnknownField;
    type IntoIter = core::slice::Iter<'a, UnknownField>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnknownFields {
    pub fields: FieldList,
}

impl UnknownFields {
    pub fn clear(&mut self) {
        self.fields.clear();
    }

    #[inline]
    pub fn encoded_len(&self) -> u64 {
        if self.fields.is_empty() {
            0
        } else {
            self.nonempty_len()
        }
    }

    #[inline(never)]
    fn nonempty_len(&self) -> u64 {
        self.fields.iter().map(UnknownField::encoded_len).sum()
    }

    // Always inlined: the empty check folds into the caller and the
    // cold loop body stays out-of-line, saving a call on every encode
    // (PK-22).
    #[inline(always)]
    pub fn encode(&self, out: &mut impl WireOut) {
        for f in self.fields.iter() {
            f.encode(out);
        }
    }
}

impl UnknownField {
    fn encoded_len(&self) -> u64 {
        match self {
            Self::Varint { number, value } => tag_len(*number, WIRE_VARINT) + varint_len(*value),
            Self::Fixed64 { number, .. } => tag_len(*number, WIRE_I64) + 8,
            Self::Fixed32 { number, .. } => tag_len(*number, WIRE_I32) + 4,
            Self::LengthDelimited { number, value } => {
                tag_len(*number, WIRE_LEN) + varint_len(value.len() as u64) + value.len() as u64
            }
            Self::Group { number, fields } => {
                tag_len(*number, WIRE_SGROUP) + fields.encoded_len() + tag_len(*number, WIRE_EGROUP)
            }
        }
    }

    fn encode(&self, out: &mut impl WireOut) {
        match self {
            Self::Varint { number, value } => {
                encode_tag(out, *number, WIRE_VARINT);
                encode_varint(out, *value);
            }
            Self::Fixed64 { number, value } => {
                encode_tag(out, *number, WIRE_I64);
                out.extend_from_slice(&value.to_le_bytes());
            }
            Self::Fixed32 { number, value } => {
                encode_tag(out, *number, WIRE_I32);
                out.extend_from_slice(&value.to_le_bytes());
            }
            Self::LengthDelimited { number, value } => {
                encode_len_field(out, *number, value);
            }
            Self::Group { number, fields } => {
                encode_tag(out, *number, WIRE_SGROUP);
                fields.encode(out);
                encode_tag(out, *number, WIRE_EGROUP);
            }
        }
    }
}

#[inline(always)]
pub fn varint_len(value: u64) -> u64 {
    if value < 0x80 {
        return 1;
    }

    // A varint with k continuation bytes has 7k+1 to 7k+7 significant
    // bits. Since k <= 9 for a u64, 64k <= 9 * bits < 64(k+1).
    // This gives the exact number of extra bytes without a shift loop.
    let bits = u64::BITS - value.leading_zeros();
    1 + u64::from((bits * 9) >> 6)
}

/// Continuation-bit mask of a 16-byte varint run (PK-04).
///
/// Bit `i` is set iff `chunk[i]` has the varint continuation bit
/// (`byte >= 0x80`). NEON (`aarch64`) and SSE2 (`x86_64`) builds compute it
/// with one unaligned vector load plus a SIMD reduction; every other target
/// uses a scalar byte loop with identical results. SSE2 is part of the
/// x86-64 baseline and ASIMD of aarch64, so no runtime feature check is
/// needed. Shared by the two bulk loops below, which in turn serve the
/// generated inline path and the table engine through `validate_varints`
/// and `PackedCodec::decode`.
#[inline(always)]
fn cont_mask16(chunk: &[u8; 16]) -> u16 {
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: `vld1q_u8` reads exactly the 16 bytes behind the shared
        // reference (no alignment requirement, no over-read); the remaining
        // intrinsics operate on register values only, so aliasing,
        // out-of-bounds access, and use-after-free are impossible. The
        // weights vector is a compile-time constant transmuted to a register
        // (same size and alignment; every bit pattern is a valid vector).
        // See docs/unsafe-invariants.md §11.
        unsafe {
            let v = vld1q_u8(chunk.as_ptr());
            // 0xFF per lane whose byte is >= 0x80 (negative as i8).
            let hi = vcltq_s8(vreinterpretq_s8_u8(v), vdupq_n_s8(0));
            let weights: uint8x16_t =
                core::mem::transmute([1u8, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128]);
            let m = vandq_u8(hi, weights);
            u16::from(vaddv_u8(vget_low_u8(m))) | (u16::from(vaddv_u8(vget_high_u8(m))) << 8)
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: `_mm_loadu_si128` reads exactly the 16 bytes behind the
        // shared reference (explicitly unaligned-safe, no over-read);
        // `_mm_movemask_epi8` only packs register sign bits, so aliasing,
        // out-of-bounds access, and use-after-free are impossible.
        // See docs/unsafe-invariants.md §11.
        unsafe {
            let v = _mm_loadu_si128(chunk.as_ptr() as *const __m128i);
            _mm_movemask_epi8(v) as u16
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let mut mask = 0u16;
        for (i, b) in chunk.iter().enumerate() {
            if *b >= 0x80 {
                mask |= 1 << i;
            }
        }
        mask
    }
}

/// `cont_mask16` pattern of eight consecutive 2-byte varints: bytes
/// 0,2,...,14 carry a continuation bit and bytes 1,3,...,15 terminate.
const VARINT_PAIRS_MASK16: u16 = 0x5555;

/// Packed-varint well-formedness without materializing values.
///
/// An overflow needs ten bytes. Check full windows first, then
/// shorten the tail at known value boundaries.
#[inline]
pub fn validate_varints(buf: &[u8]) -> Result<(), ParseError> {
    let mut tail = if buf.len() >= 16 {
        &buf[validate_bulk_16(buf)?..]
    } else {
        buf
    };
    while let Some((ten, rest)) = tail.split_first_chunk::<10>() {
        if ten[9] <= 1 {
            // Whether this is one value or several, all ten bytes fit.
            tail = rest;
        } else if let Some(end) = ten[..9].iter().rposition(|&byte| byte < 0x80) {
            tail = &tail[end + 1..];
        } else {
            return Err(ParseError::new("varint overflow"));
        }
    }
    // No remaining value can overflow. The last one must terminate.
    if tail.last().is_some_and(|&byte| byte >= 0x80) {
        return Err(ParseError::new("truncated varint"));
    }
    Ok(())
}

#[inline]
fn validate_tenths(chunk: &[u8], mask: u64) -> Result<(), ParseError> {
    // Bit i of each mask marks a run ending at byte i. A tenth byte
    // after nine continuations must terminate with payload 0 or 1.
    let pairs = mask & (mask << 1);
    let fours = pairs & (pairs << 2);
    let eights = fours & (fours << 4);
    let mut tenths = (eights << 1) & (mask << 9);
    while tenths != 0 {
        if chunk
            .get(tenths.trailing_zeros() as usize)
            .is_some_and(|&b| b > 1)
        {
            return Err(ParseError::new("varint overflow"));
        }
        tenths &= tenths - 1;
    }

    Ok(())
}

/// Check mixed-width runs in overlapping windows. The first window starts
/// at a value boundary. Each subsequent window includes the previous nine
/// bytes, so we can check every possible tenth byte without carrying state.
#[inline(never)]
fn validate_mixed_runs(mut buf: &[u8]) -> Result<&[u8], ParseError> {
    const WINDOW: usize = 64;
    const STEP: usize = WINDOW - 9;
    while let Some(chunk) = buf.first_chunk::<WINDOW>() {
        let mut mask = 0_u64;
        for (i, part) in chunk.chunks_exact(16).enumerate() {
            mask |= u64::from(cont_mask16(part.try_into().unwrap())) << (16 * i);
        }

        validate_tenths(chunk, mask)?;
        if buf.len() < WINDOW + STEP {
            // Only the last window needs to find a value boundary.
            // Recheck the unfinished suffix with the ordinary tail.
            return Ok(&buf[WINDOW - mask.leading_ones() as usize..]);
        }
        buf = &buf[STEP..];
    }
    Ok(buf)
}

/// SIMD bulk validation over the 16-byte-chunk portion of `buf` starting
/// at a varint boundary. Returns the next boundary with fewer than
/// 16 bytes left. A terminator at the end of each eight-byte half proves
/// that no varint in the chunk reaches the tenth byte where overflow is
/// possible. Otherwise handle a leading nine- or ten-byte value directly,
/// switch to overlapping windows for longer mixed runs, or check the
/// run across the middle and advance to the last terminator.
/// Out-of-line by design: one call per field keeps the `validate_varints`
/// shell (and its inlining) unchanged for short buffers.
#[inline(never)]
fn validate_bulk_16(buf: &[u8]) -> Result<usize, ParseError> {
    if buf.len() <= 32 {
        let mask = cont_mask32(buf);
        validate_tenths(buf, u64::from(mask))?;
        if buf[buf.len() - 1] >= 128 {
            return Err(ParseError::new("truncated varint"));
        }
        return Ok(buf.len());
    }
    let mut remaining = buf;
    while let Some((chunk, tail)) = remaining.split_first_chunk::<16>() {
        let mask = cont_mask16(chunk);
        // Bits 7 and 15 are the continuation flags of bytes 8 and 16.
        if mask & 0x8080 == 0 {
            remaining = tail;
            continue;
        }
        // Nine continuations require a tenth byte of 0 or 1. This
        // includes negative int32 and int64 values on the wire.
        if mask & 0x01ff == 0x01ff {
            if chunk[9] > 1 {
                return Err(ParseError::new("varint overflow"));
            }
            remaining = &remaining[10..];
            // At a value boundary, ten bytes ending in 0 or 1 are
            // always valid. Any earlier terminator makes every value
            // shorter than ten bytes. A larger last byte is inconclusive.
            while let Some((next, rest)) = remaining.split_first_chunk::<10>() {
                if next[9] > 1 {
                    break;
                }
                remaining = rest;
            }
            continue;
        }
        if remaining.len() >= 64 {
            remaining = validate_mixed_runs(remaining)?;
            continue;
        }
        // Eight leading continuations now prove a nine-byte value.
        if mask & 0x00ff == 0x00ff {
            remaining = &remaining[9..];
            continue;
        }
        // A run of nine continuation bits must span bits 7 and 8.
        // Its start is just after the last terminator in the low byte.
        // At offset 7 the tenth byte is outside the window, so leave
        // that value for the next iteration or the scalar tail.
        if mask & 0x0180 == 0x0180 {
            let start = 8 - (mask as u8).leading_ones() as usize;
            if start < 7 && (mask >> start) & 0x01ff == 0x01ff && chunk[start + 9] > 1 {
                return Err(ParseError::new("varint overflow"));
            }
        }
        // The low byte has a terminator. Invert the 16-bit mask before
        // widening so its highest set bit is the last terminator.
        let end = (u32::BITS - u32::from(!mask).leading_zeros()) as usize;
        remaining = &remaining[end..];
    }
    Ok(buf.len() - remaining.len())
}

/// Continuations for 16 to 32 bytes. Both loads stay in the slice.
/// The two masks agree on the bytes shared by overlapping loads.
#[inline]
fn cont_mask32(buf: &[u8]) -> u32 {
    let low = cont_mask16(buf.first_chunk::<16>().unwrap());
    let high = cont_mask16(buf.last_chunk::<16>().unwrap());
    u32::from(low) | (u32::from(high) << (buf.len() - 16))
}

/// A validated varint ends at every clear continuation bit. Count
/// complete values once before allocating. Keep room for appends without
/// rounding a large run just above a power of two to nearly twice its size.
pub(crate) fn decoded_capacity(buf: &[u8]) -> usize {
    if buf.len() < 16 {
        return 0;
    }
    let count = if buf.len() <= 32 {
        buf.len() - cont_mask32(buf).count_ones() as usize
    } else {
        count_varints(buf)
    };
    // Match Vec's minimum for four- and eight-byte scalars. Bound the
    // extra capacity by one eighth of the run, including a partial group.
    let count = count.max(4);
    count.next_power_of_two().min(count + count.div_ceil(8))
}

fn count_varints(buf: &[u8]) -> usize {
    // Eight independent byte counters can safely sum 255 words at once.
    let mut count = 0usize;
    for block in buf.chunks(8 * 255) {
        let mut words = block.chunks_exact(8);
        let mut lanes = 0u64;
        for word in &mut words {
            let value = u64::from_ne_bytes(word.try_into().unwrap());
            lanes += (!value >> 7) & 0x0101_0101_0101_0101;
        }
        count += lanes
            .to_ne_bytes()
            .iter()
            .map(|&b| usize::from(b))
            .sum::<usize>();
        count += words.remainder().iter().filter(|&&b| b < 128).count();
    }
    count
}

/// Reconstruct one complete varint after its length and range are known.
/// Each fixed length lets the compiler unroll the payload shifts.
#[inline]
fn packed_value<const N: usize>(chunk: &[u8]) -> u64 {
    const { assert!(N >= 1 && N <= 10) };
    if N >= 8 {
        // Compact eight seven-bit payloads into pairs, quads, then
        // one 56-bit prefix. The caller has checked any tenth byte.
        let word = u64::from_le_bytes(*chunk.first_chunk::<8>().unwrap());
        let pairs = (word & 0x007f_007f_007f_007f) | ((word >> 1) & 0x3f80_3f80_3f80_3f80);
        let quads = (pairs & 0x0000_3fff_0000_3fff) | ((pairs >> 2) & 0x0fff_c000_0fff_c000);
        let mut value = (quads & 0x0fff_ffff) | ((quads >> 32) << 28);
        for (j, &byte) in chunk[..N].iter().enumerate().skip(8) {
            value |= u64::from(byte & 0x7f) << (7 * j);
        }
        return value;
    }
    // The final byte has a clear continuation bit.
    let mut value = u64::from(chunk[N - 1]) << (7 * (N - 1));
    for (j, &byte) in chunk[..N - 1].iter().enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * j);
    }
    value
}

// Nine consecutive ten-byte values would each be pushed separately,
// growing a fresh vector to 16 slots even if the next value is invalid.
// Check both ends first so runs of short values at either end of
// the prefix rule out the reservation without scanning the middle.
#[inline(never)]
fn starts_with_nine_wide_varints(prefix: &[u8; 90]) -> bool {
    if prefix[0] & prefix[80] < 0x80 {
        return false;
    }
    prefix
        .rchunks_exact(10)
        .all(|value| value[9] <= 1 && value[..9].iter().fold(0xff, |bits, &b| bits & b) >= 0x80)
}

/// Extend adjacent groups of complete, equal-width values. The extra
/// byte after a 15-byte group belongs to the next window, so ignore
/// its continuation bit when comparing the next group.
#[inline(always)]
fn extend_run<const WIDTH: usize, T>(
    bytes: &[u8],
    mask: u16,
    out: &mut Vec<T>,
    conv: &impl Fn(u64) -> T,
) -> usize {
    let stride = 16 / WIDTH * WIDTH;
    let used = u16::MAX >> (16 - stride);
    let mut len = stride;
    while let Some(next) = bytes[len..].first_chunk::<16>() {
        if (cont_mask16(next) ^ mask) & used != 0 {
            break;
        }
        len += stride;
    }
    out.extend(
        bytes[..len]
            .chunks_exact(WIDTH)
            .map(|part| conv(packed_value::<WIDTH>(part))),
    );
    len
}

/// Decode complete packed varints until fewer than 16 bytes remain.
/// Only consume a known width if the mask proves the value ends there.
/// Reject overflow before pushing the value, preserving the partial
/// output prefix for every packed integer and boolean codec.
/// Out-of-line by design: one call per field keeps the `decode` shells
/// (and their inlining) unchanged for short buffers.
#[inline(never)]
pub(crate) fn bulk_decode_varints<T, F>(
    buf: &[u8],
    mut i: usize,
    out: &mut Vec<T>,
    conv: F,
) -> Result<usize, ParseError>
where
    F: Fn(u64) -> T,
{
    let n = buf.len();
    // Every valid varint occupies at most ten bytes. Once even the
    // minimum count exceeds one full chunk of single-byte values, skip
    // early Vec growth steps. Cap the initial request at 1 KiB for u64,
    // even on malformed input. Respect storage supplied by the caller.
    if n - i >= 9 * 10 && out.capacity() == 0 {
        if n - i > 16 * 10 {
            let minimum = (n - i).div_ceil(10);
            out.reserve(minimum.min(128).next_power_of_two());
        } else if starts_with_nine_wide_varints(buf[i..].first_chunk::<90>().unwrap()) {
            out.reserve(16);
        }
    }
    while n - i >= 16 {
        let chunk = buf[i..].first_chunk::<16>().unwrap();
        let mask = cont_mask16(chunk);
        if mask == 0 {
            out.extend(chunk.iter().map(|b| conv(u64::from(*b))));
            i += 16;
            continue;
        }
        if mask == VARINT_PAIRS_MASK16 {
            out.extend(
                chunk
                    .chunks_exact(2)
                    .map(|p| conv(u64::from(p[0] & 0x7f) | (u64::from(p[1]) << 7))),
            );
            i += 16;
            continue;
        }
        // A nine- or ten-byte value fills more than half the window.
        // Consume it alone so the next full run stays aligned.
        if mask & 0xff == 0xff {
            if chunk[8] < 128 {
                out.push(conv(packed_value::<9>(chunk)));
                i += 9;
            } else {
                if chunk[9] > 1 {
                    return Err(ParseError::new("varint overflow"));
                }
                out.push(conv(packed_value::<10>(chunk)));
                i += 10;
            }
            continue;
        }
        // A terminator in the first eight bytes is now guaranteed.
        // Preserve bulk copies for runs of single-byte values.
        if mask & 0x0f == 0 || mask == !VARINT_PAIRS_MASK16 {
            let singles = mask.trailing_zeros() as usize;
            out.extend(chunk[..singles].iter().map(|b| conv(u64::from(*b))));
            i += singles;
            continue;
        }
        // Skip group dispatch unless every common bit continues.
        // Three- and five-byte groups leave the last byte unused.
        const THREE: u16 = 0x36db;
        const FOUR: u16 = 0x7777;
        const FIVE: u16 = 0x3def;
        const EIGHT: u16 = 0x7f7f;
        const SHARED: u16 = THREE & FOUR & FIVE & EIGHT;
        if mask & SHARED == SHARED {
            let bytes = &buf[i..];
            let run = match mask {
                FOUR => extend_run::<4, _>(bytes, mask, out, &conv),
                EIGHT => extend_run::<8, _>(bytes, mask, out, &conv),
                _ if mask & 0x7fff == THREE => extend_run::<3, _>(bytes, mask, out, &conv),
                _ if mask & 0x7fff == FIVE => extend_run::<5, _>(bytes, mask, out, &conv),
                _ => 0,
            };
            if run != 0 {
                i += run;
                continue;
            }
        }
        let mut ends = !mask;
        // A terminator followed by four single-byte values marks
        // the last mixed value before the next bulk append.
        let pairs = ends & (ends >> 1);
        let runs = pairs & (pairs >> 2) & (ends >> 4);
        if runs != 0 {
            ends &= (2u16 << runs.trailing_zeros()) - 1;
        }
        // With no adjacent continuations every complete value has one
        // or two bytes. Use the distance between its first and last
        // bytes (zero or one) to select the second group of seven bits.
        // An unfinished value at byte 15 stays in the next window.
        if mask & (mask >> 1) == 0 {
            let mut start = 0usize;
            while ends != 0 {
                let end = ends.trailing_zeros() as usize;
                let high = u64::from(chunk[end]) * (end - start) as u64;
                out.push(conv(u64::from(chunk[start] & 0x7f) | (high << 7)));
                start = end + 1;
                ends &= ends - 1;
            }
            i += start;
            continue;
        }
        const MASKS: [u64; 11] = {
            let mut masks = [u64::MAX; 11];
            let mut i = 0;
            while i < 10 {
                masks[i] = (1u64 << (i * 7)) - 1;
                i += 1;
            }
            masks
        };
        // Concatenate all sixteen groups of seven payload bits. The
        // terminators give exact bit offsets without dispatching by width.
        let lo = u128::from(packed_value::<8>(chunk));
        let hi = u128::from(packed_value::<8>(&chunk[8..]));
        let payload = lo | (hi << 56);
        let mut start = 0usize;
        while ends != 0 {
            let end = ends.trailing_zeros() as usize + 1;
            let width = end - start;
            if width > 10 || (width == 10 && chunk[end - 1] > 1) {
                return Err(ParseError::new("varint overflow"));
            }
            let value = (payload >> (start * 7)) as u64;
            let mask = MASKS[width];
            out.push(conv(value & mask));
            start = end;
            ends &= ends - 1;
        }
        i += start;
    }
    Ok(i)
}

// Generated messages often live in another crate, so expose only the small
// common path for cross-crate inlining and keep the uncommon loop shared.
#[inline]
pub fn decode_varint(buf: &[u8], pos: &mut usize) -> Result<u64, ParseError> {
    let start = *pos;
    let rest = &buf[start..];
    if let Some(&b0) = rest.first() {
        if b0 < 0x80 {
            *pos = start + 1;
            return Ok(u64::from(b0));
        }
        if rest.len() >= 2 && rest[1] < 0x80 {
            *pos = start + 2;
            return Ok(u64::from(b0 & 0x7f) | (u64::from(rest[1]) << 7));
        }
    }
    decode_varint_slow(buf, pos)
}

#[inline(never)]
fn decode_varint_slow(buf: &[u8], pos: &mut usize) -> Result<u64, ParseError> {
    let rest = &buf[*pos..];
    // The caller already checked both continuation bits when both bytes
    // were present. Decode those payload bits together and resume at byte 3.
    if let [lo, hi, ..] = rest {
        let mut result = u64::from(lo & 0x7f) | (u64::from(hi & 0x7f) << 7);
        for i in 2..10 {
            let Some(&byte) = rest.get(i) else { break };
            if i == 9 && byte > 1 {
                *pos += 10;
                return Err(ParseError::new("varint overflow"));
            }
            result |= u64::from(byte & 0x7f) << (7 * i);
            if byte < 0x80 {
                *pos += i + 1;
                return Ok(result);
            }
        }
    }
    // Includes an empty input and a lone continuation byte.
    *pos += rest.len();
    Err(ParseError::new("truncated varint"))
}

#[inline(always)]
pub fn encode_varint(out: &mut impl WireOut, value: u64) {
    // One- and two-byte fast paths stay inline: tags, small values, and
    // small lengths dominate encode traffic. The two-byte form emits via
    // a single `put_slice`. Keep the remaining widths out of line to
    // avoid duplicating their code in small `write_to` bodies (PK-22).
    if value < 0x80 {
        out.push(value as u8);
    } else if value < 0x4000 {
        out.extend_from_slice(&[(value as u8) | 0x80, (value >> 7) as u8]);
    } else {
        encode_varint_slow(out, value);
    }
}

// Spread the low 56 bits into two 28-bit groups, then four 14-bit
// groups, then eight 7-bit groups. Each split opens space for the
// continuation bits.
#[inline(always)]
fn varint_groups(value: u64) -> u64 {
    let halves = (value & 0x0fff_ffff) | ((value << 4) & 0x0fff_ffff_0000_0000);
    let pairs = (halves & 0x0000_3fff_0000_3fff) | ((halves << 2) & 0x3fff_0000_3fff_0000);
    (pairs & 0x007f_007f_007f_007f) | ((pairs << 1) & 0x7f00_7f00_7f00_7f00)
}

/// Encode lengths 3–10 with a single `put_slice` per value.
#[cold]
#[inline(never)]
fn encode_varint_slow(out: &mut impl WireOut, value: u64) {
    debug_assert!(value >= 0x4000);
    if value >= 1 << 49 {
        let groups = varint_groups(value);
        let head = (groups | 0x8080_8080_8080_8080).to_le_bytes();
        if value >= 1 << 63 {
            // The high byte already includes the ninth continuation bit.
            // Bit 63 is also the only payload bit in the last byte.
            let mut buf = [0u8; 10];
            buf[..8].copy_from_slice(&head);
            let tail = (value >> 56) as u16 | 0x0100;
            buf[8..].copy_from_slice(&tail.to_le_bytes());
            out.extend_from_slice(&buf);
        } else if value >= 1 << 56 {
            let mut buf = [0u8; 9];
            buf[..8].copy_from_slice(&head);
            buf[8] = (value >> 56) as u8;
            out.extend_from_slice(&buf);
        } else {
            // Only the first seven groups continue.
            out.extend_from_slice(&(groups | 0x0080_8080_8080_8080).to_le_bytes());
        }
        return;
    }

    encode_varint_medium(out, value);
}

// Keep these branches separate. Inlining them increased register saves
// and restores for the eight- to ten-byte path (PK-32h).
#[inline(never)]
fn encode_varint_medium(out: &mut impl WireOut, value: u64) {
    // All but the last group continue. Constant slice lengths allow
    // the sink to copy the whole varint inline.
    let groups = varint_groups(value);
    if value < 1 << 21 {
        out.extend_from_slice(&(groups | 0x8080).to_le_bytes()[..3]);
    } else if value < 1 << 28 {
        out.extend_from_slice(&(groups | 0x80_8080).to_le_bytes()[..4]);
    } else if value < 1 << 35 {
        out.extend_from_slice(&(groups | 0x8080_8080).to_le_bytes()[..5]);
    } else if value < 1 << 42 {
        out.extend_from_slice(&(groups | 0x80_8080_8080).to_le_bytes()[..6]);
    } else {
        out.extend_from_slice(&(groups | 0x8080_8080_8080).to_le_bytes()[..7]);
    }
}

#[inline(always)]
pub fn encode_tag(out: &mut impl WireOut, number: u32, wire: u32) {
    encode_varint(out, u64::from((number << 3) | wire));
}

pub fn tag_len(number: u32, wire: u32) -> u64 {
    varint_len(u64::from((number << 3) | wire))
}

/// Read a field key. Like generated C++ and upb, accept non-minimal
/// encodings within the five-byte limit for a 32-bit tag.
#[inline(always)]
pub fn decode_tag(buf: &[u8], pos: &mut usize) -> Result<(u32, u32), ParseError> {
    if let Some(&b) = buf.get(*pos) {
        let number = if b < 128 {
            *pos += 1;
            u32::from(b >> 3)
        } else if let Some(&next @ 0..=127) = buf.get(*pos + 1) {
            *pos += 2;
            u32::from((b & 127) >> 3) | (u32::from(next) << 4)
        } else {
            return decode_tag_slow(buf, pos);
        };
        if number == 0 {
            return Err(ParseError::new("illegal field number"));
        }
        return Ok((number, u32::from(b & 7)));
    }
    decode_tag_slow(buf, pos)
}

#[inline(never)]
fn decode_tag_slow(buf: &[u8], pos: &mut usize) -> Result<(u32, u32), ParseError> {
    let start = *pos;
    let tag = decode_varint(buf, pos)?;
    if *pos - start > 5 {
        return Err(ParseError::new("overlong tag varint"));
    }
    if tag > u64::from(u32::MAX) {
        return Err(ParseError::new("tag overflow"));
    }
    let wire = (tag & 7) as u32;
    let number = (tag >> 3) as u32;
    if number == 0 || number > MAX_FIELD_NUMBER {
        return Err(ParseError::new("illegal field number"));
    }
    Ok((number, wire))
}

#[inline(always)]
pub fn encode_len_header(out: &mut impl WireOut, number: u32, len: u64) {
    encode_tag(out, number, WIRE_LEN);
    encode_varint(out, len);
}

#[inline(always)]
pub fn encode_len_field(out: &mut impl WireOut, number: u32, payload: &[u8]) {
    encode_len_header(out, number, payload.len() as u64);
    out.extend_from_slice(payload);
}

/// Minimum bytes-field size eligible for zero-copy send (PK-11 `T_send`).
///
/// Below this a field is copied inline: a segment would cost an extra h2
/// DATA frame and bookkeeping while saving only a small `memcpy`. At or
/// above it, generated bytes-field encode offers the field's buffer to the
/// sink via [`WireOut::put_shared`].
pub const SHARED_SEND_THRESHOLD: usize = 32 * 1024;

/// Encode a bytes field, sharing its buffer with a segmented sink when free.
///
/// Writes the tag and length prefix, then: if the field holds at least
/// [`SHARED_SEND_THRESHOLD`] bytes obtainable without a copy, hands the
/// buffer to `out.put_shared` (a segmented sink retains it; every other
/// sink copies through the default). Otherwise copies inline as before.
/// Byte-identical output either way.
#[inline(always)]
pub fn encode_len_field_shared(
    out: &mut impl WireOut,
    number: u32,
    field: &crate::lazy::LazyBytes,
) {
    let len = field.len();
    encode_len_header(out, number, len as u64);
    if len >= SHARED_SEND_THRESHOLD && out.supports_shared() {
        if let Some(shared) = field.shared_bytes() {
            out.put_shared(&shared);
            return;
        }
    }
    out.extend_from_slice(field.as_bytes());
}

/// Cached child payload bytes retained by a shared sink.
#[doc(hidden)]
#[inline]
pub fn shared_len_wire(wire: &crate::lazy::Wire) -> usize {
    wire.shared_for_encode().map_or(0, Bytes::len)
}

/// Encode an eager Bytes-backed field, retaining large buffers on shared sinks.
#[doc(hidden)]
#[inline(always)]
pub fn encode_proto_bytes_field_shared(
    out: &mut impl WireOut,
    number: u32,
    field: &crate::ProtoBytes,
) {
    let len = field.as_bytes().len();
    encode_len_header(out, number, len as u64);
    if len >= SHARED_SEND_THRESHOLD && out.supports_shared() {
        out.put_shared(&field.as_shared());
    } else {
        out.extend_from_slice(field.as_bytes());
    }
}

/// Payload bytes emitted via `WireOut::put_shared` when encoding `field` onto a shared sink.
#[doc(hidden)]
#[inline(always)]
pub fn shared_len_lazy(field: &crate::lazy::LazyBytes) -> usize {
    let len = field.len();
    if len >= SHARED_SEND_THRESHOLD && field.has_shared_bytes() {
        len
    } else {
        0
    }
}

/// Payload bytes emitted via `WireOut::put_shared` when encoding `field` onto a shared sink.
#[doc(hidden)]
#[inline(always)]
pub fn shared_len_proto(field: &crate::ProtoBytes) -> usize {
    let len = field.as_bytes().len();
    if len >= SHARED_SEND_THRESHOLD { len } else { 0 }
}

pub fn encode_zigzag32(n: i32) -> u64 {
    ((n << 1) ^ (n >> 31)) as u32 as u64
}

pub fn encode_zigzag64(n: i64) -> u64 {
    ((n << 1) ^ (n >> 63)) as u64
}

pub const fn decode_zigzag32(n: u64) -> i32 {
    let n = n as u32;
    ((n >> 1) as i32) ^ -((n & 1) as i32)
}

pub const fn decode_zigzag64(n: u64) -> i64 {
    ((n >> 1) as i64) ^ -((n & 1) as i64)
}

pub fn skip_field(buf: &[u8], pos: &mut usize, wire: u32) -> Result<(), ParseError> {
    match wire {
        WIRE_VARINT => {
            decode_varint(buf, pos)?;
        }
        WIRE_I64 => {
            if *pos + 8 > buf.len() {
                return Err(ParseError::new("truncated fixed64"));
            }
            *pos += 8;
        }
        WIRE_I32 => {
            if *pos + 4 > buf.len() {
                return Err(ParseError::new("truncated fixed32"));
            }
            *pos += 4;
        }
        WIRE_LEN => {
            let len = decode_len(buf, pos)?;
            *pos += len;
        }
        WIRE_SGROUP => skip_group_with_depth(buf, pos, 0)?,
        WIRE_EGROUP => return Err(ParseError::new("unexpected end-group")),
        _ => return Err(ParseError::new("unknown wire type")),
    }
    Ok(())
}

/// Skip one field, counting unknown groups with its enclosing parse depth.
///
/// Root depth is zero. Each group consumes one level of [`crate::RECURSION_LIMIT`];
/// non-group fields retain [`skip_field`]'s behavior without a depth check.
/// Like `skip_field`, this helper has no expected outer field number and does
/// not validate matching end-group numbers.
pub fn skip_field_with_depth(
    buf: &[u8],
    pos: &mut usize,
    wire: u32,
    depth: u32,
) -> Result<(), ParseError> {
    if wire == WIRE_SGROUP {
        skip_group_with_depth(buf, pos, depth)
    } else {
        skip_field(buf, pos, wire)
    }
}

/// Skip a field with its decoded number and enclosing recursion depth.
///
/// Unlike [`skip_field_with_depth`], this validates that every end-group
/// number matches its corresponding start-group. Non-group fields retain
/// the existing skip behavior; unknown length-delimited bytes stay opaque.
pub fn skip_field_with_number_and_depth(
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    wire: u32,
    depth: u32,
) -> Result<(), ParseError> {
    if wire == WIRE_SGROUP {
        skip_group_with_number_and_depth(buf, pos, number, depth)
    } else {
        skip_field(buf, pos, wire)
    }
}

#[cold]
fn skip_group_with_number_and_depth(
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    depth: u32,
) -> Result<(), ParseError> {
    if depth >= crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    let group_depth = depth + 1;
    loop {
        let (inner_number, inner_wire) = decode_tag(buf, pos)?;
        if inner_wire == WIRE_EGROUP {
            if inner_number != number {
                return Err(ParseError::new("mismatched end-group"));
            }
            return Ok(());
        }
        skip_field_with_number_and_depth(buf, pos, inner_number, inner_wire, group_depth)?;
    }
}

#[cold]
fn skip_group_with_depth(buf: &[u8], pos: &mut usize, depth: u32) -> Result<(), ParseError> {
    if depth >= crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    let group_depth = depth + 1;
    loop {
        let (_, inner) = decode_tag(buf, pos)?;
        if inner == WIRE_EGROUP {
            return Ok(());
        }
        skip_field_with_depth(buf, pos, inner, group_depth)?;
    }
}

pub fn read_len_bytes<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8], ParseError> {
    let (start, end) = read_len_span(buf, pos)?;
    Ok(&buf[start..end])
}

/// Length-delimited prefix decoded and bounds-checked against the remaining
/// buffer. Lengths that exceed the remaining bytes — including varints that
/// would overflow `usize` arithmetic — are errors, never panics.
#[inline]
fn decode_len(buf: &[u8], pos: &mut usize) -> Result<usize, ParseError> {
    let raw = decode_varint(buf, pos)?;
    let Ok(len) = usize::try_from(raw) else {
        return Err(ParseError::new("length exceeds addressable memory"));
    };
    if len > buf.len().saturating_sub(*pos) {
        return Err(ParseError::new("truncated length-delimited"));
    }
    Ok(len)
}

/// Length-delimited payload as `start..end` indices into `buf` (after the length varint).
#[inline]
pub fn read_len_span(buf: &[u8], pos: &mut usize) -> Result<(usize, usize), ParseError> {
    let len = decode_len(buf, pos)?;
    let start = *pos;
    *pos += len;
    Ok((start, *pos))
}

pub fn read_fixed32(buf: &[u8], pos: &mut usize) -> Result<u32, ParseError> {
    if *pos + 4 > buf.len() {
        return Err(ParseError::new("truncated fixed32"));
    }
    let v = u32::from_le_bytes(buf[*pos..*pos + 4].try_into().unwrap());
    *pos += 4;
    Ok(v)
}

pub fn read_fixed64(buf: &[u8], pos: &mut usize) -> Result<u64, ParseError> {
    if *pos + 8 > buf.len() {
        return Err(ParseError::new("truncated fixed64"));
    }
    let v = u64::from_le_bytes(buf[*pos..*pos + 8].try_into().unwrap());
    *pos += 8;
    Ok(v)
}

pub fn capture_unknown(
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    wire: u32,
) -> Result<UnknownField, ParseError> {
    match wire {
        WIRE_VARINT => Ok(UnknownField::Varint {
            number,
            value: decode_varint(buf, pos)?,
        }),
        WIRE_I64 => Ok(UnknownField::Fixed64 {
            number,
            value: read_fixed64(buf, pos)?,
        }),
        WIRE_I32 => Ok(UnknownField::Fixed32 {
            number,
            value: read_fixed32(buf, pos)?,
        }),
        WIRE_LEN => Ok(UnknownField::LengthDelimited {
            number,
            value: read_len_bytes(buf, pos)?.to_vec(),
        }),
        WIRE_SGROUP => capture_group_with_depth(buf, pos, number, 0),
        _ => Err(ParseError::new("unknown wire type")),
    }
}

/// Capture an unknown field, counting groups with its enclosing parse depth.
///
/// Root depth is zero. Each group consumes one level of [`crate::RECURSION_LIMIT`];
/// excessive depth is rejected before group storage or an increment is created.
/// Non-group fields retain [`capture_unknown`]'s behavior without a depth check.
/// Matching end-group numbers continue to be checked.
pub fn capture_unknown_with_depth(
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    wire: u32,
    depth: u32,
) -> Result<UnknownField, ParseError> {
    if wire == WIRE_SGROUP {
        capture_group_with_depth(buf, pos, number, depth)
    } else {
        capture_unknown(buf, pos, number, wire)
    }
}

#[cold]
fn capture_group_with_depth(
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    depth: u32,
) -> Result<UnknownField, ParseError> {
    if depth >= crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    let group_depth = depth + 1;
    let mut fields = UnknownFields::default();
    loop {
        let (n, w) = decode_tag(buf, pos)?;
        if w == WIRE_EGROUP {
            if n != number {
                return Err(ParseError::new("mismatched end-group"));
            }
            return Ok(UnknownField::Group { number, fields });
        }
        fields
            .fields
            .push(capture_unknown_with_depth(buf, pos, n, w, group_depth)?);
    }
}

#[inline]
pub fn check_size(len: u64) -> Result<u32, crate::error::SerializeError> {
    #[cold]
    #[inline(never)]
    fn too_large() -> crate::error::SerializeError {
        crate::error::SerializeError::new("encoded message exceeds 2 GiB")
    }

    if len > MAX_MESSAGE_BYTES {
        return Err(too_large());
    }
    Ok(len as u32)
}

pub fn key_len_value_len(number: u32, payload_len: u64) -> u64 {
    tag_len(number, WIRE_LEN) + varint_len(payload_len) + payload_len
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimized fuzzer crash: the length varint exceeds the remaining
    /// buffer by far (`fuzz/corpus/wire/len_overflow_min.bin`).
    const LEN_OVERFLOW: &[u8] = &[0x0a, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];

    #[test]
    fn max_field_number_matches_spec_bound() {
        assert_eq!(MAX_FIELD_NUMBER, (1u32 << 29) - 1);
        let mut buf = Vec::new();
        encode_tag(&mut buf, MAX_FIELD_NUMBER, WIRE_VARINT);
        buf.push(0);
        let mut pos = 0;
        assert_eq!(
            decode_tag(&buf, &mut pos),
            Ok((MAX_FIELD_NUMBER, WIRE_VARINT))
        );
        let mut over = Vec::new();
        encode_varint(&mut over, u64::from(MAX_FIELD_NUMBER + 1) << 3);
        let mut pos = 0;
        assert!(decode_tag(&over, &mut pos).is_err());
    }

    #[test]
    fn non_minimal_tags_stop_at_the_terminator_and_keep_the_following_value() {
        for width in 2..=5 {
            let mut data = vec![0, 0x88];
            data.resize(width, 0x80);
            data.extend_from_slice(&[0, 7]);
            for end in 1..=width {
                let mut pos = 1;
                assert!(decode_tag(&data[..end], &mut pos).is_err());
                assert_eq!(pos, end);
            }
            let mut pos = 1;
            assert_eq!(decode_tag(&data, &mut pos), Ok((1, WIRE_VARINT)));
            assert_eq!(pos, 1 + width);
            assert_eq!(decode_varint(&data, &mut pos), Ok(7));
            assert_eq!(pos, data.len());
        }
    }

    #[test]
    fn tag_width_and_numeric_range_are_independent() {
        for tag in [
            &[0x80, 0][..],                     // field zero
            &[0x88, 0x80, 0x80, 0x80, 0x10],    // five bytes, exceeds u32
            &[0x88, 0x80, 0x80, 0x80, 0x80, 0], // six bytes for field one
        ] {
            let mut pos = 0;
            assert!(decode_tag(tag, &mut pos).is_err());
            assert_eq!(pos, tag.len());
        }
    }

    #[test]
    fn huge_length_span_is_error_not_panic() {
        let mut pos = 1usize;
        assert!(read_len_span(LEN_OVERFLOW, &mut pos).is_err());
    }

    #[test]
    fn huge_length_skip_is_error_not_panic() {
        let mut pos = 1usize;
        assert!(skip_field(LEN_OVERFLOW, &mut pos, WIRE_LEN).is_err());
    }

    #[test]
    fn max_u64_length_is_error_not_panic() {
        let mut buf = vec![0x0au8];
        buf.extend_from_slice(&[0xff; 9]);
        buf.push(0x01);
        let mut pos = 1usize;
        assert!(read_len_span(&buf, &mut pos).is_err());
        let mut pos = 1usize;
        assert!(skip_field(&buf, &mut pos, WIRE_LEN).is_err());
    }

    fn validate_varints_reference(buf: &[u8]) -> Result<(), ParseError> {
        let mut i = 0;
        while i < buf.len() {
            let mut cnt = 0u32;
            loop {
                if i >= buf.len() {
                    return Err(ParseError::new("truncated varint"));
                }
                let byte = buf[i];
                i += 1;
                cnt += 1;
                if byte < 0x80 {
                    if cnt == 10 && byte > 1 {
                        return Err(ParseError::new("varint overflow"));
                    }
                    break;
                }
                if cnt >= 10 {
                    return Err(ParseError::new("varint overflow"));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn short_varint_validation_matches_scalar_for_every_length_and_mask() {
        // The tenth byte can overflow. A 2 at that offset is also legal
        // when an earlier terminator started another value.
        for len in 0..=15 {
            let step = if cfg!(miri) && len > 9 { 257 } else { 1 };
            for mask in (0..(1_u16 << len)).step_by(step) {
                for terminator in [0, 1, 2, 0x7f] {
                    let mut bytes = [terminator; 15];
                    let input = &mut bytes[..len];
                    for (i, byte) in input.iter_mut().enumerate() {
                        if mask & (1 << i) != 0 {
                            *byte = 0xff;
                        }
                    }
                    assert_eq!(
                        validate_varints(input),
                        validate_varints_reference(input),
                        "mask {mask:#05x}, input {input:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn varint_validation_matches_scalar_for_every_continuation_mask() {
        // 1 is a legal tenth byte. 2 overflows at that position. Appending
        // either byte also exercises values that cross the chunk boundary.
        let step = if cfg!(miri) { 257 } else { 1 };
        for mask in (0..=u16::MAX).step_by(step) {
            for terminator in [1, 2] {
                let mut bytes = [terminator; 17];
                for (i, byte) in bytes[..16].iter_mut().enumerate() {
                    if mask & (1 << i) != 0 {
                        *byte = 0xff;
                    }
                }
                // Even a rejected field may have a valid prefix. After
                // one full window, the loop must leave any unfinished
                // value at its starting byte for the next step.
                if let Ok(end) = validate_bulk_16(&bytes[..16]) {
                    assert!((1..=16).contains(&end));
                    assert!(validate_varints_reference(&bytes[..end]).is_ok());
                }
                for input in [&bytes[..16], &bytes[..]] {
                    assert_eq!(
                        validate_varints(input),
                        validate_varints_reference(input),
                        "mask {mask:#06x}, input {input:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn varint_validation_checks_tenths_across_overlapping_windows() {
        // A two-byte value across byte 7 forces the mixed-width path.
        // Vary both the alignment of the long value and the available tail.
        let step = if cfg!(miri) { 23 } else { 1 };
        for start in (9..=184).step_by(step) {
            for tenth in [0, 1, 2, 127, 128, 255] {
                let mut bytes = [2; 211];
                bytes[7..9].copy_from_slice(&[0x80, 1]);
                bytes[start..start + 9].fill(0xff);
                bytes[start + 9] = tenth;
                for len in [
                    63,
                    64,
                    65,
                    118,
                    119,
                    120,
                    174,
                    start + 9,
                    start + 10,
                    bytes.len(),
                ] {
                    let input = &bytes[..len];
                    if let Ok(end) = validate_bulk_16(input) {
                        assert!(input.len() - end < 16);
                        assert!(validate_varints_reference(&input[..end]).is_ok());
                    }
                    assert_eq!(
                        validate_varints(input),
                        validate_varints_reference(input),
                        "start {start}, tenth {tenth}, length {len}"
                    );
                }
            }
        }
    }

    #[test]
    fn varint_validation_checks_the_tenth_byte_at_unaligned_boundaries() {
        // An overlong zero then u64::MAX. Leave exactly one full chunk
        // starting at the second varint so both take the bulk path.
        let mut bytes = [0; 26];
        bytes[..9].fill(0x80);
        bytes[10..19].fill(0xff);
        bytes[19] = 1;
        assert!(validate_varints(&bytes).is_ok());
        bytes[19] = 2;
        assert!(validate_varints(&bytes).is_err());
    }

    #[test]
    fn varint_validation_resumes_after_ten_byte_groups() {
        let mut bytes = [0xff; 30];
        bytes[9] = 1;
        bytes[19] = 0;
        // The last group has two values. Its final 2 is a valid
        // one-byte value, but cannot terminate a ten-byte value.
        bytes[28] = 0x7f;
        bytes[29] = 2;
        assert!(validate_varints(&bytes).is_ok());
        bytes[28] = 0xff;
        assert!(validate_varints(&bytes).is_err());
        assert!(validate_varints(&bytes[..29]).is_err());
    }

    #[test]
    fn validate_varints_matches_scalar_reference() {
        let cases: &[&[u8]] = &[
            b"",
            &[0],
            &[1, 2, 3, 4, 5, 6, 7, 8],
            &[1, 2, 3, 4, 5, 6, 7, 8, 9],
            &[0x80, 0x01],
            &[0xff, 0x01, 0x00, 0x7f],
            &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01],
            &[0x80],
            &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02],
            &[
                0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
            ],
        ];
        for case in cases {
            assert_eq!(
                validate_varints(case).is_ok(),
                validate_varints_reference(case).is_ok(),
                "case {case:?}"
            );
        }
        let mut many_single = Vec::new();
        for i in 0..255 {
            encode_varint(&mut many_single, i);
        }
        assert_eq!(
            validate_varints(&many_single).is_ok(),
            validate_varints_reference(&many_single).is_ok()
        );
    }

    /// Recording sink: counts `put_shared` vs inline writes.
    struct Recorder {
        bytes: Vec<u8>,
        shared_calls: u32,
        shared_bytes: usize,
    }

    impl WireOut for Recorder {
        fn put_u8(&mut self, b: u8) {
            self.bytes.push(b);
        }

        fn put_slice(&mut self, data: &[u8]) {
            self.bytes.extend_from_slice(data);
        }

        fn put_shared(&mut self, b: &Bytes) {
            self.shared_calls += 1;
            self.shared_bytes += b.len();
            self.bytes.extend_from_slice(b);
        }

        fn supports_shared(&self) -> bool {
            true
        }
    }

    #[test]
    fn put_shared_default_copies() {
        // The blanket `BufMut` impl keeps the default: shared == inline.
        let mut buf = Vec::new();
        let b = Bytes::from_static(b"hello");
        buf.put_shared(&b);
        assert_eq!(buf, b"hello");
    }

    #[test]
    fn shared_field_routes_by_threshold_and_backing() {
        use crate::lazy::LazyBytes;
        use crate::string::ProtoBytes;

        // Big owned field: shared, no inline copy of the payload.
        let big = LazyBytes::owned(ProtoBytes::from(vec![7u8; SHARED_SEND_THRESHOLD + 1]));
        let mut rec = Recorder {
            bytes: Vec::new(),
            shared_calls: 0,
            shared_bytes: 0,
        };
        encode_len_field_shared(&mut rec, 2, &big);
        assert_eq!(rec.shared_calls, 1);
        assert_eq!(rec.shared_bytes, SHARED_SEND_THRESHOLD + 1);
        let mut expect = Vec::new();
        encode_len_field(&mut expect, 2, &vec![7u8; SHARED_SEND_THRESHOLD + 1]);
        assert_eq!(rec.bytes, expect);

        // Small field: inline, never shared.
        let small = LazyBytes::owned(ProtoBytes::from(vec![7u8; 16]));
        let mut rec = Recorder {
            bytes: Vec::new(),
            shared_calls: 0,
            shared_bytes: 0,
        };
        encode_len_field_shared(&mut rec, 2, &small);
        assert_eq!(rec.shared_calls, 0);
        let mut expect = Vec::new();
        encode_len_field(&mut expect, 2, &[7u8; 16]);
        assert_eq!(rec.bytes, expect);

        // Big privately-parsed field: sharing would copy anyway, so inline.
        let mut slot = None;
        let wire_data = vec![9u8; SHARED_SEND_THRESHOLD + 8];
        let private = LazyBytes::from_parse_span(&mut slot, &wire_data, 0, wire_data.len());
        assert!(private.shared_bytes().is_none());
        let mut rec = Recorder {
            bytes: Vec::new(),
            shared_calls: 0,
            shared_bytes: 0,
        };
        encode_len_field_shared(&mut rec, 2, &private);
        assert_eq!(rec.shared_calls, 0);
        let mut expect = Vec::new();
        encode_len_field(&mut expect, 2, &wire_data);
        assert_eq!(rec.bytes, expect);

        // Big shared-parse field: shared.
        let frame = Bytes::from(vec![3u8; SHARED_SEND_THRESHOLD + 8]);
        let mut slot = Some(crate::lazy::Wire::from_bytes(frame.clone()));
        let shared = LazyBytes::from_parse_span(&mut slot, &frame, 0, SHARED_SEND_THRESHOLD + 8);
        assert!(shared.shared_bytes().is_some());
        let mut rec = Recorder {
            bytes: Vec::new(),
            shared_calls: 0,
            shared_bytes: 0,
        };
        encode_len_field_shared(&mut rec, 2, &shared);
        assert_eq!(rec.shared_calls, 1);
    }

    #[test]
    fn cached_child_wire_only_shares_large_nonsparse_windows() {
        use crate::lazy::Wire;

        let n = SHARED_SEND_THRESHOLD;
        let input = Bytes::from(vec![42; 4 * n + 1]);
        let root = Wire::from_bytes(input.slice(..4 * n));
        let oversized_root = Wire::from_bytes(input.clone());
        let shared = root.window(1, n + 1);
        let small = root.window(1, n);
        let sparse = oversized_root.window(1, n + 1);
        let private = Wire::from_slice(shared.as_slice());

        assert_eq!(
            shared.shared_for_encode().map(|bytes| bytes.as_ptr()),
            Some(shared.as_slice().as_ptr()),
        );
        for (wire, retained) in [(&shared, n), (&small, 0), (&sparse, 0), (&private, 0)] {
            let mut sink = Recorder {
                bytes: Vec::new(),
                shared_calls: 0,
                shared_bytes: 0,
            };
            let child = crate::lazy::LazyMsg::<()>::from_wire(wire.clone());
            let shared = child.put_shared_cached_payload(&mut sink);
            assert_eq!(shared, retained != 0);
            assert_eq!(shared_len_wire(wire), retained);
            assert_eq!(sink.shared_bytes, retained);

            if shared {
                assert_eq!(sink.bytes, wire.as_slice());
            } else {
                assert!(sink.bytes.is_empty());
            }
        }
    }

    // --- PK-04 SIMD varint differential tests ---

    /// Scalar reference for `cont_mask16` (the fallback-target algorithm).
    fn scalar_cont_mask16(chunk: &[u8; 16]) -> u16 {
        let mut mask = 0u16;
        for (i, b) in chunk.iter().enumerate() {
            if *b >= 0x80 {
                mask |= 1 << i;
            }
        }
        mask
    }

    #[test]
    fn simd_cont_mask_matches_scalar() {
        assert_eq!(cont_mask16(&[0u8; 16]), 0);
        assert_eq!(cont_mask16(&[0xffu8; 16]), 0xffff);
        assert_eq!(
            cont_mask16(&[0x80, 0, 0x81, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]),
            0x0005
        );
        let mut pairs = [0u8; 16];
        for i in 0..8 {
            pairs[2 * i] = 0x80 | i as u8;
            pairs[2 * i + 1] = i as u8;
        }
        assert_eq!(cont_mask16(&pairs), VARINT_PAIRS_MASK16);
        // Deterministic sweep against the scalar loop (short under Miri:
        // each intrinsic step is interpreted).
        let mut rng = CampaignRng(0x9e37_79b9_7f4a_7c15);
        let iters = if cfg!(miri) { 500 } else { 200_000 };
        for _ in 0..iters {
            let mut chunk = [0u8; 16];
            for b in chunk.iter_mut() {
                *b = rng.next_byte();
            }
            assert_eq!(cont_mask16(&chunk), scalar_cont_mask16(&chunk));
        }
    }

    /// Independent scalar varint reference (never calls crate decoders).
    fn ref_decode_varint(buf: &[u8], pos: &mut usize) -> Result<u64, &'static str> {
        let mut result = 0u64;
        let mut shift = 0;
        for i in 0..10 {
            if *pos >= buf.len() {
                return Err("truncated");
            }
            let byte = buf[*pos];
            *pos += 1;
            if i == 9 && byte > 1 {
                return Err("overflow");
            }
            result |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(result);
            }
            shift += 7;
        }
        Err("overflow")
    }

    #[test]
    fn varint_matches_reference_at_nonzero_offsets() {
        fn check(buf: &[u8], start: usize) {
            let mut actual_pos = start;
            let mut expected_pos = start;
            let actual = decode_varint(buf, &mut actual_pos).map_err(|_| ());
            let expected = ref_decode_varint(buf, &mut expected_pos).map_err(|_| ());
            assert_eq!(actual, expected, "buffer {buf:?}, start {start}");
            assert_eq!(actual_pos, expected_pos, "buffer {buf:?}, start {start}");
        }

        // Every first/second-byte combination exercises the inline shell,
        // including overlong values and truncated continuation bytes.
        for start in 0..=4 {
            let mut buf = vec![0x55; start + 2];
            check(&buf[..start], start);
            for first in 0..=u8::MAX {
                buf[start] = first;
                check(&buf[..start + 1], start);
                for second in 0..=u8::MAX {
                    buf[start + 1] = second;
                    check(&buf, start);
                }
            }
        }

        // Check every truncation and terminal tenth byte, with a suffix to
        // verify that the decoder consumes exactly one value on both paths.
        for start in 0..=4 {
            for len in 0..=10 {
                for last in 0..=u8::MAX {
                    let mut buf = vec![0x55; start];
                    buf.extend(core::iter::repeat_n(0x80, len));
                    if len > 0 {
                        buf[start + len - 1] = last;
                    }
                    check(&buf, start);
                    buf.extend_from_slice(&[0x01, 0x80, 0x00]);
                    check(&buf, start);
                }
            }
        }

        // The public function's pre-existing out-of-range cursor behavior is
        // a bounds panic, and the cursor must not be modified before it.
        let mut pos = 2;
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = decode_varint(&[0], &mut pos);
            }))
            .is_err()
        );
        assert_eq!(pos, 2);
    }

    fn ref_decode_tag(buf: &[u8], pos: &mut usize) -> Result<(u32, u32), &'static str> {
        let start = *pos;
        let tag = ref_decode_varint(buf, pos)?;
        if *pos - start > (u32::BITS as usize).div_ceil(7) {
            return Err("overlong tag");
        }
        if tag > u64::from(u32::MAX) {
            return Err("tag overflow");
        }
        let wire = (tag & 7) as u32;
        let number = (tag >> 3) as u32;
        if number == 0 || number > MAX_FIELD_NUMBER {
            return Err("illegal field number");
        }
        Ok((number, wire))
    }

    /// Reference packed-payload decode: values so far plus final status.
    fn ref_decode_all(buf: &[u8]) -> (Vec<u64>, Result<(), &'static str>) {
        let mut pos = 0;
        let mut out = Vec::new();
        while pos < buf.len() {
            match ref_decode_varint(buf, &mut pos) {
                Ok(v) => out.push(v),
                Err(e) => return (out, Err(e)),
            }
        }
        (out, Ok(()))
    }

    fn ref_zigzag32(n: u64) -> i32 {
        let n = n as u32;
        ((n >> 1) as i32) ^ -((n & 1) as i32)
    }

    fn ref_zigzag64(n: u64) -> i64 {
        ((n >> 1) as i64) ^ -((n & 1) as i64)
    }

    fn check_codec<C, F>(data: &[u8], values: &[u64], ok: bool, conv: F)
    where
        C: crate::packed::PackedCodec,
        C::Elem: core::fmt::Debug,
        F: Fn(u64) -> C::Elem,
    {
        let mut out = Vec::new();
        let status = C::decode(data, &mut out);
        assert_eq!(
            status.is_ok(),
            ok,
            "{} status {data:?}",
            core::any::type_name::<C>()
        );
        let expect: Vec<C::Elem> = values.iter().map(|x| conv(*x)).collect();
        assert_eq!(
            out,
            expect,
            "{} values {data:?}",
            core::any::type_name::<C>()
        );
    }

    #[test]
    fn packed_u64_matches_scalar_for_every_continuation_mask() {
        use crate::packed::VarintU64;

        // Vary the payload groups so that shifting bits across a value
        // boundary changes the result. With a single terminator in byte
        // nine, the suffix completes the next value in exactly ten bytes.
        let step = if cfg!(miri) { 257 } else { 1 };
        let mut bytes = [0u8; 28];
        bytes[..9].copy_from_slice(&[0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 9]);
        bytes[25..].copy_from_slice(&[0xf1, 0xf2, 1]);
        for mask in (0..=u16::MAX).step_by(step) {
            for (i, byte) in bytes[9..25].iter_mut().enumerate() {
                let payload = 1 + 7 * i as u8;
                *byte = if mask & (1 << i) == 0 {
                    payload
                } else {
                    payload | 0x80
                };
            }
            // Start at the window or reach it after a nine-byte value.
            // Even on failure, the decoded prefix must match exactly.
            for input in [&bytes[9..25], &bytes[..25], &bytes[..]] {
                let (values, result) = ref_decode_all(input);
                check_codec::<VarintU64, _>(input, &values, result.is_ok(), |v| v);
            }
        }
    }

    /// Full differential check of one input: single varint/tag (status,
    /// position, value), packed validation (status), and every varint
    /// codec decode (status plus the full value vector, including the
    /// partial prefix when decoding fails partway).
    fn check_one_varint_input(data: &[u8]) {
        use crate::packed::{
            Bools, PackedCodec, VarintI32, VarintI64, VarintU32, VarintU64, ZigZag32, ZigZag64,
        };

        let mut fast_pos = 0;
        let mut ref_pos = 0;
        let fast = decode_varint(data, &mut fast_pos).map_err(|_| ());
        let reference = ref_decode_varint(data, &mut ref_pos).map_err(|_| ());
        assert_eq!(
            fast.is_ok(),
            reference.is_ok(),
            "decode_varint status {data:?}"
        );
        assert_eq!(fast_pos, ref_pos, "decode_varint position {data:?}");
        if let (Ok(fast), Ok(reference)) = (fast, reference) {
            assert_eq!(fast, reference, "decode_varint value {data:?}");
        }

        let mut fast_pos = 0;
        let mut ref_pos = 0;
        let fast = decode_tag(data, &mut fast_pos).map_err(|_| ());
        let reference = ref_decode_tag(data, &mut ref_pos).map_err(|_| ());
        assert_eq!(
            fast.is_ok(),
            reference.is_ok(),
            "decode_tag status {data:?}"
        );
        assert_eq!(fast_pos, ref_pos, "decode_tag position {data:?}");
        if let (Ok(fast), Ok(reference)) = (fast, reference) {
            assert_eq!(fast, reference, "decode_tag value {data:?}");
        }

        let (values, status) = ref_decode_all(data);
        let ok = status.is_ok();
        assert_eq!(
            validate_varints(data).is_ok(),
            ok,
            "validate_varints {data:?}"
        );
        assert_eq!(
            <VarintU64 as PackedCodec>::validate(data).is_ok(),
            ok,
            "packed validate {data:?}"
        );

        check_codec::<VarintU64, _>(data, &values, ok, |v| v);
        check_codec::<VarintU32, _>(data, &values, ok, |v| v as u32);
        check_codec::<VarintI32, _>(data, &values, ok, |v| v as i32);
        check_codec::<VarintI64, _>(data, &values, ok, |v| v as i64);
        check_codec::<ZigZag32, _>(data, &values, ok, ref_zigzag32);
        check_codec::<ZigZag64, _>(data, &values, ok, ref_zigzag64);
        check_codec::<Bools, _>(data, &values, ok, |v| v != 0);
    }

    #[test]
    fn packed_uniform_groups_stop_before_the_next_value() {
        for width in [3, 4, 5, 8] {
            let high_bit = 1u64 << (7 * (width - 1));
            let mut bytes = Vec::new();
            for value in 0..37 {
                encode_varint(&mut bytes, high_bit | value);
                let end = bytes.len();
                for suffix in [&[7][..], &[0x80, 1], &[0x80], &[0xff; 10]] {
                    bytes.extend_from_slice(suffix);
                    check_one_varint_input(&bytes);
                    bytes.truncate(end);
                }
            }
        }
    }

    #[test]
    fn packed_decode_handles_reservation_boundaries_and_existing_values() {
        use crate::packed::{PackedCodec, VarintU64};

        for size in [
            79, 80, 81, 159, 160, 161, 319, 320, 321, 639, 640, 641, 1279, 1280, 1281,
        ] {
            let mut bytes = vec![0; size];
            for group in bytes.chunks_exact_mut(10) {
                group[..9].fill(0xff);
                group[9] = 1;
            }
            check_one_varint_input(&bytes);
        }

        // An invalid run must not displace caller storage or prior values.
        let mut values = vec![42];
        let before = values.capacity();
        assert!(VarintU64::decode(&[0xff; 4096], &mut values).is_err());
        assert_eq!(values, [42]);
        assert_eq!(values.capacity(), before);
        values.clear();
        assert!(VarintU64::decode(&[0xff; 4096], &mut values).is_err());
        assert!(values.is_empty());
        assert_eq!(values.capacity(), before);

        // Later terminators in a malformed medium list do not justify
        // growing caller storage or accepting an overflowing first value.
        let mut invalid = [0; 160];
        invalid[..10].fill(0xff);
        check_one_varint_input(&invalid);
        values.push(42);
        assert!(VarintU64::decode(&invalid, &mut values).is_err());
        assert_eq!(values, [42]);
        assert_eq!(values.capacity(), before);
    }

    #[test]
    fn packed_decode_matches_scalar_at_every_width_and_alignment() {
        for offset in 0..16 {
            for width in 1..=10 {
                // Distinct groups expose transposed shifts. A zero terminator
                // can be non-minimal. A full group overflows only at byte ten.
                for last in [0, 1, 0x7f] {
                    let mut bytes = [7; 31];
                    for (group, byte) in bytes[offset..offset + width - 1].iter_mut().enumerate() {
                        *byte = 0x81 + group as u8;
                    }
                    bytes[offset + width - 1] = last;
                    check_one_varint_input(&bytes[..offset + 16]);
                    check_one_varint_input(&bytes[..offset + 15]);
                }
            }
        }
    }

    #[test]
    fn packed_decode_handles_adjacent_wide_values_and_cuts() {
        // Every following value starts with set payload bits. They must
        // never leak into the value that ends earlier in the same window.
        let mut bytes = Vec::new();
        for width in [9, 5, 8, 6, 7, 2, 10] {
            bytes.push(0xff);
            for group in 1..width - 1 {
                bytes.push(0x80 | (width * 7 + group));
            }
            bytes.push(if width == 10 { 1 } else { 0x7f });
        }
        for end in 0..=bytes.len() {
            check_one_varint_input(&bytes[..end]);
        }

        let start = bytes.len();
        bytes.extend_from_slice(&[0xff; 16]);
        for tenth in [2, 0x80, 0xff] {
            bytes[start + 9] = tenth;
            check_one_varint_input(&bytes[..start + 15]);
            check_one_varint_input(&bytes);
        }
    }

    #[test]
    fn packed_decode_preserves_values_when_leaving_a_wide_run() {
        // A seven-byte value followed by a nine-byte value fills
        // one window. Distinct payload bits straddle the half-way point.
        check_one_varint_input(&[
            0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 7, 0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e, 0x8f,
            16,
        ]);

        // The first two nines cannot share a window. The second and
        // third values can share one when the third is seven bytes.
        for third in [7, 9] {
            let mut bytes = [0xff; 27 + 16];
            bytes[8] = 3;
            bytes[17] = 5;
            let next = 18 + third;
            bytes[next - 1] = 7;
            // Hand the next value to the scalar tail or a full window.
            // A malformed tenth byte must leave exactly three values.
            for tenth in [0, 1, 2, 0x80, 0xff] {
                bytes[next + 9] = tenth;
                bytes[next + 10..].fill(1);
                check_one_varint_input(&bytes[..next + 15]);
                check_one_varint_input(&bytes[..next + 16]);
            }
        }
    }

    #[test]
    fn packed_decode_checks_both_terminators_in_each_window() {
        // A missing second terminator must not look like a zero byte
        // just after the window. The next byte can also be a tenth.
        for first in 5..=9 {
            for second in 1..=10 {
                for last in [0, 1, 0x7f, 0x80, 0xff] {
                    let mut data = [0xff; 32];
                    data[first - 1] = 0x53;
                    data[first] = 0xb6;
                    data[first + second - 1] = last;
                    data[first + second] = 0x21;
                    for end in [15, 16, 17, first + second, data.len()] {
                        check_one_varint_input(&data[..end]);
                    }
                }
            }
        }
    }

    #[test]
    fn packed_decode_preserves_the_prefix_at_every_tenth_byte() {
        // A two-byte value and an overlong zero leave a full 16-byte
        // window at offset 12.
        let mut bytes = [0; 28];
        bytes[..2].copy_from_slice(&[0x81, 2]);
        bytes[2..11].fill(0x80);
        bytes[12..21].copy_from_slice(&[0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89]);
        for last in 0..=u8::MAX {
            bytes[21] = last;
            // Check all seven codecs with the same value in the bulk
            // loop and in the scalar tail, including partial output on error.
            check_one_varint_input(&bytes);
            check_one_varint_input(&bytes[..27]);
        }
    }

    #[test]
    fn simd_chunk_edges_match_reference() {
        let singles = |n: usize| vec![0x7fu8; n];
        let pairs = |n: usize| {
            let mut v = Vec::new();
            for i in 0..n {
                v.push(0x80 | (i as u8 & 0x7f));
                v.push(i as u8 & 0x7f);
            }
            v
        };
        let overlong_pairs = |n: usize| {
            let mut v = Vec::new();
            for _ in 0..n {
                v.push(0x80);
                v.push(0x00);
            }
            v
        };
        let max10: &[u8] = &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        let over10: &[u8] = &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        let over11: &[u8] = &[
            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
        ];
        let trunc1: &[u8] = &[0x80];
        let trunc2: &[u8] = &[0x80, 0x80];

        let mut cases: Vec<Vec<u8>> = Vec::new();
        for n in [15usize, 16, 17, 31, 32, 33, 48, 64] {
            cases.push(singles(n));
        }
        cases.push(pairs(8));
        cases.push(pairs(16));
        cases.push(pairs(20));
        // Pair split across the 16-byte chunk boundary.
        let mut split = singles(15);
        split.extend_from_slice(&pairs(2));
        cases.push(split);
        let mut split2 = singles(7);
        split2.extend_from_slice(&pairs(6));
        cases.push(split2);
        cases.push(overlong_pairs(16));
        // Error tails after full SIMD chunks, plus an embedded error.
        for prefix in [singles(16), pairs(8), singles(32)] {
            for tail in [max10, over10, over11, trunc1, trunc2] {
                let mut v = prefix.clone();
                v.extend_from_slice(tail);
                cases.push(v);
            }
            let mut v = prefix.clone();
            v.extend_from_slice(over10);
            v.extend_from_slice(&singles(20));
            cases.push(v);
        }
        // Alternating single/double: every chunk mixed.
        let mut alt = Vec::new();
        for i in 0..20u8 {
            alt.push(i);
            alt.push(0x80 | i);
            alt.push(i);
        }
        cases.push(alt);
        // Packed-256-shaped payload: 128 singles then 128 doubles.
        let mut p256 = singles(128);
        p256.extend_from_slice(&pairs(128));
        cases.push(p256);

        for c in &cases {
            check_one_varint_input(c);
        }
        assert!(!cases.is_empty());
    }

    /// Deterministic xorshift64 (fixed seed: the campaign is reproducible).
    struct CampaignRng(u64);

    impl CampaignRng {
        fn next_u64(&mut self) -> u64 {
            let mut s = self.0;
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            self.0 = s;
            s
        }

        fn next_byte(&mut self) -> u8 {
            (self.next_u64() >> 11) as u8
        }

        fn next_below(&mut self, n: usize) -> usize {
            (self.next_u64() % n as u64) as usize
        }

        /// Lengths biased at SIMD chunk boundaries (15/16/17 + 16k).
        fn next_len(&mut self) -> usize {
            match self.next_below(8) {
                0..=3 => self.next_below(96),
                4 => 15 + 16 * self.next_below(4),
                5 => 16 + 16 * self.next_below(4),
                6 => 17 + 16 * self.next_below(4),
                _ => self.next_below(8),
            }
        }

        /// Fill `out` with one shape: uniform bytes, single-byte runs,
        /// 2-byte pair runs, concatenated canonical encodings (maybe
        /// truncated), or a structured edge fragment in random context.
        fn fill(&mut self, out: &mut Vec<u8>) {
            out.clear();
            let len = self.next_len();
            out.reserve(len);
            match self.next_below(5) {
                0 => {
                    for _ in 0..len {
                        out.push(self.next_byte());
                    }
                }
                1 => {
                    for _ in 0..len {
                        let b = self.next_byte();
                        out.push(if self.next_below(8) == 0 { b } else { b & 0x7f });
                    }
                }
                2 => {
                    let mut i = 0;
                    while i < len {
                        if self.next_below(8) == 0 || i + 1 >= len {
                            out.push(self.next_byte());
                            i += 1;
                        } else {
                            out.push(self.next_byte() | 0x80);
                            out.push(self.next_byte() & 0x7f);
                            i += 2;
                        }
                    }
                }
                3 => {
                    while out.len() < len {
                        let v = self.next_u64() >> self.next_below(64);
                        let mut tmp = Vec::new();
                        encode_varint(&mut tmp, v);
                        out.extend_from_slice(&tmp);
                    }
                    out.truncate(len);
                }
                _ => {
                    const FRAGS: &[&[u8]] = &[
                        &[0x80, 0x00],
                        &[0xff, 0xff, 0xff, 0xff, 0x0f],
                        &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01],
                        &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02],
                        &[0x80],
                        &[
                            0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
                        ],
                        &[
                            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01,
                        ],
                    ];
                    let frag = FRAGS[self.next_below(FRAGS.len())];
                    let at = if len == 0 {
                        0
                    } else {
                        self.next_below(len + 1)
                    };
                    for _ in 0..at.min(len) {
                        out.push(self.next_byte());
                    }
                    for b in frag.iter().take(len.saturating_sub(out.len())) {
                        out.push(*b);
                    }
                    while out.len() < len {
                        out.push(self.next_byte());
                    }
                }
            }
        }
    }

    #[test]
    fn mixed_widths_preserve_payload_bits_at_every_position() {
        for start in 0..16 {
            for width in 1..=10 {
                // Alternate all-set and empty groups. The selected value can
                // cross either the eighth byte or the end of the window.
                let mut bytes = Vec::new();
                for i in 0..start {
                    bytes.push(if i % 3 == 2 || i + 1 == start {
                        0
                    } else {
                        0x80
                    });
                }
                bytes.extend(core::iter::repeat_n(0xff, width - 1));
                bytes.push(if width == 10 { 1 } else { 0x7f });
                bytes.extend([0x80, 0x80, 0, 0xff, 0x7f].repeat(4));
                check_one_varint_input(&bytes);
                if width == 10 {
                    bytes[start + 9] = 2;
                    check_one_varint_input(&bytes);
                }
            }
        }
    }

    #[test]
    fn mixed_varints_stop_at_invalid_values_and_keep_long_single_byte_runs() {
        let mut bytes = [0u8; 18];
        bytes[..2].copy_from_slice(&[0x80, 1]);
        let mut values = vec![42];
        // Leave all 16 singletons for the bulk append instead of growing
        // the output one item at a time and leaving a scalar tail.
        assert_eq!(
            bulk_decode_varints(&bytes, 0, &mut values, |v| v).unwrap(),
            bytes.len()
        );
        assert_eq!(&values[..2], &[42, 128]);
        assert_eq!(&values[2..], &[0; 16]);

        use crate::packed::{PackedCodec, VarintU64};
        let mut malformed = vec![0x80, 1];
        malformed.extend([0; 13]);
        malformed.extend([0x80; 9]);
        malformed.push(2);
        let mut prefix = vec![42];
        assert!(VarintU64::decode(&malformed, &mut prefix).is_err());
        assert_eq!(prefix, values[..15]);
    }

    #[test]
    #[cfg(not(miri))]
    fn mixed_varint_windows_match_the_reference_for_every_short_width_mask() {
        for mask in 0..=u16::MAX {
            if mask & (mask >> 1) != 0 {
                continue;
            }
            let mut bytes = [0u8; 18];
            for (i, byte) in bytes[1..17].iter_mut().enumerate() {
                *byte = ((i * 31) as u8 & 127) | (((mask >> i) as u8 & 1) << 7);
            }
            // Try an unterminated final value and its completed form.
            check_one_varint_input(&bytes[1..17]);
            bytes[17] = 127;
            check_one_varint_input(&bytes[1..]);
        }
    }

    /// Bounded deterministic differential campaign: every input runs the
    /// full [`check_one_varint_input`]. `PBRS_VARINT_BULK_N` sets the PRNG
    /// input count (default 20k, fast for `cargo test`); large campaigns
    /// add the exhaustive 3-byte sweep. Prints the exact input count; a
    /// pass means zero divergence over all of them.
    #[test]
    fn bulk_varint_differential_campaign() {
        let prng_n: u64 = std::env::var("PBRS_VARINT_BULK_N")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(20_000);
        // Short under Miri: the interpreter runs every intrinsic step.
        let (depth, prng_n) = if cfg!(miri) {
            (1, prng_n.min(200))
        } else {
            (2, prng_n)
        };
        let mut count = 0u64;
        let mut check = |data: &[u8]| {
            check_one_varint_input(data);
            count += 1;
        };
        check(b"");
        for a in 0..=255u16 {
            check(&[a as u8]);
            if depth >= 2 {
                for b in 0..=255u16 {
                    check(&[a as u8, b as u8]);
                }
            }
        }
        if !cfg!(miri) && prng_n >= 1_000_000 {
            for a in 0..=255u16 {
                for b in 0..=255u16 {
                    for c in 0..=255u16 {
                        check(&[a as u8, b as u8, c as u8]);
                    }
                }
            }
        }
        let mut rng = CampaignRng(0x243f_6a88_85a3_08d3);
        let mut buf = Vec::new();
        for _ in 0..prng_n {
            rng.fill(&mut buf);
            check(&buf);
        }
        println!("bulk varint differential: {count} inputs, no divergence");
    }
}

#[cfg(all(test, feature = "conformance"))]
mod unknown_group_structure_tests {
    use super::*;
    use crate::gencode::{TestAllTypesProto2, TestAllTypesProto3};
    use crate::{Parse, Serialize};

    fn tags(items: &[(u32, u32)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for &(number, wire) in items {
            encode_tag(&mut bytes, number, wire);
        }
        bytes
    }

    fn malformed_groups() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            (
                "mismatched outer",
                tags(&[(10001, WIRE_SGROUP), (10002, WIRE_EGROUP)]),
            ),
            (
                "mismatched inner",
                tags(&[
                    (10001, WIRE_SGROUP),
                    (10002, WIRE_SGROUP),
                    (10003, WIRE_EGROUP),
                    (10001, WIRE_EGROUP),
                ]),
            ),
            (
                "crossed groups",
                tags(&[
                    (10001, WIRE_SGROUP),
                    (10002, WIRE_SGROUP),
                    (10001, WIRE_EGROUP),
                    (10002, WIRE_EGROUP),
                ]),
            ),
            ("unmatched start", tags(&[(10001, WIRE_SGROUP)])),
            ("unmatched end", tags(&[(10001, WIRE_EGROUP)])),
            (
                "unclosed outer",
                tags(&[
                    (10001, WIRE_SGROUP),
                    (10002, WIRE_SGROUP),
                    (10002, WIRE_EGROUP),
                ]),
            ),
            (
                "extra end",
                tags(&[
                    (10001, WIRE_SGROUP),
                    (10001, WIRE_EGROUP),
                    (10002, WIRE_EGROUP),
                ]),
            ),
        ]
    }

    fn wrap(field: u32, payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        encode_len_field(&mut bytes, field, payload);
        bytes
    }

    fn validates(bytes: &[u8]) -> bool {
        let mut pos = 0;
        let result =
            TestAllTypesProto3::validate_inner(&crate::rt::Wire::from_slice(bytes), &mut pos, 0);
        if result.is_ok() {
            assert_eq!(pos, bytes.len());
        }
        result.is_ok()
    }

    #[test]
    fn empty_generated_messages_match_default_and_parse() {
        let proto3 = TestAllTypesProto3::default();
        assert_eq!(proto3, TestAllTypesProto3::parse(b"").unwrap());
        assert!(proto3.serialize().unwrap().is_empty());
        let proto2 = TestAllTypesProto2::default();
        assert_eq!(proto2, TestAllTypesProto2::parse(b"").unwrap());
        assert!(proto2.serialize().unwrap().is_empty());
    }

    #[test]
    fn valid_unknown_groups_roundtrip_direct_lazy_and_validator() {
        for group in [
            tags(&[(10001, WIRE_SGROUP), (10001, WIRE_EGROUP)]),
            tags(&[
                (10001, WIRE_SGROUP),
                (10002, WIRE_SGROUP),
                (10002, WIRE_EGROUP),
                (10001, WIRE_EGROUP),
            ]),
            tags(&[
                (MAX_FIELD_NUMBER, WIRE_SGROUP),
                (MAX_FIELD_NUMBER, WIRE_EGROUP),
            ]),
        ] {
            for bytes in [group.clone(), wrap(27, &group)] {
                assert!(validates(&bytes));
                let parsed = TestAllTypesProto3::parse(&bytes).unwrap();
                assert_eq!(parsed.serialize().unwrap(), bytes);
                if parsed.has_recursive_message() {
                    assert_eq!(parsed.recursive_message().serialize().unwrap(), group);
                    assert_eq!(parsed.serialize().unwrap(), bytes);
                }
            }
        }
    }

    #[test]
    fn malformed_unknown_groups_reject_direct_parse() {
        for (case, bytes) in malformed_groups() {
            assert!(TestAllTypesProto3::parse(&bytes).is_err(), "{case}");
        }
    }

    #[test]
    fn malformed_unknown_groups_reject_lazy_parse() {
        for (case, bytes) in malformed_groups() {
            assert!(
                TestAllTypesProto3::parse(&wrap(27, &bytes)).is_err(),
                "{case}"
            );
        }
    }

    #[test]
    fn malformed_unknown_groups_reject_validator() {
        for (case, bytes) in malformed_groups() {
            assert!(!validates(&bytes), "{case}");
        }
    }

    #[test]
    fn wrong_wire_known_field_group_rejects_mismatched_end() {
        let bytes = tags(&[(1, WIRE_SGROUP), (2, WIRE_EGROUP)]);
        assert!(TestAllTypesProto3::parse(&bytes).is_err());
        assert!(!validates(&bytes));
        assert!(TestAllTypesProto3::parse(&wrap(27, &bytes)).is_err());
    }

    #[test]
    fn malformed_unknown_map_entry_groups_reject_direct_and_lazy() {
        for field in [56, 71] {
            for (case, group) in malformed_groups() {
                // Correctly framed entry: omitted key/value are permitted;
                // only the unknown group's structure is malformed.
                let bytes = wrap(field, &group);
                assert!(
                    TestAllTypesProto3::parse(&bytes).is_err(),
                    "direct map {field}: {case}"
                );
                assert!(!validates(&bytes), "map validator {field}: {case}");
                assert!(
                    TestAllTypesProto3::parse(&wrap(27, &bytes)).is_err(),
                    "lazy map {field}: {case}"
                );
            }
        }
    }

    #[test]
    fn malformed_unknown_message_set_groups_reject_both_item_forms() {
        for delimited in [false, true] {
            for (case, group) in malformed_groups() {
                let item = if delimited {
                    wrap(1, &group)
                } else {
                    let mut item = tags(&[(1, WIRE_SGROUP)]);
                    item.extend_from_slice(&group);
                    encode_tag(&mut item, 1, WIRE_EGROUP);
                    item
                };
                assert!(
                    TestAllTypesProto2::parse(&wrap(500, &item)).is_err(),
                    "MessageSet {delimited}: {case}"
                );
            }
        }
    }

    #[test]
    fn unknown_groups_keep_total_recursion_budget() {
        let group_chain = |count| {
            let mut bytes = Vec::new();
            for _ in 0..count {
                encode_tag(&mut bytes, 10001, WIRE_SGROUP);
            }
            for _ in 0..count {
                encode_tag(&mut bytes, 10001, WIRE_EGROUP);
            }
            bytes
        };
        for (known, groups, accepted) in [
            (0, 100, true),
            (0, 101, false),
            (1, 99, true),
            (1, 100, false),
        ] {
            let body = group_chain(groups);
            let bytes = if known == 0 { body } else { wrap(27, &body) };
            assert_eq!(TestAllTypesProto3::parse(&bytes).is_ok(), accepted);
            assert_eq!(validates(&bytes), accepted);
        }
    }

    #[test]
    fn unknown_length_delimited_payloads_remain_opaque() {
        for (_, payload) in malformed_groups() {
            for bytes in [wrap(10001, &payload), wrap(27, &wrap(10001, &payload))] {
                assert!(validates(&bytes));
                assert_eq!(
                    TestAllTypesProto3::parse(&bytes)
                        .unwrap()
                        .serialize()
                        .unwrap(),
                    bytes
                );
            }
        }
    }
}
