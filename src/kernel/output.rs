//! The writer below every encoder.
//!
//! Output goes forward in one pass. Each open message has a slot for its
//! length, which starts with one byte. Before anything long is written, and
//! when a message closes, every open slot that is too narrow is widened at
//! once. An outer message is at least as long as an inner one, so each byte
//! moves at most once for each of the four possible width steps.
//!
//! # Widening, step by step
//!
//! Message A is field 4 and has message B as field 2, which has a string of 200
//! bytes as field 3. A dot is a byte of a slot, and the numbers are offsets.
//!
//! ```text
//!                  0  1  2  3  4  5  6  7  8  9
//! before `long`:   22 .  12 .  1a c8 01              p = 7
//! after `widen`:   22 .  .  12 .  .  1a c8 01        p = 9
//! at the end:      22 ce 01 12 cb 01 1a c8 01 78 78 ...
//! ```
//!
//! 1. The body of B starts at 4. It has 3 bytes and gets 200 more. Its length 203
//!    needs two bytes, and so does that of A around it. Both slots have one.
//! 2. Two bytes are missing in front of the body of B. It moves from 4 to 6.
//! 3. The rest of the body of A, `12`, moves from 2 to 3. Now the slots end at 3
//!    and 6, and are two bytes wide.
//! 4. The string is written at 9. `close` writes the length of B, `cb 01`, and then
//!    that of A, `ce 01`.
//!
//! So each write with a `depth` may move what was written before. Go on with the
//! place that it returns, and keep offsets instead of pointers. An offset inside of
//! an open body also goes stale. Those in `slots` and `pieces` are corrected by
//! `widen`, and a new kind of offset would have to be as well. The test
//! `agrees_with_reflection` also cuts the output in pieces, and finds a wrong one.
//!
//! # Contract
//!
//! `p` is where the next byte goes, always inside the space of `w`. Functions
//! that write return the new place. `room` asks for that much space after what
//! was written, so that the caller can write small values without a test.
//! `depth` is the number of open slots.
use super::block::SLACK;
use super::node::{Node, Str, unknown_items};
use super::table::Tag;
use super::{DEPTH, Failure};
use std::mem::MaybeUninit;
use std::ptr;

/// Free space that a table-driven field starts with: a tag, a varint and the
/// bytes that wide stores touch behind them.
pub const ROOM: usize = 32;
/// Space left after a piece that was not copied. A message with such a piece
/// then always looks longer than 127 bytes, so the short way to close it needs
/// no test for pieces.
const GAP: usize = 128;

/// An open length: where the body starts in the buffer, with the width of the
/// slot in the top byte, and `Out::outside` when it was opened.
#[derive(Clone, Copy)]
struct Slot {
    at: u64,
    outside: usize,
}
impl Slot {
    #[inline(always)]
    fn start(self) -> usize {
        (self.at & (u64::MAX >> 8)) as usize
    }
    #[inline(always)]
    fn width(self) -> usize {
        (self.at >> 56) as usize
    }
}

/// Bytes that were left where they are.
#[derive(Clone, Copy, Debug)]
struct Piece {
    /// Offset in the buffer. The next `GAP` bytes there mean nothing.
    at: usize,
    ptr: *const u8,
    len: usize,
}

pub struct Out {
    base: *mut u8,
    end: *mut u8,
    /// Empty while the output is in the caller's scratch space.
    vec: Vec<u8>,
    slots: [MaybeUninit<Slot>; DEPTH + 1],
    /// Open groups, which have no slot but count as depth.
    pub groups: usize,
    /// Missing required fields are not a failure.
    pub partial: bool,
    failure: Option<Failure>,
    /// Values of this length and more are not copied.
    split: usize,
    /// Running total of the bytes in pieces, less their gaps.
    outside: usize,
    pieces: Vec<Piece>,
}

impl Out {
    #[inline(always)]
    fn with(base: *mut u8, end: *mut u8, vec: Vec<u8>) -> Out {
        Out {
            base,
            end,
            vec,
            slots: [const { MaybeUninit::uninit() }; DEPTH + 1],
            groups: 0,
            partial: false,
            failure: None,
            split: usize::MAX,
            outside: 0,
            pieces: Vec::new(),
        }
    }
    /// Starts in `scratch` and moves to the heap when that is full.
    #[inline(always)]
    pub(super) fn scratch(scratch: &mut [MaybeUninit<u8>]) -> (Out, *mut u8) {
        let space = scratch.as_mut_ptr_range();
        (
            Out::with(space.start.cast(), space.end.cast(), Vec::new()),
            space.start.cast(),
        )
    }
    /// Appends to `vec`, in its spare space first.
    pub(super) fn append(mut vec: Vec<u8>) -> (Out, *mut u8) {
        let space = vec.as_mut_ptr();
        // SAFETY: both ends lie in the allocation.
        unsafe {
            let (p, end) = (space.add(vec.len()), space.add(vec.capacity()));
            (Out::with(space, end, vec), p)
        }
    }
    pub(super) fn split_from(&mut self, len: usize) {
        self.split = len.max(GAP);
    }

