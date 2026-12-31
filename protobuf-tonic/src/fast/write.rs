//! Back-to-front encoder.
//!
//! Writing a message from its last byte to its first makes every nested
//! length known by the time its prefix is written, so nothing is measured
//! twice. Output collects in a small stack buffer. A message that fits is
//! appended to the destination in one copy. A larger one is measured once,
//! the destination reserves its exact size, and the buffer is flushed into
//! that region whenever it fills.

use super::read::CONTINUATION;
use bytes::BufMut;
use std::marker::PhantomData;
use std::mem::MaybeUninit;

/// Size of the stack buffer.
const SCRATCH: usize = 8192;
/// Payloads above this size go straight to the destination.
const DIRECT: usize = 1024;
/// Room for a 10-byte varint or 8-byte value plus a 5-byte key, and for
/// the bytes below a varint that its 8-byte store may touch.
const SCALAR: usize = 32;

/// Receives output that no longer fits the stack buffer, last part first.
pub(super) trait Sink {
    fn put_before(&mut self, part: &[u8]);
}

/// Output position. Invariant: `start <= p <= end` within one buffer, and
/// `p..end` is initialized.
pub struct Writer<'s> {
    p: *mut u8,
    start: *mut u8,
    end: *mut u8,
    flushed: usize,
    sink: &'s mut dyn Sink,
}

impl std::fmt::Debug for Writer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writer")
            .field("len", &self.len())
            .finish_non_exhaustive()
    }
}

#[inline(always)]
const fn varint_len(value: u64) -> usize {
    ((value | 1).ilog2() as usize * 9 + 73) / 64
}

/// Spread the low 56 bits into eight 7-bit groups, one per byte.
#[inline(always)]
const fn spread(x: u64) -> u64 {
    let x = (x & 0x0000_0000_0fff_ffff) | ((x & 0x00ff_ffff_f000_0000) << 4);
    let x = (x & 0x0000_3fff_0000_3fff) | ((x & 0x0fff_c000_0fff_c000) << 2);
    (x & 0x007f_007f_007f_007f) | ((x & 0x3f80_3f80_3f80_3f80) << 1)
}

/// The bytes of a varint below 2^56, lowest first, and their number.
#[inline(always)]
const fn varint(value: u64) -> (u64, usize) {
    let len = varint_len(value);
    let more = CONTINUATION & ((1 << (8 * (len - 1))) - 1);
    (spread(value) | more, len)
}

/// Copy at most 32 bytes. Returns every copied byte in some lane of the
/// result, combined by `or`, so that a caller can test for ASCII.
///
/// # Safety
/// `src` is readable and `dst` writable for `len` bytes, without overlap,
/// and `len` is at most 32.
#[inline(always)]
pub(super) unsafe fn copy_short(src: *const u8, dst: *mut u8, len: usize) -> u64 {
    // SAFETY: the first and the last word lie within `len` bytes, and
    // from 17 bytes on so do the two inner ones.
    unsafe {
        if len >= 8 {
            let word = |at: usize| {
                let word = src.add(at).cast::<u64>().read_unaligned();
                dst.add(at).cast::<u64>().write_unaligned(word);
                word
            };
            let ends = word(0) | word(len - 8);
            if len <= 16 {
                return ends;
            }
            ends | word(8) | word(len - 16)
        } else if len >= 4 {
            let a = src.cast::<u32>().read_unaligned();
            let b = src.add(len - 4).cast::<u32>().read_unaligned();
            dst.cast::<u32>().write_unaligned(a);
            dst.add(len - 4).cast::<u32>().write_unaligned(b);
            u64::from(a | b)
        } else if len > 0 {
            // First, middle and last cover one to three bytes.
            let (a, b, c) = (src.read(), src.add(len / 2).read(), src.add(len - 1).read());
            dst.write(a);
            dst.add(len / 2).write(b);
            dst.add(len - 1).write(c);
            u64::from(a | b | c)
        } else {
            0
        }
    }
}

