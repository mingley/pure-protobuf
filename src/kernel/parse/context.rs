//! State of one parse that does not fit registers, and the input.
//!
//! # Positions
//!
//! A position is an address: `p - origin` is the offset in the whole input.
//! Where a part of split input ends, the parser goes on in another buffer and
//! shifts `origin` and all ends by the same distance. An end can therefore lie
//! far outside the current buffer, and is only ever compared.
//!
//! # Two parts, step by step
//!
//! Parts of 600 bytes are at 10000 and 50000. The field at offset 540 is a string,
//! `0a 64` and 100 bytes, of which 58 are in the first part.
//!
//! | | `p` | buffer | `safe` | `origin` | `end` |
//! |---|---|---|---|---|---|
//! | 1. start | 64 | none | 64 | 64 | 1264 |
//! | 2. `refill` | 10000 | 10000..10600 | 10552 | 10000 | 11200 |
//! | 3. the string | 10540 | | | | |
//! | 4. after it | 10642 | | | | |
//! | 5. `refill` | 50042 | 50042..50600 | 50552 | 49400 | 50600 |
//! | 6. `refill` | 90000 | 90000..90048 | 90048 | 88848 | 90048 |
//!
//! In step 3 the tag is below `safe`, so the field is read here. Its bytes pass
//! the end of the buffer at `hard`, and [`take`](Context::take) joins them in a
//! copy. The handler goes on at 10642, which is an address in no buffer. It is
//! not below `limit`, so `refill` runs. That finds offset 642 in the second part,
//! and adds 39400 to `p`, `origin` and all ends. In step 6, a field starts at
//! offset 1152. The 48 bytes from there on are too few to read in place, and go to
//! a new buffer with zeroes behind it. Fields may start up to its end.
//!
//! `window` and `limit` are not shifted: [`open_window`](Context::open_window)
//! sets them for the next chain. Any other address that the context keeps across
//! fields has to be shifted in `refill`, also in the frames of the parents. The
//! test `an_extension_can_end_in_another_part` fails otherwise.
//!
//! # Safety
//!
//! Fields start below `limit`, which is `SLOP` bytes before the end of a part
//! that has no zeroes behind it. A tag, a length and a fixed-width value then
//! always fit the buffer, and so do 32 bytes from the start of any value.
use super::super::block::{Header, SLACK, up8};
use super::super::extension::Registry;
use super::super::node::Node;
use super::super::output::varint_len;
use super::super::table::{Field, Table};
use super::super::{DEPTH, Failure};
use super::map::Odd;
use super::scan::length;
use super::{New, Options};
use std::cell::Cell;
use std::mem::MaybeUninit;
use std::ptr;

/// After this many bytes a chain of handlers returns once.
pub(super) const WINDOW: usize = 1024;
/// Bytes that a handler may touch after the start of a field.
const SLOP: usize = 48;
/// Parts shorter than this are joined with their neighbors.
const SMALL: usize = 512;
/// Most bytes that are joined at once, not counting the last part.
const JOIN: usize = 4096;

/// `Node::state` while parsing: the number of the group that has to end, or 0.
pub(super) const GROUP: u32 = (1 << 29) - 1;
/// The message of an item was read, but not the end of the item. Only for the
/// type MessageSet.
pub(super) const ITEM: u32 = 1 << 30;

/// A message that waits for its child to end.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) msg: *mut Node,
    pub(super) table: &'static Table,
    pub(super) end: usize,
}

type GetPart = unsafe fn(*const u8, usize) -> (*const u8, usize);
/// The parts of the input, behind one function pointer.
#[derive(Clone, Copy)]
pub(super) struct Parts {
    source: *const u8,
    /// None: `source` is the header of a block with one copied part.
    get: Option<GetPart>,
}
impl Parts {
    pub(super) fn new(source: *const u8, get: GetPart) -> Parts {
        Parts {
            source,
            get: Some(get),
        }
    }
}
/// A part and the offset of its first byte. Only moves forward, which keeps the
/// work linear in the number of parts.
#[derive(Clone, Copy)]
struct Cursor {
    part: usize,
    start: usize,
}

