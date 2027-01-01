//! Wire bytes to a message.
//!
//! The parser is driven by the [`Table`]. There is one small function per kind
//! of field, and each looks up the next tag and goes on with its handler. Two
//! engines are made from the same source:
//!
//! - **tail:** a handler jumps to the next one. Optimized builds for x86-64
//!   and AArch64 use it (`cfg(pbrs_tail_calls)`, set by the build script). Rust
//!   does not promise that such a call becomes a jump, so nothing depends on
//!   it: after `context::WINDOW` input bytes the chain returns.
//!   `scripts/check-kernel-jumps.sh` checks that they are jumps.
//! - **loop:** a handler returns to a loop. Used everywhere else: in debug
//!   builds, under sanitizers and Miri, on 32-bit targets and wasm.
//!
//! # Input
//!
//! | Function | Input | Memory |
//! |---|---|---|
//! | [`parse`] | one slice | copied into the message's block |
//! | [`parse_parts`] | several slices | joined in the message's block |
//! | [`parse_pinned`] | an owner of one or more slices | kept as it is |
//!
//! Strings point into the input in all three. Below [`PIN_FROM`] bytes a copy
//! costs less than keeping the owner. Pinned input is parsed in place, except
//! around the ends of its parts: those bytes are joined in the message's memory.
//! The work is linear in bytes and parts, however small the parts are.
//!
//! # Limits
//!
//! Hostile input can only fail. Messages nest up to [`DEPTH`](super::DEPTH),
//! and [`Options::budget`] bounds the memory of the message.
use super::block::{Block, HEADER, Header, SLACK, copy_exact};
use super::extension::Registry;
use super::node::{Node, clear_node};
use super::table::Table;
use super::{Failure, MAX_LEN, copy};
use context::{Context, Parts};
use std::mem::MaybeUninit;
use std::ptr::NonNull;

mod canonical;
pub(super) mod context;
mod engine;
mod extension;
pub mod field;
mod map;
pub mod scan;
mod strings;

/// From this size on it is faster to keep an owned input than to copy it.
pub const PIN_FROM: usize = 16 << 10;

/// How to parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Options {
    /// Most bytes that the message may hold. `None` is no limit, as in upb: two
    /// bytes of input can make an empty message, so the most is half the input
    /// times the size of the largest message type.
    pub budget: Option<usize>,
    /// Accept messages without some of their required fields.
    pub partial: bool,
    /// Extensions to look for. Without it they stay unknown fields.
    pub registry: Option<&'static Registry>,
}

impl Options {
    /// The budget, or `usize::MAX`. A header counts up to 32 GiB.
    fn limit(&self) -> usize {
        const MOST: usize = (u32::MAX as usize).saturating_mul(8);
        self.budget.map_or(usize::MAX, |limit| limit.min(MOST))
    }
}

/// Input that a message can keep.
///
/// # Safety
/// The parts and their bytes never change. They stay at the same address when
/// the value moves, until it is dropped.
pub unsafe trait Source: Send + Sync + 'static {
    /// Number of parts.
    fn parts(&self) -> usize;
    /// Part `i`. It may be empty.
    fn part(&self, i: usize) -> &[u8];
}
// SAFETY: immutable shared bytes. Moving the handle does not move them.
unsafe impl Source for bytes::Bytes {
    fn parts(&self) -> usize {
        1
    }
    fn part(&self, _: usize) -> &[u8] {
        self
    }
}
// SAFETY: as above. Nobody can change the vector through a shared reference.
unsafe impl Source for Vec<bytes::Bytes> {
    fn parts(&self) -> usize {
        self.len()
    }
    fn part(&self, i: usize) -> &[u8] {
        &self[i]
    }
}

/// Parses one slice.
#[inline(never)]
pub fn parse(t: &'static Table, wire: &[u8], options: Options) -> Result<Block, Failure> {
    // SAFETY: `new_block` left space for `wire`.
    unsafe {
        let new = new_block(t, wire.len(), wire.len(), 0, &options)?;
        new.input
            .copy_from_nonoverlapping(wire.as_ptr(), wire.len());
        copied(t, new, wire.len(), &options)
    }
}

/// Parses the slices as if they were one. They may be empty.
pub fn parse_parts(t: &'static Table, parts: &[&[u8]], options: Options) -> Result<Block, Failure> {
    let total = parts
        .iter()
        .try_fold(0, |n: usize, part| n.checked_add(part.len()));
    let total = total.ok_or(Failure::Malformed)?;
    // SAFETY: `new_block` left space for the sum of all lengths.
    unsafe {
        let new = new_block(t, total, total, 0, &options)?;
        let mut to = new.input;
        for part in parts {
            to.copy_from_nonoverlapping(part.as_ptr(), part.len());
            to = to.add(part.len());
        }
        copied(t, new, total, &options)
    }
}

/// Parses `source` in place. The message keeps it until it is freed, so a small
/// string can keep a large input alive.
pub fn parse_pinned<S: Source>(
    t: &'static Table,
    source: S,
    options: Options,
) -> Result<Block, Failure> {
    let mut lengths = (0..source.parts()).map(|i| source.part(i).len());
    let total = lengths.try_fold(0usize, |n, len| n.checked_add(len));
    let total = total.ok_or(Failure::Malformed)?;
    unsafe fn part<S: Source>(source: *const u8, i: usize) -> (*const u8, usize) {
        // SAFETY: `source` is the `S` below, which the block keeps.
        let part = unsafe { (*source.cast::<S>()).part(i) };
        (part.as_ptr(), part.len())
    }
    // SAFETY: `new_block` left space for the record. The source goes away with
    // the block, after everything that points into it.
    unsafe {
        let mut new = new_block(t, total, 0, Header::keep_size::<S>(), &options)?;
        let source = Header::keep(new.h, source);
        new.cur = (*new.h).cur;
        let parts = Parts::new(source.cast(), part::<S>);
        let mut cx = Context::new(&new, parts, total, t);
        run(&mut cx, t, &options)
    }
}