/// Copy `len` bytes without a call for the short lengths of most fields.
///
/// # Safety
/// `src` is readable and `dst` writable for `len` bytes, without overlap.
#[inline(always)]
pub(super) unsafe fn copy(src: *const u8, dst: *mut u8, len: usize) {
    // SAFETY: the caller's promise, unchanged.
    unsafe {
        if len <= 32 {
            copy_short(src, dst, len);
        } else {
            std::ptr::copy_nonoverlapping(src, dst, len);
        }
    }
}

impl Writer<'_> {
    /// Bytes written so far.
    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.flushed + (self.end as usize - self.p as usize)
    }

    #[inline(always)]
    fn room(&self) -> usize {
        self.p as usize - self.start as usize
    }

    /// Make room for `n` bytes, at most [`SCRATCH`].
    #[inline(always)]
    fn ensure(&mut self, n: usize) {
        debug_assert!(n <= SCRATCH);
        if self.room() < n {
            self.flush();
        }
    }

    #[cold]
    #[inline(never)]
    fn flush(&mut self) {
        let len = self.end as usize - self.p as usize;
        // SAFETY: `p..end` is initialized scratch.
        let part = unsafe { std::slice::from_raw_parts(self.p, len) };
        self.sink.put_before(part);
        self.flushed += len;
        self.p = self.end;
    }

    /// # Safety
    /// 18 bytes of room: a varint takes up to 10, and its store touches
    /// the 8 bytes before the old position.
    #[inline(always)]
    unsafe fn raw_varint(&mut self, value: u64) {
        // SAFETY: the caller made room.
        unsafe {
            if value < 0x80 {
                self.p = self.p.sub(1);
                self.p.write(value as u8);
            } else {
                self.raw_long_varint(value);
            }
        }
    }

    /// Any value, without a branch on its length.
    ///
    /// # Safety
    /// As [`Self::raw_varint`].
    #[inline(always)]
    unsafe fn raw_long_varint(&mut self, value: u64) {
        // SAFETY: the caller made room. The 8-byte store ends at the old
        // `p`, and the bytes it touches below the new `p` are free.
        unsafe {
            if value >= 1 << 56 {
                return self.wide_varint(value);
            }
            let (bytes, len) = varint(value);
            self.p
                .sub(8)
                .cast::<[u8; 8]>()
                .write_unaligned((bytes << (64 - 8 * len)).to_le_bytes());
            self.p = self.p.sub(len);
        }
    }

    /// Nine and ten bytes.
    ///
    /// # Safety
    /// At least 10 bytes of room.
    #[inline(never)]
    unsafe fn wide_varint(&mut self, value: u64) {
        let len = varint_len(value);
        // SAFETY: the caller made room for `len <= 10` bytes.
        unsafe {
            self.p = self.p.sub(len);
            self.p
                .cast::<[u8; 8]>()
                .write_unaligned((spread(value) | CONTINUATION).to_le_bytes());
            let high = value >> 56;
            if len == 10 {
                self.p.add(8).write(high as u8 | 0x80);
                self.p.add(9).write((high >> 7) as u8);
            } else {
                self.p.add(8).write(high as u8);
            }
        }
    }

    /// # Safety
    /// At least 8 bytes of room.
    #[inline(always)]
    unsafe fn raw_tag(&mut self, tag: u32) {
        // SAFETY: as `raw_varint`, for at most five bytes and the eight
        // bytes that the store touches.
        unsafe { self.raw_varint(u64::from(tag)) }
    }

    /// Write a key.
    #[inline(always)]
    pub fn tag(&mut self, tag: u32) {
        self.ensure(SCALAR);
        // SAFETY: `ensure` made room.
        unsafe { self.raw_tag(tag) }
    }

    /// Write a varint, then the key that precedes it.
    #[inline(always)]
    pub(super) fn varint_field(&mut self, value: u64, tag: u32) {
        self.ensure(SCALAR);
        // SAFETY: a varint takes 10 bytes, which leaves room for the key.
        unsafe {
            self.raw_varint(value);
            self.raw_tag(tag);
        }
    }

    /// Write fixed-width bytes, then the key that precedes them.
    #[inline(always)]
    pub(super) fn fixed_field<const N: usize>(&mut self, value: [u8; N], tag: u32) {
        const { assert!(N <= 8) };
        self.ensure(SCALAR);
        // SAFETY: at most 8 bytes, which leaves room for the key.
        unsafe {
            self.p = self.p.sub(N);
            self.p.cast::<[u8; N]>().write_unaligned(value);
            self.raw_tag(tag);
        }
    }

    /// Write bytes without a prefix.
    #[inline(always)]
    pub(super) fn bytes(&mut self, value: &[u8]) {
        let len = value.len();
        if len > DIRECT {
            return self.direct(value);
        }
        self.ensure(len);
        // SAFETY: `ensure` made room, and scratch cannot overlap `value`.
        unsafe {
            self.p = self.p.sub(len);
            copy(value.as_ptr(), self.p, len);
        }
    }

    #[inline(never)]
    fn direct(&mut self, value: &[u8]) {
        self.flush();
        self.sink.put_before(value);
        self.flushed += value.len();
    }

    /// Write bytes, their length and their key.
    #[inline(always)]
    pub(super) fn bytes_field(&mut self, value: &[u8], tag: u32) {
        let len = value.len();
        if len > DIRECT {
            self.direct(value);
            return self.varint_field(len as u64, tag);
        }
        self.ensure(len + SCALAR);
        // SAFETY: `ensure` made room for the bytes, the length and the
        // key, and scratch cannot overlap `value`.
        unsafe {
            self.p = self.p.sub(len);
            copy(value.as_ptr(), self.p, len);
            self.raw_varint(len as u64);
            self.raw_tag(tag);
        }
    }

    /// Write varints so that they read in slice order.
    #[inline]
    pub(super) fn varints<T: Copy>(&mut self, values: &[T], to_wire: impl Fn(T) -> u64) {
        const BLOCK: usize = 8;
        for block in values.rchunks(BLOCK) {
            self.ensure(BLOCK * 10 + SCALAR);
            if let Ok(block) = <[T; BLOCK]>::try_from(block) {
                let block = block.map(&to_wire);
                if block.iter().fold(0, |bits, value| bits | value) < 0x80 {
                    // SAFETY: `ensure` made room for eight bytes.
                    unsafe {
                        self.p = self.p.sub(BLOCK);
                        let bytes = block.map(|value| value as u8);
                        self.p.cast::<[u8; BLOCK]>().write(bytes);
                    }
                    continue;
                }
            }
            for &value in block.iter().rev() {
                // SAFETY: `ensure` made room for the whole block.
                unsafe { self.raw_long_varint(to_wire(value)) }
            }
        }
    }
}

