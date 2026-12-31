//! Bounds-checked cursor over one contiguous input.
//!
//! Every read either succeeds inside the input or returns `None`. A `None`
//! abandons the whole decode: the caller then runs prost on the same input,
//! so this module never has to describe an error.

use bytes::{Buf, Bytes};
use std::marker::PhantomData;
use std::ptr::NonNull;

/// A position in the input together with the end of the enclosing message.
///
/// Invariant: `p <= end`, and both point into (or one past) one allocation
/// that is initialized and readable for `'a`.
#[derive(Clone, Copy, Debug)]
pub struct Cur<'a> {
    p: NonNull<u8>,
    end: *const u8,
    input: PhantomData<&'a [u8]>,
}

/// Drop the continuation bits of eight varint bytes and pack the rest.
#[cfg_attr(not(debug_assertions), inline(always))]
const fn compact(x: u64) -> u64 {
    let x = (x & 0x007f_007f_007f_007f) | ((x & 0x7f00_7f00_7f00_7f00) >> 1);
    let x = (x & 0x0000_3fff_0000_3fff) | ((x & 0x3fff_0000_3fff_0000) >> 2);
    (x & 0x0000_0000_0fff_ffff) | ((x & 0x0fff_ffff_0000_0000) >> 4)
}

pub(super) const CONTINUATION: u64 = 0x8080_8080_8080_8080;

impl<'a> Cur<'a> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn new(input: &'a [u8]) -> Self {
        let range = input.as_ptr_range();
        // SAFETY: a slice pointer is never null.
        let p = unsafe { NonNull::new_unchecked(range.start.cast_mut()) };
        Self {
            p,
            end: range.end,
            input: PhantomData,
        }
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn remaining(self) -> usize {
        // The invariant `p <= end` makes this exact.
        self.end as usize - self.p.as_ptr() as usize
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn as_slice(self) -> &'a [u8] {
        // SAFETY: the invariant covers exactly these bytes for `'a`.
        unsafe { std::slice::from_raw_parts(self.p.as_ptr(), self.remaining()) }
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    fn at_end(self) -> bool {
        self.p.as_ptr().cast_const() == self.end
    }

    /// # Safety
    /// `n` must not exceed [`Self::remaining`].
    #[cfg_attr(not(debug_assertions), inline(always))]
    unsafe fn skip(self, n: usize) -> Self {
        Self {
            // SAFETY: the caller keeps the result at or before `end`.
            p: unsafe { self.p.add(n) },
            ..self
        }
    }

    /// Split `n` bytes off the front.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn split(self, n: usize) -> Option<(Self, Self)> {
        if n > self.remaining() {
            return None;
        }
        // SAFETY: `n` is within the remaining input.
        let rest = unsafe { self.skip(n) };
        let front = Self {
            end: rest.p.as_ptr(),
            ..self
        };
        Some((front, rest))
    }

    /// Read a little-endian fixed-width value.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn array<const N: usize>(self) -> Option<([u8; N], Self)> {
        if self.remaining() < N {
            return None;
        }
        // SAFETY: `N` bytes remain, and a byte array has no alignment.
        unsafe { Some((self.p.cast::<[u8; N]>().read(), self.skip(N))) }
    }

    /// Read a varint. Prost rejects one whose tenth byte exceeds 1.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn varint(self) -> Option<(u64, Self)> {
        if self.at_end() {
            return None;
        }
        // SAFETY: at least one byte remains.
        let (byte, rest) = unsafe { (self.p.read(), self.skip(1)) };
        if byte < 0x80 {
            return Some((u64::from(byte), rest));
        }
        self.long_varint()
    }

    /// A varint that starts with a continuation byte.
    #[inline]
    fn long_varint(self) -> Option<(u64, Self)> {
        let remaining = self.remaining();
        let word = if let Some((word, _)) = self.array::<8>() {
            u64::from_le_bytes(word)
        } else if let Some((low, _)) = self.array::<4>() {
            // SAFETY: the last four bytes of at least four remaining ones.
            let high = unsafe { self.p.add(remaining - 4).cast::<[u8; 4]>().read() };
            // The two reads overlap where they hold the same bytes.
            u64::from(u32::from_le_bytes(low))
                | u64::from(u32::from_le_bytes(high)) << (8 * (remaining - 4))
        } else {
            return self.short_varint();
        };
        let stops = !word & CONTINUATION;
        if stops == 0 {
            return self.short_varint();
        }
        // The lowest stop bit is the top bit of the final byte. Keep it
        // and everything below it.
        let kept = word & (stops ^ (stops - 1));
        let len = (stops.trailing_zeros() / 8 + 1) as usize;
        if len > remaining {
            return None;
        }
        // SAFETY: just checked.
        Some((compact(kept & !CONTINUATION), unsafe { self.skip(len) }))
    }

    /// Any varint, byte by byte. Handles nine and ten bytes and input ends.
    #[inline(never)]
    fn short_varint(self) -> Option<(u64, Self)> {
        let mut value = 0;
        for (i, &byte) in self.as_slice().iter().take(10).enumerate() {
            value |= u64::from(byte & 0x7f) << (7 * i);
            if byte < 0x80 {
                if i == 9 && byte > 1 {
                    return None;
                }
                // SAFETY: `i` indexes the remaining input.
                return Some((value, unsafe { self.skip(i + 1) }));
            }
        }
        None
    }

    /// Read a length and split off that many bytes.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn delimited(self) -> Option<(Self, Self)> {
        let (len, rest) = self.varint()?;
        if len > rest.remaining() as u64 {
            return None;
        }
        rest.split(len as usize)
    }

    /// Read a field key. Returns 0 without advancing at the end of the
    /// input, and also for a zero byte. [`Self::finish`] tells them apart.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn tag(self) -> Option<(u32, Self)> {
        if self.at_end() {
            return Some((0, self));
        }
        // SAFETY: at least one byte remains.
        let byte = unsafe { self.p.read() };
        if byte < 0x80 {
            // SAFETY: as above.
            return Some((u32::from(byte), unsafe {
                self.skip(usize::from(byte != 0))
            }));
        }
        self.long_tag()
    }

    #[inline]
    fn long_tag(self) -> Option<(u32, Self)> {
        if let Some(([lo, hi], rest)) = self.array::<2>()
            && hi < 0x80
        {
            let tag = u32::from(lo & 0x7f) | (u32::from(hi) << 7);
            // An overlong zero is a key with field number 0.
            return (tag != 0).then_some((tag, rest));
        }
        self.wide_tag()
    }

    #[inline(never)]
    fn wide_tag(self) -> Option<(u32, Self)> {
        let (tag, rest) = self.short_varint()?;
        let tag = u32::try_from(tag).ok()?;
        (tag != 0).then_some((tag, rest))
    }

    /// Accept the end of a message. `close` is 0 for a message that ends
    /// with its input, or the end-group key that was just read.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn finish(self, close: u32) -> Option<Self> {
        (close != 0 || self.at_end()).then_some(self)
    }

    /// Skip the key `tag` if it comes next in its shortest encoding. A
    /// longer encoding of the same key goes through [`Self::tag`].
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(super) fn next_is(self, tag: u32) -> Option<Self> {
        if tag < 0x80 {
            let ([byte], rest) = self.array()?;
            (u32::from(byte) == tag).then_some(rest)
        } else if tag < 0x4000 {
            let (bytes, rest) = self.array()?;
            let key = tag & 0x7f | 0x80 | (tag >> 7) << 8;
            (u32::from(u16::from_le_bytes(bytes)) == key).then_some(rest)
        } else {
            let (next, rest) = self.tag()?;
            (next == tag).then_some(rest)
        }
    }
}