pub(crate) struct Context {
    // Bump space, taken out of the header while parsing.
    pub(super) cur: *mut u8,
    pub(super) lim: *mut u8,
    /// Fields start below this: the nearest of the ends of the message, the
    /// window and the buffer.
    pub(super) limit: *const u8,
    /// End of the current message.
    pub(super) end: usize,
    /// Depth of the current message.
    pub(super) depth: usize,
    window: *const u8,
    /// End of the buffer for fields to start, and for their bytes.
    safe: *const u8,
    hard: *const u8,
    /// Address where the buffer starts.
    start: usize,
    origin: usize,
    total: usize,
    h: *mut Header,
    options: *const Options,
    /// Some message lacked a required field. A later part may have brought it.
    pub(super) incomplete: bool,
    /// Why parsing fails, if it does.
    reason: Cell<Failure>,
    // Where the chain of handlers stopped.
    pub(super) at: *const u8,
    pub(super) msg: *mut Node,
    pub(super) table: &'static Table,
    pub(super) has: u64,
    parts: Parts,
    cursor: Cursor,
    /// Entries of maps that `map::finish` has to look at.
    pub(super) odd: *mut Odd,
    /// Stands for an entry while its value is the open message.
    pub(super) entry: *mut Node,
    pub(super) stack: [MaybeUninit<Frame>; DEPTH],
}