/// Front-to-back output for a message of a few plain fields, written in
/// place. Nothing in such a message needs a length before its content, so
/// it does not need the stack buffer.
///
/// Invariant: `p <= end`, and at least `SLACK` more bytes are writable.
#[derive(Debug)]
pub struct Flat<'b> {
    p: *mut u8,
    end: *mut u8,
    /// Set if the message did not fit its measured length.
    failed: bool,
    region: PhantomData<&'b mut [u8]>,
}

/// Bytes after the message that a varint store may touch.
const SLACK: usize = 8;

impl Flat<'_> {
    /// Advance over `n` bytes and return their start.
    #[inline(always)]
    fn take(&mut self, n: usize) -> Option<*mut u8> {
        if self.end as usize - (self.p as usize) < n {
            self.failed = true;
            return None;
        }
        let at = self.p;
        // SAFETY: just checked against `end`.
        self.p = unsafe { self.p.add(n) };
        Some(at)
    }

    #[inline(always)]
    fn varint(&mut self, value: u64) {
        if value < 0x80 {
            if let Some(at) = self.take(1) {
                // SAFETY: `take` returned one writable byte.
                unsafe { at.write(value as u8) }
            }
            return;
        }
        let (bytes, len) = varint(value & ((1 << 56) - 1));
        if value < 1 << 56 {
            if let Some(at) = self.take(len) {
                // SAFETY: `at` is before `end`, and the store ends within
                // the slack.
                unsafe { at.cast::<[u8; 8]>().write_unaligned(bytes.to_le_bytes()) }
            }
            return;
        }
        let mut rest = value;
        for _ in 1..varint_len(value) {
            self.varint_byte(rest as u8 | 0x80);
            rest >>= 7;
        }
        self.varint_byte(rest as u8);
    }

    fn varint_byte(&mut self, byte: u8) {
        if let Some(at) = self.take(1) {
            // SAFETY: `take` returned one writable byte.
            unsafe { at.write(byte) }
        }
    }

    /// Write a key and a varint.
    #[inline(always)]
    pub(super) fn varint_field(&mut self, value: u64, tag: u32) {
        self.varint(u64::from(tag));
        self.varint(value);
    }

    /// Write a key and fixed-width bytes.
    #[inline(always)]
    pub(super) fn fixed_field<const N: usize>(&mut self, value: [u8; N], tag: u32) {
        self.varint(u64::from(tag));
        if let Some(at) = self.take(N) {
            // SAFETY: `take` returned `N` writable bytes.
            unsafe { at.cast::<[u8; N]>().write_unaligned(value) }
        }
    }

    /// Write a key, a length and bytes.
    #[inline(always)]
    pub(super) fn bytes_field(&mut self, value: &[u8], tag: u32) {
        self.varint(u64::from(tag));
        self.varint(value.len() as u64);
        if let Some(at) = self.take(value.len()) {
            // SAFETY: `take` returned that many writable bytes, and a
            // region that is being filled cannot overlap `value`.
            unsafe { copy(value.as_ptr(), at, value.len()) }
        }
    }
}