/// A fresh block, with a copy of what its header says. Reading that back right
/// after it was written would stall.
struct New {
    h: *mut Header,
    cur: *mut u8,
    lim: *mut u8,
    input: *mut u8,
    options: *const Options,
}
/// The space after the root when the budget is a small one. The parser takes
/// what is left, if it needs that.
#[cold]
fn small_room(fixed: usize, room: usize, extra: usize, budget: usize) -> Result<usize, Failure> {
    match budget.saturating_sub(fixed) {
        0 => Err(Failure::Memory),
        left => Ok(room.min(left).max(extra) & !7),
    }
}
/// A block with an empty root of type `t`.
#[inline(always)]
unsafe fn new_block(
    t: &'static Table,
    total: usize,
    copied: usize,
    extra: usize,
    options: &Options,
) -> Result<New, Failure> {
    if total > MAX_LEN {
        return Err(Failure::Malformed);
    }
    let mut room = t.hints.parse_room(total) + extra;
    let size = t.size as usize;
    if let Some(budget) = options.budget {
        room = small_room(size + copied + extra, room, extra, budget)?;
    }
    // SAFETY: the root is made empty before anyone reads it.
    unsafe {
        let (h, lim) = Header::block_and_end(size, copied, room);
        if h.is_null() {
            return Err(Failure::Memory);
        }
        let new = New {
            h,
            cur: Header::root(h).cast::<u8>().add(size),
            lim,
            input: lim,
            options,
        };
        clear_node(Header::root(h), t.words);
        Ok(new)
    }
}
#[inline(always)]
unsafe fn copied(
    t: &'static Table,
    new: New,
    len: usize,
    options: &Options,
) -> Result<Block, Failure> {
    // SAFETY: the input is in place, with zeroes behind it.
    unsafe {
        let root = Header::root(new.h);
        (*root).src = new.input;
        (*root).src_len = len as u32;
        let mut cx = Context::copied(&new, len, t);
        run(&mut cx, t, options)
    }
}
#[inline(always)]
unsafe fn run(cx: &mut Context, t: &'static Table, options: &Options) -> Result<Block, Failure> {
    // SAFETY: the block is fresh and owned here. It is freed when parsing
    // fails, and nothing else refers to it.
    unsafe {
        let h = cx.block();
        let root: *mut Node = Header::root(h);
        let ok = engine::run(cx) && map::finish(cx);
        cx.leave();
        let failure = if !ok {
            cx.failure()
        } else if cx.incomplete && !options.partial && !copy::complete(root, t) {
            Failure::Incomplete
        } else {
            t.hints.learn_parse(h, t.size as usize, cx.total());
            return Ok(NonNull::new_unchecked(h));
        };
        Header::free(h);
        Err(failure)
    }
}

/// Longest input that [`check`] takes.
pub(super) const TINY: usize = 16;
/// Enough for the first block of most types, and for some children.
const SCRATCH: usize = 1024;
// Larger input could make a map index, which `free_later` does not free.
const _: () = assert!(TINY <= 2 * crate::kernel::map::SMALL);
#[repr(C, align(16))]
struct Scratch([MaybeUninit<u8>; SCRATCH]);

/// Parses `wire` in memory of this function and forgets the message. True when
/// the input is valid and what an encoder may copy. `also` can look at the message.
///
/// False when the message has to be built, for a large type too.
#[inline(never)]
pub(super) fn check(
    t: &'static Table,
    wire: &[u8],
    partial: bool,
    also: impl FnOnce(*const Node) -> bool,
) -> Result<bool, Failure> {
    let size = t.size as usize;
    if wire.len() > TINY || HEADER + size + TINY + 2 * SLACK > SCRATCH {
        return Ok(false);
    }
    let options = &Options {
        partial,
        ..Options::default()
    };
    let mut scratch = Scratch([const { MaybeUninit::uninit() }; SCRATCH]);
    // SAFETY: the block fits, as checked above, and only this function has it.
    // All that the parser adds is freed before the block goes away.
    unsafe {
        let p = scratch.0.as_mut_ptr().cast::<u8>();
        let (h, lim) = Header::place(p, SCRATCH, size, wire.len());
        let root = Header::root(h);
        let cur = root.cast::<u8>().add(size);
        let new = New {
            h,
            cur,
            lim,
            input: lim,
            options,
        };
        clear_node(root, t.words);
        copy_exact(wire.as_ptr(), lim, wire.len());
        (*root).src = lim;
        (*root).src_len = wire.len() as u32;
        let mut cx = Context::copied(&new, wire.len(), t);
        let ok = engine::run(&mut cx) && map::finish(&mut cx);
        cx.leave();
        let result = if !ok {
            Err(cx.failure())
        } else if cx.incomplete && !partial && !copy::complete(root, t) {
            Err(Failure::Incomplete)
        } else if !also(root) {
            Err(Failure::Malformed)
        } else {
            Ok(!(*root).src.is_null())
        };
        Header::free_later(h);
        result
    }
}

/// Which engine this build uses, for reports and tests.
pub const TAIL_CALLS: bool = cfg!(pbrs_tail_calls);
#[cfg(any(test, fuzzing))]
pub(super) use engine::force::each as engine_each;