impl Context {
    /// For input that was copied to `input`, with zeroes behind it.
    #[inline(always)]
    pub(super) unsafe fn copied(new: &New, len: usize, t: &'static Table) -> Context {
        // SAFETY: the header is live.
        unsafe {
            let parts = Parts {
                source: new.h.cast(),
                get: None,
            };
            let mut cx = Context::starting_at(new, parts, len, t, new.input);
            cx.hard = new.input.add(len);
            cx.safe = cx.hard;
            cx
        }
    }
    /// For parts that stay where they are. The first buffer is empty.
    #[inline(always)]
    pub(super) unsafe fn new(new: &New, parts: Parts, total: usize, t: &'static Table) -> Context {
        /// Differs from null and from the codes that handlers return.
        const START: *const u8 = ptr::without_provenance(64);
        // SAFETY: by the contract.
        unsafe { Context::starting_at(new, parts, total, t, START) }
    }
    /// With an empty buffer at `start`. Every field is written once: this is a
    /// good part of the time for a message of a few bytes.
    #[inline(always)]
    unsafe fn starting_at(
        new: &New,
        parts: Parts,
        total: usize,
        t: &'static Table,
        start: *const u8,
    ) -> Context {
        Context {
            cur: new.cur,
            lim: new.lim,
            limit: start,
            end: start.addr() + total,
            depth: 0,
            window: start,
            safe: start,
            hard: start,
            start: start.addr(),
            origin: start.addr(),
            total,
            h: new.h,
            options: new.options,
            incomplete: false,
            reason: Cell::new(Failure::Malformed),
            at: start,
            // SAFETY: a root follows every header.
            msg: unsafe { Header::root(new.h) },
            table: t,
            has: 0,
            parts,
            cursor: Cursor { part: 0, start: 0 },
            odd: ptr::null_mut(),
            entry: ptr::null_mut(),
            stack: [const { MaybeUninit::uninit() }; DEPTH],
        }
    }
    fn options(&self) -> &Options {
        // SAFETY: `run` has them until the end.
        unsafe { &*self.options }
    }
    pub(super) fn registry(&self) -> Option<&'static Registry> {
        self.options().registry
    }
    /// Whether required fields may be missing.
    pub(super) fn partial(&self) -> bool {
        self.options().partial
    }
    pub(super) fn block(&self) -> *mut Header {
        self.h
    }
    pub(super) fn total(&self) -> usize {
        self.total
    }
    /// Gives the bump space back to the header.
    #[inline(always)]
    pub(super) unsafe fn leave(&mut self) {
        // SAFETY: the header is live. Its end is always `lim`.
        unsafe { (*self.h).cur = self.cur }
    }
    pub(super) fn fail(&self, reason: Failure) {
        self.reason.set(reason);
    }
    pub(super) fn failure(&self) -> Failure {
        self.reason.get()
    }
    /// Whether another message may start here. The caller fails if not.
    #[inline(always)]
    pub(super) fn may_nest(&self, more: usize) -> bool {
        if self.depth + more >= DEPTH {
            self.reason.set(Failure::Depth);
            return false;
        }
        true
    }

    /// `n` bytes, a multiple of eight, or null.
    #[inline(always)]
    pub(super) unsafe fn alloc(&mut self, n: usize) -> *mut u8 {
        debug_assert!(n % 8 == 0);
        let p = self.cur;
        if self.lim.addr() - p.addr() < n {
            // SAFETY: the header is live.
            return unsafe { self.grow(n) };
        }
        // SAFETY: that much space is left.
        self.cur = unsafe { p.add(n) };
        p
    }
    #[cold]
    #[inline(never)]
    unsafe fn grow(&mut self, n: usize) -> *mut u8 {
        // SAFETY: the header is live, and the parser is its only user.
        unsafe {
            self.leave();
            let p = Header::grow(self.h, n, self.options().limit());
            self.cur = (*self.h).cur;
            self.lim = (*self.h).end;
            if p.is_null() {
                self.reason.set(Failure::Memory);
            }
            p
        }
    }

    /// Bytes from `p` to the end of the message, or a negative number.
    #[inline(always)]
    pub(super) fn left(&self, p: *const u8) -> isize {
        self.end.wrapping_sub(p.addr()) as isize
    }
    /// The share of the input before `p`, as how many times it fits the whole.
    pub(super) fn times_left(&self, p: *const u8) -> usize {
        self.total / (p.addr().wrapping_sub(self.origin).max(1)) + 1
    }
    /// Sets `limit` after `end` or `window` changed.
    #[inline(always)]
    pub(super) fn set_limit(&mut self) {
        let window = self.window;
        // The end may be anywhere. It is only used if it is before the window.
        let over = (self.end.wrapping_sub(window.addr()) as isize).min(0);
        self.limit = window.wrapping_offset(over);
    }
    /// Lets the next chain of handlers start at `p`.
    #[inline(always)]
    pub(super) fn open_window(&mut self, p: *const u8) {
        let left = self.safe.addr().wrapping_sub(p.addr());
        self.window = p.wrapping_add(left.min(WINDOW));
        self.set_limit();
    }
    /// Bytes from `q` to the end of the buffer, or a negative number.
    #[inline(always)]
    pub(super) fn bytes_from(&self, q: *const u8) -> isize {
        self.hard.addr().wrapping_sub(q.addr()) as isize
    }
    /// Whether bytes that end at `end` have some readable ones behind them.
    #[inline(always)]
    pub(super) fn is_padded(&self, end: *const u8) -> bool {
        end.addr() <= self.safe.addr()
    }
    pub(super) fn in_buffer(&self, p: *const u8) -> bool {
        p.addr() < self.safe.addr()
    }

    /// Whether `p` points into the present buffer. Bytes of two buffers may only
    /// look adjacent.
    pub(super) fn same_buffer(&self, p: *const u8) -> bool {
        (self.start..=self.hard.addr()).contains(&p.addr())
    }

    /// The bytes of `msg` and of the messages around it are not what an encoder
    /// may copy: they are not in one place, or not [canonical](super::canonical).
    ///
    /// **Invariant:** where the `src` of an open message is null, it is null in all
    /// messages around that one. The walk stops at the first null, so it takes time
    /// only once for each message.
    ///
    /// Example: field 2 has the type of its own message. `12 04 12 00 12 00` is a
    /// root R with a child C, which has a child G, twice.
    ///
    /// 1. The first `12 00` opens G. All three have a `src`.
    /// 2. The second one goes on with G. Its bytes are in two places now, so
    ///    `field::enter` makes its `src` null and detaches C. That clears C and R.
    /// 3. R is encoded field by field: `12 02 12 00`.
    ///
    /// Without detaching C, encoding R would copy its six bytes. No later call for G
    /// could repair that, because it returns at once.
    ///
    /// So whoever opens a child without a `src` detaches the parent. These do:
    /// `field::enter`, `map::odd_entry` and `extension::item` (twice). Two nodes are
    /// exempt, since they are never an open message: `entry`, and the holder of an
    /// extension. The tests `agrees_with_reflection` and
    /// `random_message_sets_are_stable` find a site that forgets it.
    #[cold]
    #[inline(never)]
    pub(super) unsafe fn detach(&mut self, msg: *mut Node) {
        // SAFETY: all open messages are live, the first `depth` frames too.
        unsafe {
            if (*msg).src.is_null() {
                return;
            }
            (*msg).src = ptr::null();
            for frame in self.stack[..self.depth].iter().rev() {
                let m = frame.assume_init_ref().msg;
                // `entry` never has a `src`. `msg` has no frame in any call so far.
                if m == self.entry || m == msg {
                    continue;
                }
                if (*m).src.is_null() {
                    break;
                }
                (*m).src = ptr::null();
            }
        }
    }
    /// A length and the position after it, or null when it is over `MAX_LEN`.
    #[inline(always)]
    pub(super) unsafe fn length(&mut self, q: *const u8, msg: *mut Node) -> (usize, *const u8) {
        // SAFETY: a length can be read at `q`.
        unsafe {
            let b = *q;
            if b < 128 {
                return (b as usize, q.add(1));
            }
            self.length_long(q, msg)
        }
    }
    #[inline(never)]
    unsafe fn length_long(&mut self, q: *const u8, msg: *mut Node) -> (usize, *const u8) {
        // SAFETY: as above.
        unsafe {
            let (n, r) = length(q);
            if !r.is_null() && r.offset_from(q) as usize != varint_len(n as u64) {
                self.detach(msg);
            }
            (n, r)
        }
    }
    /// Notes that `msg` ended without a required field. Its bytes must not be
    /// taken for a complete message later, nor those around it.
    #[cold]
    #[inline(never)]
    pub(super) unsafe fn note_incomplete(&mut self, msg: *mut Node, t: &'static Table) {
        // SAFETY: as in `detach`. The presence word was stored.
        unsafe {
            if t.complete(msg) {
                return;
            }
            self.incomplete = true;
            self.detach(msg);
        }
    }

    /// Part `i`. The caller knows that it exists.
    #[inline(always)]
    unsafe fn part(&self, i: usize) -> (*const u8, usize) {
        // SAFETY: by the contract of `Parts`.
        unsafe {
            match self.parts.get {
                Some(get) => get(self.parts.source, i),
                None => (Header::input(self.h), Header::input_len(self.h)),
            }
        }
    }
    /// The part with the byte at `offset`, which is inside the input.
    unsafe fn seek(&self, offset: usize) -> (Cursor, *const u8, usize) {
        // SAFETY: the cursor never passes a position that is still needed.
        unsafe { self.seek_from(self.cursor, offset) }
    }
    unsafe fn seek_from(&self, mut cursor: Cursor, offset: usize) -> (Cursor, *const u8, usize) {
        debug_assert!(cursor.start <= offset && offset < self.total);
        loop {
            // SAFETY: the parts up to the offset exist.
            let (bytes, len) = unsafe { self.part(cursor.part) };
            if offset - cursor.start < len {
                return (cursor, bytes, len);
            }
            cursor.start += len;
            cursor.part += 1;
        }
    }
    /// Copies `n` bytes of input from `offset` on, over any number of parts.
    unsafe fn gather(&self, mut offset: usize, mut n: usize, mut to: *mut u8) {
        if n == 0 {
            return;
        }
        // SAFETY: the caller checked that the input has these bytes.
        unsafe {
            let (mut cursor, mut bytes, mut len) = self.seek(offset);
            loop {
                let skip = offset - cursor.start;
                let k = n.min(len - skip);
                ptr::copy_nonoverlapping(bytes.wrapping_add(skip), to, k);
                n -= k;
                if n == 0 {
                    return;
                }
                to = to.add(k);
                offset += k;
                cursor.start += len;
                cursor.part += 1;
                (bytes, len) = self.part(cursor.part);
            }
        }
    }
    /// `n` bytes at `q` in one piece like [`take`](Self::take), with some more
    /// readable ones behind them.
    #[inline(always)]
    pub(super) unsafe fn take_padded(
        &mut self,
        q: *const u8,
        n: usize,
        msg: *mut Node,
    ) -> *const u8 {
        if n as isize <= self.safe.addr().wrapping_sub(q.addr()) as isize {
            return q;
        }
        // SAFETY: by the contract of `take`.
        unsafe { self.take_split(q, n, msg) }
    }
    /// `p` is at the end of the buffer, but not of the input. Goes on in the
    /// next one: the part itself where it is long, else a copy of the bytes
    /// around the end of a part. Returns the new `p`, or null. See the
    /// [module](self) for an example.
    #[cold]
    #[inline(never)]
    pub(super) unsafe fn refill(&mut self, p: *const u8, msg: *mut Node) -> *const u8 {
        // SAFETY: `p` is before `end`, which is inside the input.
        unsafe {
            let offset = p.addr().wrapping_sub(self.origin);
            let (cursor, bytes, len) = self.seek(offset);
            self.cursor = cursor;
            let skip = offset - cursor.start;
            let rest = len - skip;
            let new: *const u8;
            if rest > SLOP {
                new = bytes.add(skip);
                self.hard = new.add(rest);
                self.safe = self.hard.sub(SLOP);
            } else {
                // Up to a long part, and then so far into it that parsing can go
                // on there.
                let (mut n, mut i) = (rest, cursor.part);
                while n < JOIN && offset + n < self.total {
                    i += 1;
                    let next = self.part(i).1;
                    n += if next < SMALL { next } else { 2 * SLOP };
                    if next >= SMALL {
                        break;
                    }
                }
                let buffer = self.alloc(up8(n + SLACK));
                if buffer.is_null() {
                    return buffer;
                }
                self.gather(offset, n, buffer);
                buffer.add(n).write_bytes(0, SLACK);
                new = buffer;
                self.hard = new.add(n);
                let last = offset + n == self.total;
                self.safe = if last { self.hard } else { self.hard.sub(SLOP) };
            }
            let distance = new.addr().wrapping_sub(p.addr());
            self.start = new.addr();
            self.origin = self.origin.wrapping_add(distance);
            self.end = self.end.wrapping_add(distance);
            for frame in &mut self.stack[..self.depth] {
                let end = &mut frame.assume_init_mut().end;
                *end = end.wrapping_add(distance);
            }
            self.detach(msg);
            new
        }
    }
    /// The `n` bytes at `q` in one piece, or null. The caller checked that they
    /// are inside the message.
    #[inline(always)]
    pub(super) unsafe fn take(&mut self, q: *const u8, n: usize, msg: *mut Node) -> *const u8 {
        if n as isize <= self.hard.addr().wrapping_sub(q.addr()) as isize {
            return q;
        }
        // SAFETY: by the contract.
        unsafe { self.take_split(q, n, msg) }
    }
    #[cold]
    #[inline(never)]
    unsafe fn take_split(&mut self, q: *const u8, n: usize, msg: *mut Node) -> *const u8 {
        // SAFETY: by the contract of `take`.
        unsafe {
            let copy = self.alloc(up8(n.saturating_add(SLACK)));
            if !copy.is_null() {
                self.gather(q.addr().wrapping_sub(self.origin), n, copy);
                copy.add(n).write_bytes(0, SLACK);
                self.detach(msg);
            }
            copy
        }
    }

    /// The position after the unknown group `number`, whose fields start at `q`,
    /// or null. Reads byte by byte with its own cursor.
    #[cold]
    #[inline(never)]
    pub(super) unsafe fn skip_group(&self, q: *const u8, number: u32) -> *const u8 {
        // SAFETY: by the contract.
        unsafe { self.skip_group_from(self.cursor, q, number) }
    }
    unsafe fn skip_group_from(&self, cursor: Cursor, q: *const u8, number: u32) -> *const u8 {
        let offset = q.addr().wrapping_sub(self.origin);
        let stop = self.end.wrapping_sub(self.origin);
        let mut open = [0u32; DEPTH];
        let mut depth = 1;
        if !self.may_nest(0) || offset >= stop {
            return ptr::null();
        }
        open[0] = number;
        // SAFETY: the reader checks every byte against `stop`.
        unsafe {
            let (cursor, bytes, len) = self.seek_from(cursor, offset);
            let mut r = Reader {
                cx: self,
                cursor,
                bytes,
                len,
                offset,
                stop,
            };
            while depth > 0 {
                let Some(tag) = r.varint() else {
                    return ptr::null();
                };
                let number = (tag >> 3) as u32;
                if tag > u32::MAX as u64 || number == 0 {
                    return ptr::null();
                }
                let skipped = match tag & 7 {
                    0 => r.varint().map(|_| ()),
                    1 => r.skip(8),
                    2 => r
                        .varint()
                        .filter(|&n| n <= super::MAX_LEN as u64)
                        .and_then(|n| r.skip(n as usize)),
                    3 if self.may_nest(depth) => {
                        open[depth] = number;
                        depth += 1;
                        Some(())
                    }
                    4 if open[depth - 1] == number => {
                        depth -= 1;
                        Some(())
                    }
                    5 => r.skip(4),
                    _ => None,
                };
                if skipped.is_none() {
                    return ptr::null();
                }
            }
            q.wrapping_add(r.offset - offset)
        }
    }

    /// Looks through the item of a MessageSet whose fields start at `q`. Null when
    /// it does not end.
    pub(super) unsafe fn scan_item(&self, q: *const u8) -> Item {
        let offset = q.addr().wrapping_sub(self.origin);
        let stop = self.end.wrapping_sub(self.origin);
        let mut item = Item {
            number: None,
            body: None,
            end: ptr::null(),
        };
        if offset >= stop {
            return item;
        }
        let at = |to: usize| q.wrapping_add(to - offset);
        // SAFETY: as in `skip_group`.
        unsafe {
            let (cursor, bytes, len) = self.seek(offset);
            let mut r = Reader {
                cx: self,
                cursor,
                bytes,
                len,
                offset,
                stop,
            };
            while let Some(tag) = r.varint() {
                let skipped = match tag {
                    0x0c => {
                        item.end = at(r.offset);
                        return item;
                    }
                    0x10 => r.varint().map(|v| {
                        item.number.get_or_insert(v as u32);
                    }),
                    0x1a => {
                        let n = r.varint().filter(|&n| n <= super::MAX_LEN as u64);
                        n.and_then(|n| {
                            item.body.get_or_insert((at(r.offset), n as usize));
                            r.skip(n as usize)
                        })
                    }
                    _ if tag >> 3 == 0 || tag > u32::MAX as u64 => None,
                    _ => match tag & 7 {
                        0 => r.varint().map(|_| ()),
                        1 => r.skip(8),
                        2 => r
                            .varint()
                            .filter(|&n| n <= super::MAX_LEN as u64)
                            .and_then(|n| r.skip(n as usize)),
                        3 => {
                            let number = (tag >> 3) as u32;
                            let end = self.skip_group_from(r.cursor, at(r.offset), number);
                            let n = end.addr().wrapping_sub(at(r.offset).addr());
                            if end.is_null() { None } else { r.skip(n) }
                        }
                        5 => r.skip(4),
                        _ => None,
                    },
                };
                if skipped.is_none() {
                    break;
                }
            }
        }
        item
    }
}
/// What an item of a MessageSet has. Only the first number and body count.
pub(super) struct Item {
    pub(super) number: Option<u32>,
    pub(super) body: Option<(*const u8, usize)>,
    pub(super) end: *const u8,
}