/// Encode a message of plain fields in place. Returns `false`, with
/// nothing written, if the target has no room for that or if `len` is not
/// the length of the message.
#[inline(always)]
pub(super) fn encode_flat<T: Target>(
    target: &mut T,
    len: usize,
    write: impl FnOnce(&mut Flat<'_>),
) -> bool {
    let Some(base) = len.checked_add(SLACK).and_then(|room| target.region(room)) else {
        return false;
    };
    let mut flat = Flat {
        p: base,
        // SAFETY: the region holds `len + SLACK` bytes.
        end: unsafe { base.add(len) },
        failed: false,
        region: PhantomData,
    };
    write(&mut flat);
    if flat.failed || flat.p != flat.end {
        return false;
    }
    // SAFETY: every byte before `p` was written.
    unsafe { target.commit(len) };
    true
}

/// A destination that can hand out one uninitialized region.
pub(super) trait Target {
    /// Pointer to `n` writable bytes after the current contents, or `None`
    /// if the destination cannot provide them in one piece.
    fn region(&mut self, n: usize) -> Option<*mut u8>;
    /// # Safety
    /// The first `n` bytes of the last [`Self::region`] are initialized.
    unsafe fn commit(&mut self, n: usize);
    fn append(&mut self, bytes: &[u8]);
}

impl Target for Vec<u8> {
    fn region(&mut self, n: usize) -> Option<*mut u8> {
        self.reserve_exact(n);
        Some(self.spare_capacity_mut().as_mut_ptr().cast())
    }
    unsafe fn commit(&mut self, n: usize) {
        // SAFETY: the caller initialized `n` reserved bytes.
        unsafe { self.set_len(self.len() + n) }
    }
    fn append(&mut self, bytes: &[u8]) {
        if self.capacity() == 0 {
            // Allocates once, without the growth policy.
            *self = bytes.to_vec();
        } else {
            self.extend_from_slice(bytes);
        }
    }
}

/// Any [`BufMut`], without a way to ask it for more space.
pub(super) struct Plain<'b, B>(pub(super) &'b mut B);