    #[inline(always)]
    pub fn offset(&self, p: *mut u8) -> usize {
        p.addr() - self.base.addr()
    }
    /// Whether writing more is pointless.
    #[inline(always)]
    pub fn failed(&self) -> bool {
        self.failure.is_some()
    }
    pub fn fail(&mut self, failure: Failure) {
        self.failure.get_or_insert(failure);
    }
    /// Ends output that began at offset `start`. The error leaves the vector.
    #[inline(always)]
    pub(super) fn finish(mut self, p: *mut u8, start: usize) -> (Finished, Option<Failure>) {
        let used = self.offset(p);
        if used - start + self.outside > super::MAX_LEN {
            self.fail(Failure::TooLong);
        }
        let Out {
            base,
            vec,
            pieces,
            failure,
            ..
        } = self;
        (
            Finished {
                base,
                used,
                vec,
                pieces,
            },
            failure,
        )
    }

    /// Makes sure that `n` bytes can be written at `p`.
    #[inline(always)]
    pub unsafe fn need(&mut self, p: *mut u8, n: usize) -> *mut u8 {
        if self.end.addr() - p.addr() >= n {
            return p;
        }
        // SAFETY: by the contract.
        unsafe { self.grow(p, n) }
    }
    #[cold]
    #[inline(never)]
    unsafe fn grow(&mut self, p: *mut u8, n: usize) -> *mut u8 {
        // SAFETY: the first `used` bytes are written, except for gaps, which
        // are written here before they count as part of the vector.
        unsafe {
            let used = self.offset(p);
            let cap = (self.end.addr() - self.base.addr()).saturating_mul(2);
            let cap = cap.max(used.saturating_add(n)).max(64);
            if self.vec.capacity() == 0 {
                self.vec.reserve_exact(cap);
                ptr::copy_nonoverlapping(self.base, self.vec.as_mut_ptr(), used);
            } else {
                self.vec.set_len(used);
                self.vec.reserve_exact(cap - used);
            }
            self.base = self.vec.as_mut_ptr();
            self.end = self.base.add(self.vec.capacity());
            self.base.add(used)
        }
    }

    /// Starts a message. `None`: it is nested too deeply.
    #[inline(always)]
    pub unsafe fn open(&mut self, p: *mut u8, depth: usize) -> Option<(*mut u8, usize)> {
        if depth + self.groups >= DEPTH {
            self.fail(Failure::Depth);
            return None;
        }
        // SAFETY: the depth was checked.
        Some(unsafe { self.slot(p, depth) })
    }
    /// Leaves space for a length. Returns the body's place and offset.
    ///
    /// # Safety
    /// `depth <= DEPTH`, and there is space for one byte.
    #[inline(always)]
    pub unsafe fn slot(&mut self, p: *mut u8, depth: usize) -> (*mut u8, usize) {
        debug_assert!(depth <= DEPTH);
        // SAFETY: by the contract.
        unsafe {
            let p = p.add(1);
            let start = self.offset(p);
            let slot = Slot {
                at: start as u64 | 1 << 56,
                outside: self.outside,
            };
            self.slots.get_unchecked_mut(depth).write(slot);
            (p, start)
        }
    }
    /// Writes the length of the body at `start`, which ends at `p`.
    ///
    /// A widened slot has a body of at least 128 bytes, and bodies never move
    /// to the left. So `start` is good enough to see that one byte will do.
    #[inline(always)]
    pub unsafe fn close(&mut self, p: *mut u8, start: usize, depth: usize) -> *mut u8 {
        // SAFETY: the byte before the body is its slot.
        unsafe {
            let n = self.offset(p) - start;
            if n < 128 {
                *self.base.add(start - 1) = n as u8;
                return p;
            }
            self.close_long(p, depth)
        }
    }
    /// Closes a message whose type cannot be longer than 127 bytes.
    #[inline(always)]
    pub unsafe fn close_short(&mut self, p: *mut u8, start: usize) {
        // SAFETY: as in `close`.
        unsafe { *self.base.add(start - 1) = (self.offset(p) - start) as u8 }
    }
    #[inline(never)]
    unsafe fn close_long(&mut self, p: *mut u8, depth: usize) -> *mut u8 {
        // SAFETY: `slot` wrote this slot. After `widen` it fits the length.
        unsafe {
            let p = self.widen(p, 0, depth + 1);
            let slot = self.slot_at(depth);
            let mut n = self.body(p, slot);
            let width = slot.width();
            let first = self.base.add(slot.start() - width);
            for i in 0..width {
                let more = if i + 1 < width { 128 } else { 0 };
                *first.add(i) = n as u8 & 127 | more;
                n >>= 7;
            }
            p
        }
    }
    #[inline(always)]
    unsafe fn slot_at(&self, i: usize) -> Slot {
        debug_assert!(i <= DEPTH);
        // SAFETY: the slot is open.
        unsafe { self.slots.get_unchecked(i).assume_init() }
    }
    /// Length of the open body in `slot`, up to `p`.
    #[inline(always)]
    fn body(&self, p: *mut u8, slot: Slot) -> usize {
        self.offset(p) - slot.start() + (self.outside - slot.outside)
    }