/// Reads input that may be split anywhere.
struct Reader<'a> {
    cx: &'a Context,
    cursor: Cursor,
    bytes: *const u8,
    len: usize,
    offset: usize,
    stop: usize,
}
impl Reader<'_> {
    #[inline(always)]
    unsafe fn byte(&mut self) -> Option<u8> {
        if self.offset >= self.stop {
            return None;
        }
        // SAFETY: `stop` is inside the input, so the part exists.
        unsafe {
            while self.offset - self.cursor.start >= self.len {
                self.cursor.start += self.len;
                self.cursor.part += 1;
                (self.bytes, self.len) = self.cx.part(self.cursor.part);
            }
            let b = *self.bytes.add(self.offset - self.cursor.start);
            self.offset += 1;
            Some(b)
        }
    }
    #[inline(always)]
    unsafe fn varint(&mut self) -> Option<u64> {
        let mut v = 0;
        for shift in 0..10 {
            // SAFETY: as in `byte`.
            let b = unsafe { self.byte()? };
            // Bits past the 64th are dropped.
            v |= ((b & 127) as u64) << (7 * shift);
            if b < 128 {
                return Some(v);
            }
        }
        None
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.offset = self.offset.checked_add(n).filter(|&to| to <= self.stop)?;
        Some(())
    }
}

/// The tag of a run, for lists: the bytes at `p` up to `q`, if there are at most
/// two. Otherwise 0, which no field has.
#[inline(always)]
pub(super) unsafe fn run_tag(p: *const u8, q: *const u8) -> u16 {
    // SAFETY: a tag starts at `p`.
    unsafe {
        match q.addr() - p.addr() {
            1 => *p as u16,
            2 => super::scan::load16(p),
            _ => 0,
        }
    }
}
/// The bit of a field below 63.
#[inline(always)]
pub(super) fn index_of(t: &'static Table, f: &'static Field) -> usize {
    (ptr::from_ref(f).addr() - t.fields.as_ptr().addr()) / size_of::<Field>()
}