impl<B: BufMut> Target for Plain<'_, B> {
    fn region(&mut self, n: usize) -> Option<*mut u8> {
        let chunk = self.0.chunk_mut();
        (chunk.len() >= n).then(|| chunk.as_mut_ptr())
    }
    unsafe fn commit(&mut self, n: usize) {
        // SAFETY: the caller initialized `n` bytes of the current chunk.
        unsafe { self.0.advance_mut(n) }
    }
    fn append(&mut self, bytes: &[u8]) {
        self.0.put_slice(bytes);
    }
}

/// The tonic buffer, which can grow.
pub(super) struct Framed<'b, 'e>(pub(super) &'b mut tonic::codec::EncodeBuf<'e>);

impl Target for Framed<'_, '_> {
    fn region(&mut self, n: usize) -> Option<*mut u8> {
        self.0.reserve(n);
        Plain(self.0).region(n)
    }
    unsafe fn commit(&mut self, n: usize) {
        // SAFETY: the caller's promise, unchanged.
        unsafe { self.0.advance_mut(n) }
    }
    fn append(&mut self, bytes: &[u8]) {
        self.0.put_slice(bytes);
    }
}

struct Overflow<'a, T, L> {
    target: &'a mut T,
    /// Exact encoded length of the whole message.
    measure: L,
    region: Option<Region<'a>>,
}

struct Region<'a> {
    base: *mut u8,
    total: usize,
    /// `base + free .. base + total` is initialized.
    free: usize,
    /// Owns the region if the target could not provide one.
    owned: Vec<u8>,
    target: PhantomData<&'a mut [u8]>,
}

impl<T: Target, L: Fn() -> usize> Sink for Overflow<'_, T, L> {
    #[allow(
        clippy::panic,
        reason = "a wrong encoded_len is a bug in a hand-written prost::Message"
    )]
    fn put_before(&mut self, part: &[u8]) {
        let region = self.region.get_or_insert_with(|| {
            let total = (self.measure)();
            let mut owned = Vec::new();
            let base = self.target.region(total).unwrap_or_else(|| {
                owned.reserve_exact(total);
                owned.as_mut_ptr()
            });
            Region {
                base,
                total,
                free: total,
                owned,
                target: PhantomData,
            }
        });
        let Some(free) = region.free.checked_sub(part.len()) else {
            panic!("message wrote more bytes than its encoded_len");
        };
        // SAFETY: `free + part.len()` is within the region, which nothing
        // else can reach while the target is borrowed.
        unsafe {
            std::ptr::copy_nonoverlapping(part.as_ptr(), region.base.add(free), part.len());
        }
        region.free = free;
    }
}

/// Encode one message. `write` writes it back to front, and `measure`
/// returns its exact length.
#[inline(always)]
pub(super) fn encode<T: Target>(
    target: &mut T,
    measure: impl Fn() -> usize,
    write: impl FnOnce(&mut Writer<'_>),
) {
    let mut scratch = [const { MaybeUninit::<u8>::uninit() }; SCRATCH];
    let range = scratch.as_mut_ptr_range();
    let mut sink = Overflow {
        target,
        measure,
        region: None,
    };
    let mut writer = Writer {
        p: range.end.cast(),
        start: range.start.cast(),
        end: range.end.cast(),
        flushed: 0,
        sink: &mut sink,
    };
    write(&mut writer);
    if writer.flushed == 0 {
        // SAFETY: `p..end` is initialized scratch.
        let all = unsafe { std::slice::from_raw_parts(writer.p, writer.len()) };
        sink.target.append(all);
        return;
    }
    writer.flush();
    sink.finish();
}

impl<T: Target, L> Overflow<'_, T, L> {
    #[inline(never)]
    fn finish(self) {
        let Some(mut region) = self.region else {
            return;
        };
        let len = region.total - region.free;
        // SAFETY: `free..total` is initialized. The move is a no-op unless
        // a hand-written `encoded_len` was too large.
        unsafe {
            if region.free != 0 {
                std::ptr::copy(region.base.add(region.free), region.base, len);
            }
            if region.owned.capacity() == 0 {
                self.target.commit(len);
            } else {
                region.owned.set_len(len);
                self.target.append(&region.owned);
            }
        }
    }
}
