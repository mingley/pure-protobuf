//! Numbers and text.
//!
//! # Safety
//!
//! `q` has 16 readable bytes for a varint and 32 for text of up to that length.
use std::ptr::null;

#[inline(always)]
pub unsafe fn load16(p: *const u8) -> u16 {
    // SAFETY: by the contract.
    u16::from_le(unsafe { p.cast::<u16>().read_unaligned() })
}
#[inline(always)]
pub unsafe fn load32(p: *const u8) -> u32 {
    // SAFETY: by the contract.
    u32::from_le(unsafe { p.cast::<u32>().read_unaligned() })
}
#[inline(always)]
pub unsafe fn load64(p: *const u8) -> u64 {
    // SAFETY: by the contract.
    u64::from_le(unsafe { p.cast::<u64>().read_unaligned() })
}

/// What the engine is compiled for.
pub trait Cpu {
    /// Whether `gather` is one fast instruction.
    const FAST: bool;
    /// Packs the bits of each byte that are in `low`, which is [`LOWS`].
    fn gather(x: u64, low: u64) -> u64;
}
pub struct Base;
impl Cpu for Base {
    const FAST: bool = false;
    #[inline(always)]
    fn gather(x: u64, _: u64) -> u64 {
        let x = (x & 0x007f_007f_007f_007f) | (x & 0x7f00_7f00_7f00_7f00) >> 1;
        let x = (x & 0x0000_3fff_0000_3fff) | (x & 0x3fff_0000_3fff_0000) >> 2;
        (x & 0x0fff_ffff) | (x & 0x0fff_ffff_0000_0000) >> 4
    }
}
/// x86-64 with BMI2 and AVX2.
#[cfg(all(target_arch = "x86_64", pbrs_tail_calls))]
pub struct V3;
#[cfg(all(target_arch = "x86_64", pbrs_tail_calls))]
impl Cpu for V3 {
    const FAST: bool = true;
    #[inline(always)]
    fn gather(x: u64, low: u64) -> u64 {
        // SAFETY: this type is only used in functions that enable BMI2.
        unsafe { core::arch::x86_64::_pext_u64(x, low) }
    }
}

pub const TOPS: u64 = 0x8080_8080_8080_8080;
pub const LOWS: u64 = !TOPS;
/// The value of a varint of up to eight bytes and the distance of its last byte,
/// or None. `tops` and `lows` are the constants. A handler takes them from memory,
/// where they need no register and no instruction.
#[inline(always)]
pub unsafe fn varint8<C: Cpu>(q: *const u8, tops: u64, lows: u64) -> Option<(u64, usize)> {
    // SAFETY: by the contract.
    let w = unsafe { load64(q) };
    let ends = !w & tops;
    if ends == 0 {
        return None;
    }
    let value = C::gather(w & (ends ^ (ends - 1)), lows);
    Some((value, ends.trailing_zeros() as usize / 8))
}
/// The value and the position after it, or null. As in upb, bits past the 64th
/// are dropped.
#[inline(always)]
pub unsafe fn varint<C: Cpu>(q: *const u8) -> (u64, *const u8) {
    // SAFETY: by the contract.
    unsafe {
        let a = *q;
        if a < 128 {
            return (a as u64, q.add(1));
        }
        let b = *q.add(1);
        if b < 128 {
            return ((a & 127) as u64 | (b as u64) << 7, q.add(2));
        }
        varint_long::<C>(q)
    }
}
#[inline(always)]
pub unsafe fn varint_long<C: Cpu>(q: *const u8) -> (u64, *const u8) {
    // SAFETY: by the contract.
    unsafe {
        if let Some((v, last)) = varint8::<C>(q, TOPS, LOWS) {
            return (v, q.add(last + 1));
        }
        let v = C::gather(load64(q), LOWS);
        let last = load16(q.add(8));
        let v = v | (last as u64 & 127) << 56;
        if last & 0x80 == 0 {
            return (v, q.add(9));
        }
        if last >> 15 != 0 {
            return (0, null());
        }
        (v | (last as u64 >> 8) << 63, q.add(10))
    }
}
/// A length and the position after it, or null when it is over `MAX_LEN`.
#[inline(always)]
pub unsafe fn length(q: *const u8) -> (usize, *const u8) {
    // SAFETY: by the contract.
    unsafe {
        let b = *q;
        if b < 128 {
            return (b as usize, q.add(1));
        }
        length_long(q)
    }
}
#[inline(never)]
unsafe fn length_long(q: *const u8) -> (usize, *const u8) {
    // SAFETY: by the contract.
    let (v, r) = unsafe { varint::<Base>(q) };
    // Like tags, lengths take at most five bytes.
    if v > super::MAX_LEN as u64 || r.addr().wrapping_sub(q.addr()) > 5 {
        (0, null())
    } else {
        (v as usize, r)
    }
}

/// Whether text is ASCII and at most 32 bytes long: the common string. All
/// other strings take [`is_text`].
#[inline(always)]
pub unsafe fn is_short_ascii(q: *const u8, len: usize) -> bool {
    // SAFETY: by the contract, 32 bytes are readable.
    #[cfg(all(target_arch = "x86_64", not(miri)))]
    unsafe {
        use core::arch::x86_64::{_mm_loadu_si128, _mm_movemask_epi8};
        if len > 32 {
            return false;
        }
        // No branch on the length: 5 and 25 bytes look the same to the CPU.
        let a = _mm_movemask_epi8(_mm_loadu_si128(q.cast())) as u32;
        let b = _mm_movemask_epi8(_mm_loadu_si128(q.add(16).cast())) as u32;
        (a | b << 16) as u64 & ((1u64 << len) - 1) == 0
    }
    // SAFETY: as above.
    #[cfg(not(all(target_arch = "x86_64", not(miri))))]
    unsafe {
        if len < 8 {
            return load64(q) & TOPS & ((1 << (8 * len)) - 1) == 0;
        }
        len <= 16 && (load64(q) | load64(q.add(len - 8))) & TOPS == 0
    }
}
/// Whether `len` bytes are UTF-8.
#[inline(never)]
pub unsafe fn is_text(q: *const u8, len: usize) -> bool {
    // SAFETY: by the contract.
    let text = unsafe { std::slice::from_raw_parts(q, len) };
    if len < 64 && text.is_ascii() {
        return true;
    }
    simdutf8::basic::from_utf8(text).is_ok()
}