    /// Makes the inner slot wide enough for `more` bytes after `p`, and the
    /// outer ones as wide as that. Widths never shrink outward, so the walk
    /// stops at the first slot that is wide enough.
    pub(super) unsafe fn widen(&mut self, p: *mut u8, more: usize, open: usize) -> *mut u8 {
        if open == 0 {
            return p;
        }
        // SAFETY: the `open` innermost slots are written. `need` makes space for
        // all bytes that move. Bodies move right, the innermost first.
        unsafe {
            let inner = self.slot_at(open - 1);
            let width = varint_len((self.body(p, inner) + more) as u64);
            let (mut add, mut i) = (0, open);
            while i > 0 {
                let have = self.slot_at(i - 1).width();
                if have >= width {
                    break;
                }
                add += width - have;
                i -= 1;
            }
            if add == 0 {
                return p;
            }
            let at = self.offset(p);
            self.need(p, add + ROOM);
            let base = self.base;
            let (mut stop, mut shift) = (at, add);
            let mut piece = self.pieces.len();
            for j in (i..open).rev() {
                let slot = self.slot_at(j);
                let from = slot.start();
                ptr::copy(base.add(from), base.add(from + shift), stop - from);
                while piece > 0 && self.pieces[piece - 1].at >= from {
                    piece -= 1;
                    self.pieces[piece].at += shift;
                }
                stop = from - slot.width();
                let at = (from + shift) as u64 | (width as u64) << 56;
                self.slots.get_unchecked_mut(j).write(Slot {
                    at,
                    outside: slot.outside,
                });
                shift -= width - slot.width();
            }
            base.add(at + add)
        }
    }

    /// Writes `n` bytes. The source is readable for 32 bytes even if `n` is less.
    #[inline(always)]
    pub unsafe fn put(
        &mut self,
        p: *mut u8,
        from: *const u8,
        n: usize,
        room: usize,
        depth: usize,
    ) -> *mut u8 {
        // SAFETY: by the contract.
        unsafe {
            if n >= 128 {
                return self.long(p, from, n, room, depth);
            }
            let p = self.need(p, n + room.max(SLACK));
            copy(from, p, n);
            p.add(n)
        }
    }
    /// Writes a string field. The caller made space for the tag.
    #[inline(always)]
    pub unsafe fn string(
        &mut self,
        p: *mut u8,
        tag: Tag,
        s: *const Str,
        room: usize,
        depth: usize,
    ) -> *mut u8 {
        // SAFETY: by the contract.
        unsafe {
            let n = (*s).len as usize;
            let p = put_tag(p, tag);
            if n >= 128 {
                return self.long_string(p, s, room, depth);
            }
            *p = n as u8;
            let p = self.need(p.add(1), n + room.max(SLACK));
            copy((*s).ptr, p, n);
            p.add(n)
        }
    }
    #[inline(never)]
    unsafe fn long_string(
        &mut self,
        p: *mut u8,
        s: *const Str,
        room: usize,
        depth: usize,
    ) -> *mut u8 {
        // SAFETY: by the contract.
        unsafe {
            let Str { ptr, len, .. } = *s;
            let p = put_varint(p, len as u64);
            self.long(p, ptr, len as usize, room, depth)
        }
    }
    #[inline(never)]
    pub(super) unsafe fn long(
        &mut self,
        p: *mut u8,
        from: *const u8,
        n: usize,
        room: usize,
        depth: usize,
    ) -> *mut u8 {
        // SAFETY: by the contract.
        unsafe {
            let p = self.widen(p, n, depth);
            if n >= self.split {
                let p = self.need(p, GAP + room);
                // Unread, but the vector must not hold uninitialized bytes.
                p.write_bytes(0, GAP);
                self.pieces.push(Piece {
                    at: self.offset(p),
                    ptr: from,
                    len: n,
                });
                self.outside += n - GAP;
                return p.add(GAP);
            }
            let p = self.need(p, n + room);
            ptr::copy_nonoverlapping(from, p, n);
            p.add(n)
        }
    }
    /// Writes the extensions and the unknown fields of `m`.
    #[cold]
    #[inline(never)]
    pub unsafe fn unknown(
        &mut self,
        mut p: *mut u8,
        m: *const Node,
        room: usize,
        depth: usize,
    ) -> *mut u8 {
        // SAFETY: by the contract.
        unsafe {
            p = super::extension::encode_items(p, m, self, room, depth);
            for (run, len) in unknown_items(m) {
                p = self.put(p, run, len, room, depth);
            }
            p
        }
    }
}