/// Skip one field that the message does not declare.
///
/// `known` marks a declared field number with an undeclared wire type,
/// which prost rejects. Prost also counts skipped fields against the
/// recursion limit, even scalars.
#[cold]
#[inline(never)]
pub fn skip(tag: u32, cur: Cur<'_>, depth: u32, known: bool) -> Option<Cur<'_>> {
    if known || depth == 0 || tag < 8 {
        return None;
    }
    match tag & 7 {
        0 => Some(cur.varint()?.1),
        1 => Some(cur.split(8)?.1),
        2 => Some(cur.delimited()?.1),
        5 => Some(cur.split(4)?.1),
        3 => {
            let mut cur = cur;
            loop {
                let (inner, rest) = cur.tag()?;
                if inner == tag + 1 {
                    return Some(rest);
                }
                // An end of input reads as tag 0, which is rejected.
                cur = skip(inner, rest, depth - 1, false)?;
            }
        }
        _ => None,
    }
}

/// State shared by one decode.
pub struct Cx<'a> {
    pub(super) backing: Backing<'a>,
    /// Set for good by the first group.
    pub(super) in_group: bool,
}

/// Fields up to this size are copied instead of making a receive buffer
/// shared. A copy costs no more, does not keep the whole buffer alive, and
/// leaves the buffer free for the next message.
pub(super) const SMALL: usize = 64;

/// Where `bytes::Bytes` fields come from.
pub(super) enum Backing<'a> {
    /// The input is this buffer.
    Input(&'a Bytes),
    /// The input as a shared buffer.
    Shared(Bytes),
    /// The shared buffer went to the field at the end of the input.
    Taken,
    /// The input is borrowed from a buffer that can turn it into a shared
    /// one. Nothing is shared until a field needs it.
    Lazy {
        base: *const u8,
        promote: &'a mut dyn FnMut() -> Bytes,
    },
    /// The shared buffer does not alias the borrowed input. The decode
    /// must stop reading and start again from these bytes.
    Moved(Bytes),
    /// No shared buffer: copy each field.
    Copy,
}

impl std::fmt::Debug for Cx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cx")
    }
}

impl<'a> Cx<'a> {
    /// The bytes of `field` as a [`Bytes`], without copying if possible.
    #[inline]
    pub(super) fn share(&mut self, field: &'a [u8]) -> Option<Bytes> {
        if field.is_empty() {
            return Some(Bytes::new());
        }
        if let Backing::Lazy { base, promote } = &mut self.backing {
            if field.len() <= SMALL {
                return Some(Bytes::copy_from_slice(field));
            }
            let base = *base;
            let bytes = promote();
            if bytes.as_ptr() != base {
                // The borrowed input may be gone. Returning `None` unwinds
                // the decode without another read from it.
                self.backing = Backing::Moved(bytes);
                return None;
            }
            self.backing = Backing::Shared(bytes);
        }
        let bytes = match &mut self.backing {
            Backing::Shared(bytes) => bytes,
            Backing::Input(bytes) => return Some(bytes.slice_ref(field)),
            _ => return Some(Bytes::copy_from_slice(field)),
        };
        let start = field.as_ptr() as usize - bytes.as_ptr() as usize;
        if start + field.len() == bytes.len() && !self.in_group {
            // No byte is left to read, so nothing needs the buffer after
            // this field, and moving it saves two atomic operations. In a
            // group the end of the input is an error, which prost explains
            // from the whole input.
            let mut bytes = std::mem::take(bytes);
            self.backing = Backing::Taken;
            bytes.advance(start);
            return Some(bytes);
        }
        Some(bytes.slice_ref(field))
    }
}
