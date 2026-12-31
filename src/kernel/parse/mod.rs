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
use super::block::{Block, Header, up8};
use super::node::{Node, clear_node};
use super::table::Table;
use super::{Failure, MAX_LEN, copy};
use context::{Context, Parts};
use std::ptr::NonNull;

pub(super) mod context;
mod engine;
pub mod field;
pub mod scan;

/// From this size on it is faster to keep an owned input than to copy it.
pub const PIN_FROM: usize = 16 << 10;

/// How to parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Options {
    /// Most bytes that the message may hold. `None` is [`default_budget`].
    pub budget: Option<usize>,
    /// Accept messages without some of their required fields.
    pub partial: bool,
}

/// The memory limit without a choice: 64 MiB and 64 times the input. A message
/// of two bytes can describe a large empty struct, so honest input needs some
/// of this. Input of 4 MiB can hold 320 MiB at most.
pub const fn default_budget(input: usize) -> usize {
    (64usize << 20).saturating_add(input.saturating_mul(64))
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
        let h = new_block(t, wire.len(), wire.len(), 0, options)?;
        let input = Header::input(h);
        input.copy_from_nonoverlapping(wire.as_ptr(), wire.len());
        copied(t, h, options)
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
        let h = new_block(t, total, total, 0, options)?;
        let mut to = Header::input(h);
        for part in parts {
            to.copy_from_nonoverlapping(part.as_ptr(), part.len());
            to = to.add(part.len());
        }
        copied(t, h, options)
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
        let h = new_block(t, total, 0, Header::keep_size::<S>(), options)?;
        let source = Header::keep(h, source);
        let parts = Parts::new(source.cast(), part::<S>);
        let mut cx = Context::new(h, parts, total, budget(total, options));
        run(&mut cx, t, options)
    }
}

fn budget(input: usize, options: Options) -> usize {
    options.budget.unwrap_or(default_budget(input))
}
/// A block with an empty root of type `t`.
#[inline(always)]
unsafe fn new_block(
    t: &'static Table,
    total: usize,
    copied: usize,
    extra: usize,
    options: Options,
) -> Result<*mut Header, Failure> {
    if total > MAX_LEN {
        return Err(Failure::Malformed);
    }
    let room = t.hints.parse_room(total) + extra;
    let mut limit = budget(total, options);
    // SAFETY: the root is made empty before anyone reads it.
    unsafe {
        let size = t.size as usize;
        if up8(size + copied + room) > limit {
            // Start small. The parser takes what is left, if it needs that.
            limit = limit.saturating_sub(size + copied + extra);
            if limit == 0 {
                return Err(Failure::Memory);
            }
        }
        let h = Header::block(size, copied, room.min(limit).max(extra) & !7);
        if h.is_null() {
            return Err(Failure::Memory);
        }
        clear_node(Header::root(h), t.words);
        Ok(h)
    }
}
#[inline(always)]
unsafe fn copied(t: &'static Table, h: *mut Header, options: Options) -> Result<Block, Failure> {
    // SAFETY: the input is in place, with zeroes behind it.
    unsafe {
        let len = Header::input_len(h);
        let input = Header::input(h);
        let root = Header::root(h);
        (*root).src = input;
        (*root).src_len = len as u32;
        let limit = budget(len, options);
        let mut cx = Context::copied(h, input, len, limit);
        run(&mut cx, t, options)
    }
}
#[inline(always)]
unsafe fn run(cx: &mut Context, t: &'static Table, options: Options) -> Result<Block, Failure> {
    // SAFETY: the block is fresh and owned here. It is freed when parsing
    // fails, and nothing else refers to it.
    unsafe {
        let h = cx.block();
        let root: *mut Node = Header::root(h);
        let ok = engine::run(cx, root, t);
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

/// Which engine this build uses, for reports and tests.
pub const TAIL_CALLS: bool = cfg!(pbrs_tail_calls);
#[cfg(test)]
pub(super) use engine::force::each as engine_each;