/// Complete output. The first `used` bytes at `base` are written.
pub(super) struct Finished {
    pub(super) base: *mut u8,
    pub(super) used: usize,
    pub(super) vec: Vec<u8>,
    pieces: Vec<Piece>,
}
impl Finished {
    /// The parts in order: slices of the buffer and what was not copied.
    pub(super) fn parts(&self) -> impl Iterator<Item = (*const u8, usize)> {
        let mut from = 0;
        let (base, used) = (self.base.cast_const(), self.used);
        let pieces = self.pieces.iter().map(Some).chain([None]);
        pieces
            .flat_map(move |piece| {
                let to = piece.map_or(used, |piece| piece.at);
                let part = (base.wrapping_add(from), to - from);
                from = to + GAP;
                [
                    part,
                    piece.map_or((base, 0), |piece| (piece.ptr, piece.len)),
                ]
            })
            .filter(|part| part.1 != 0)
    }
}

/// Bytes of a varint.
#[inline(always)]
pub const fn varint_len(v: u64) -> usize {
    let top = 63 - (v | 1).leading_zeros() as usize;
    (top * 9 + 73) / 64
}
/// Writes a tag. Touches eight bytes.
///
/// # Safety
/// There is space for eight bytes.
#[inline(always)]
pub unsafe fn put_tag(p: *mut u8, tag: Tag) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe {
        p.cast::<u64>().write_unaligned(tag.bits().to_le());
        p.add(tag.len())
    }
}
/// Gives each group of seven bits, from the low end, a byte of its own.
#[inline(always)]
pub(super) const fn spread(v: u64) -> u64 {
    let x = (v & 0x0fff_ffff) | ((v >> 28 & 0x0fff_ffff) << 32);
    let x = (x & 0x0000_3fff_0000_3fff) | ((x & 0x0fff_c000_0fff_c000) << 2);
    (x & 0x007f_007f_007f_007f) | ((x & 0x3f80_3f80_3f80_3f80) << 1)
}
const CONTINUE: u64 = 0x8080_8080_8080_8080;
/// Writes a varint. Touches ten bytes.
///
/// # Safety
/// There is space for ten bytes.
#[inline(always)]
pub unsafe fn put_varint(p: *mut u8, v: u64) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe { put_varint_with(p, v, spread) }
}
/// The same with another way to [`spread`] the bits.
#[inline(always)]
pub(super) unsafe fn put_varint_with(p: *mut u8, v: u64, spread: impl Fn(u64) -> u64) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe {
        if v < 128 {
            *p = v as u8;
            return p.add(1);
        }
        if v < 1 << 56 {
            let n = varint_len(v);
            let marks = CONTINUE & ((1u64 << (8 * n - 8)) - 1);
            p.cast::<u64>().write_unaligned((spread(v) | marks).to_le());
            return p.add(n);
        }
        p.cast::<u64>()
            .write_unaligned((spread(v) | CONTINUE).to_le());
        let high = v >> 56;
        if high < 128 {
            *p.add(8) = high as u8;
            return p.add(9);
        }
        p.add(8)
            .cast::<u16>()
            .write_unaligned(((high | 0x100) as u16).to_le());
        p.add(10)
    }
}
/// Copies `n` bytes. If `n` is at most 32, both sides are touched for 32 bytes.
#[inline(always)]
pub(super) unsafe fn copy(from: *const u8, to: *mut u8, n: usize) {
    type Wide = [MaybeUninit<u64>; 2];
    // SAFETY: by the contract. Longer copies stay inside `n` bytes.
    unsafe {
        let load = |at: usize| from.add(at).cast::<Wide>().read_unaligned();
        let store = |at: usize, v: Wide| to.add(at).cast::<Wide>().write_unaligned(v);
        if n <= 32 {
            store(0, load(0));
            if n > 16 {
                store(16, load(16));
            }
        } else if n > 64 {
            ptr::copy_nonoverlapping(from, to, n);
        } else {
            let (a, b, c, d) = (load(0), load(16), load(n - 32), load(n - 16));
            store(16, b);
            store(n - 32, c);
            store(0, a);
            store(n - 16, d);
        }
    }
}
