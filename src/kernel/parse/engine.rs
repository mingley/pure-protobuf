//! One function per kind of field. See [`parse`](super) for the two engines.
//!
//! # Registers
//!
//! A handler has six arguments, which all stay in registers: the context, the
//! start of the tag, the open message, its first presence word, its table and
//! the entry of the field. The word goes back to memory when another message is
//! opened and before any shared function is called.
//!
//! Handlers return one plain pointer: a position, or one of the codes below.
//! With a pair, LLVM keeps ordinary calls instead of jumps.
//!
//! # A message, step by step
//!
//! A type has a string as field 1, at offset 32, and an `int32` as field 2, at
//! offset 48. The input `0a 02 68 69 10 96 01` is at address 1000. So the message
//! ends at 1007, and `limit` is 1007 too.
//!
//! | `p` | `has` | `dispatch` finds | and then |
//! |---|---|---|---|
//! | 1000 | 0 | `first[0x0a >> 3]`: tag `0a`, `Str`, offset 32, bit 0 | `HANDLERS[1]` is `text`: stores pointer 1002 and length 2 |
//! | 1004 | 1 | `first[0x10 >> 3]`: tag `10`, `V32`, offset 48, bit 1 | `HANDLERS[3]` is `number`: stores 150 |
//! | 1007 | 3 | `p` is at the limit | `finish` stores `has` and returns `DONE` |
//!
//! The index in `HANDLERS` is the kind of the entry, plus `Entry::ONEOF` or
//! `Entry::IMPLICIT`. A byte of 128 or more starts a longer tag. Its entry in
//! `first` is empty, so `dispatch` looks in `second`, and adds 64 to the index. A
//! tag that differs from the one in the entry goes to `slow`. So does the byte 0:
//! it equals the tag of an empty entry, whose kind is `Slow`.
//!
//! # The chain and the loop
//!
//! Each handler ends with a call of the next one, through
//! `next` in the same message or `switch` in another one. In the tail engine
//! these calls are jumps. `parse` sees a result only when the chain stops:
//!
//! - `BAD`: a handler or a shared function failed. `Context::failure` says why.
//! - `DONE`: the root ended.
//! - `MORE`: `p` passed `limit`, but the message goes on. Either the window is
//!   full or the buffer is at its end. `edge` stored the state, and `parse`
//!   starts a new chain from `Context::at`.
//!
//! In the loop engine `next` returns `p` to `parse`, which finds the next handler.
//! What was in registers goes through the context: `has` after each field, `msg`
//! and `table` when `switch` changed them. All else is the same code.
//!
//! # What breaks easily
//!
//! - While a handler runs, `(*msg).has` is old. Store the word before a call that
//!   may read or change it, and go on with `(*msg).has` after that. See `run`. The
//!   test `agrees_with_reflection` crashes when one of these stores is missing.
//! - A seventh argument, a result of two words or a value to drop after the last
//!   call turns a jump into a call. Nothing fails then, it is only slower. Run
//!   `scripts/check-kernel-jumps.sh`.
//!
//! Tests run each engine of their build, and without optimization that is only the
//! loop. `CARGO_PROFILE_TEST_OPT_LEVEL=1` adds the others.
//!
//! # Safety
//!
//! `p` is below `Context::limit`, so everything that a handler reads without a
//! test lies in the buffer (see [`context`](super::context)). `msg` is an open
//! node of type `t`, and `e` is an entry of `t` for the tag at `p`.
use super::super::DEPTH;
use super::super::list::{RUN_HEAD, RUN_MIN};
use super::super::node::{List, Node, Str, at};
use super::super::table::{Entry, Field, Kind, Table};
use super::context::{Context, Frame, GROUP};
use super::field::{Slow, close_group, open_list, scalars, slow_tag, store_varint, string, value};
use super::scan::{Base, Cpu, LOWS, is_short_ascii, load16, load32, load64, varint8};
use super::strings::strings;
use std::ptr::{null, without_provenance};

type Handler =
    unsafe fn(&mut Context, *const u8, *mut Node, u64, &'static Table, Entry) -> *const u8;

/// Malformed input, or no memory.
const BAD: *const u8 = null();
/// The root message ended.
const DONE: *const u8 = without_provenance(1);
/// Start again from `Context::at`.
const MORE: *const u8 = without_provenance(2);

/// Elements in the first array of a list.
const FIRST: usize = 4;

/// The end of a buffer or a window, or a field that runs past its message.
#[cold]
#[inline(never)]
unsafe fn edge(
    cx: &mut Context,
    p: *const u8,
    msg: *mut Node,
    has: u64,
    t: &'static Table,
    _: Entry,
) -> *const u8 {
    if cx.left(p) < 0 {
        return BAD;
    }
    // SAFETY: see the module.
    unsafe {
        (*msg).has = has;
        cx.at = if cx.in_buffer(p) {
            p
        } else {
            cx.refill(p, msg)
        };
        cx.msg = msg;
        cx.table = t;
    }
    if cx.at.is_null() { BAD } else { MORE }
}

/// Makes `m` the open message, whose bytes start at `q`. The first presence word
/// is in a register, and is stored later. No type here has more words.
#[inline(always)]
unsafe fn open(m: *mut Node, q: *const u8, len: u32, group: u32) {
    // SAFETY: `m` is fresh memory for a node.
    unsafe {
        (*m).src = q;
        (*m).src_len = len;
        (*m).state = group;
    }
}

/// Whether the string after the tag at `p` could start an undivided run. Looks at
/// the last string of the shortest one only.
#[inline(always)]
unsafe fn looks_like_run(cx: &Context, p: *const u8, len: usize) -> bool {
    let last = p.wrapping_add((RUN_MIN - 1) * (len + RUN_HEAD));
    // SAFETY: a tag and a length can be read there if a field can start there.
    cx.left(last) > 0 && cx.in_buffer(last) && unsafe { load16(last) == load16(p) }
}

macro_rules! engine { ($name:ident, $cpu:ty, $tail:literal, $(#[$feature:meta])?) => {
pub(super) mod $name {
    use super::*;

    /// By [`Entry::handler`], and 64 more for two-byte tags.
    static HANDLERS: [Handler; 128] = {
        let mut h: [Handler; 128] = [slow; 128];
        macro_rules! singular { ($two:literal, $one:literal) => {{
            const O: usize = $two as usize * 64 + $one as usize * Entry::ONEOF as usize;
            h[O + Kind::Str as usize] = text::<true, $two, $one>;
            h[O + Kind::Bytes as usize] = text::<false, $two, $one>;
            h[O + Kind::Enum as usize] = number::<{ Kind::Enum as u8 }, $two, $one, false>;
            h[O + Kind::V32 as usize] = number::<{ Kind::V32 as u8 }, $two, $one, false>;
            h[O + Kind::V64 as usize] = number::<{ Kind::V64 as u8 }, $two, $one, false>;
            h[O + Kind::Bool as usize] = number::<{ Kind::Bool as u8 }, $two, $one, false>;
            h[O + Kind::Z32 as usize] = number::<{ Kind::Z32 as u8 }, $two, $one, false>;
            h[O + Kind::Z64 as usize] = number::<{ Kind::Z64 as u8 }, $two, $one, false>;
            h[O + Kind::F32 as usize] = fixed::<false, $two, $one, false>;
            h[O + Kind::F64 as usize] = fixed::<true, $two, $one, false>;
            h[O + Kind::Msg as usize] = message::<false, false, $two, $one>;
            h[O + Kind::Group as usize] = message::<false, true, $two, $one>;
        }}}
        singular!(false, false);
        singular!(true, false);
        singular!(false, true);
        singular!(true, true);
        macro_rules! others { ($two:literal) => {{
            const O: usize = $two as usize * 64;
            h[O + Kind::Msgs as usize] = message::<true, false, $two, false>;
            h[O + Kind::Groups as usize] = message::<true, true, $two, false>;
            h[O + Kind::EndGroup as usize] = end_group::<$two>;
            h[O + Kind::Strs as usize] = text_list::<true, $two>;
            h[O + Kind::BytesList as usize] = text_list::<false, $two>;
            h[O + Kind::Scalars as usize] = scalar_list::<$two>;
            h[O + Kind::Wide as usize] = wide::<$two>;
            const I: usize = O + Entry::IMPLICIT as usize;
            h[I + Kind::V32 as usize] = number::<{ Kind::V32 as u8 }, $two, false, true>;
            h[I + Kind::V64 as usize] = number::<{ Kind::V64 as u8 }, $two, false, true>;
            h[I + Kind::Bool as usize] = number::<{ Kind::Bool as u8 }, $two, false, true>;
            h[I + Kind::Z32 as usize] = number::<{ Kind::Z32 as u8 }, $two, false, true>;
            h[I + Kind::Z64 as usize] = number::<{ Kind::Z64 as u8 }, $two, false, true>;
            h[I + Kind::F32 as usize] = fixed::<false, $two, false, true>;
            h[I + Kind::F64 as usize] = fixed::<true, $two, false, true>;
        }}}
        others!(false);
        others!(true);
        h
    };

    /// Goes on at `p` in the same message.
    #[inline(always)]
    unsafe fn next(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            if $tail {
                return dispatch(cx, p, msg, has, t);
            }
            cx.has = has;
            p
        }
    }
    /// Goes on at `p` in another message.
    #[inline(always)]
    unsafe fn switch(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            if !$tail {
                cx.msg = msg;
                cx.table = t;
            }
            next(cx, p, msg, has, t)
        }
    }
    #[inline(always)]
    unsafe fn dispatch(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table,
    ) -> *const u8 {
        // SAFETY: see the module. A handler index is below 64.
        unsafe {
            if p >= cx.limit {
                return finish(cx, p, msg, has, t, Entry::EMPTY);
            }
            let b = *p;
            let e = t.one_byte(b);
            if e.tag() as u8 == b {
                return HANDLERS.get_unchecked(e.handler())(cx, p, msg, has, t, e);
            }
            let w = load16(p);
            let e = t.two_byte(w);
            if e.tag() != w {
                return slow(cx, p, msg, has, t, e);
            }
            HANDLERS.get_unchecked(64 + e.handler())(cx, p, msg, has, t, e)
        }
    }

    /// `p` is not below the limit: the end of a message, or what [`edge`] handles.
    $(#[$feature])?
    #[inline(never)]
    unsafe fn finish(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            if p.addr() != cx.end {
                return edge(cx, p, msg, has, t, e);
            }
            (*msg).has = has;
            if !t.surely_complete(has) {
                cx.note_incomplete(msg, t);
            }
            if cx.depth == 0 {
                return DONE;
            }
            if (*msg).state & GROUP != 0 {
                return BAD;
            }
            pop(cx, p)
        }
    }
    /// Goes back to the parent. The end is set even where it did not change: a
    /// group has that of its parent.
    #[inline(always)]
    unsafe fn pop(cx: &mut Context, p: *const u8) -> *const u8 {
        // SAFETY: the frame was written when the child was opened.
        unsafe {
            cx.depth -= 1;
            let parent = cx.stack.get_unchecked(cx.depth).assume_init();
            cx.end = parent.end;
            cx.set_limit();
            switch(cx, p, parent.msg, (*parent.msg).has, parent.table)
        }
    }

    /// Goes on after a singular field that is stored. If it was there before, or
    /// another member of its oneof was, or it is `odd`, then the message is not in
    /// the encoder's form.
    #[inline(always)]
    unsafe fn stored<const ONE: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
        odd: bool,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let new = has | 1 << e.bit();
            if odd || has & 1 << e.bit() != 0 || ONE && has & others(t, e) != 0 {
                let new = if ONE { new & !others(t, e) } else { new };
                return detached(cx, p, msg, new, t, Entry::EMPTY);
            }
            next(cx, p, msg, new, t)
        }
    }
    #[inline(always)]
    unsafe fn others(t: &'static Table, e: Entry) -> u64 {
        // SAFETY: the bit of an entry is the index of its field.
        unsafe { t.fields.get_unchecked(e.bit() as usize) }.others
    }
    #[cold]
    #[inline(never)]
    unsafe fn detached(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, _: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            cx.detach(msg);
            next(cx, p, msg, has, t)
        }
    }

    /// A singular field of any form.
    #[inline(never)]
    unsafe fn any(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let q = p.add(if *p < 128 { 1 } else { 2 });
            wide_field(cx, p, q, msg, has, t, t.fields.get_unchecked(e.bit() as usize))
        }
    }

    $(#[$feature])?
    unsafe fn fixed<const WIDE: bool, const TWO: bool, const ONE: bool, const IMPLICIT: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let q = p.add(1 + TWO as usize);
            if WIDE {
                let v = load64(q);
                at::<u64>(msg, e.offset() as u32).write(v);
                stored::<ONE>(cx, q.add(8), msg, has, t, e, IMPLICIT && v == 0)
            } else {
                let v = load32(q);
                at::<u32>(msg, e.offset() as u32).write(v);
                stored::<ONE>(cx, q.add(4), msg, has, t, e, IMPLICIT && v == 0)
            }
        }
    }

    #[inline(always)]
    fn kind<const K: u8>() -> Kind {
        const { [Kind::V32, Kind::V64, Kind::Bool, Kind::F32, Kind::F64, Kind::Z32, Kind::Z64,
            Kind::Enum][K as usize - Kind::V32 as usize] }
    }
    /// Varints of up to eight bytes in the shortest form. There is one computation
    /// for all lengths instead of a branch. One byte stays a branch where that is
    /// nearly always right (bool), or where packing the bits is not one
    /// instruction.
    ///
    /// The test for the form comes last and uses only the end of the value. With
    /// more to remember, all handlers would have to save registers.
    $(#[$feature])?
    unsafe fn number<const K: u8, const TWO: bool, const ONE: bool, const IMPLICIT: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let q = p.add(1 + TWO as usize);
            let place = at::<u8>(msg, e.offset() as u32);
            if K == Kind::Bool as u8 {
                let v = *q;
                if v > 1 {
                    return any(cx, p, msg, has, t, e);
                }
                place.write(v);
                return stored::<ONE>(cx, q.add(1), msg, has, t, e, IMPLICIT && v == 0);
            }
            let (v, last);
            if !<$cpu>::FAST && *q < 128 {
                (v, last) = (*q as u64, q);
            } else {
                let Some((value, n)) = varint8::<$cpu>(q, t.tops, t.lows) else {
                    return number_long::<K, TWO, ONE>(cx, p, msg, has, t, e);
                };
                (v, last) = (value, q.add(n));
                // Large: the upper bits are dropped, or it is a `uint32`.
                let large = K != Kind::V64 as u8 && K != Kind::Z64 as u8 && v > i32::MAX as u64;
                if large {
                    return number_large::<K, TWO, ONE>(cx, p, msg, has, t, e);
                }
            }
            if K == Kind::Enum as u8 {
                let f = t.fields.get_unchecked(e.bit() as usize);
                if !f.enum_values().contains(v as i32) {
                    return any(cx, p, msg, has, t, e);
                }
            }
            store_varint(kind::<K>(), place, v);
            // A last byte of 0 adds nothing, unless it is the only one.
            if *last == 0 {
                return zero::<ONE, IMPLICIT>(cx, last, msg, has, t, e);
            }
            stored::<ONE>(cx, last.add(1), msg, has, t, e, false)
        }
    }
    /// Goes on after a stored number that ends with the byte 0, at `p`. The one
    /// before it is from the tag or from a number that is too long.
    #[inline(never)]
    unsafe fn zero<const ONE: bool, const IMPLICIT: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let odd = IMPLICIT || *p.sub(1) >= 128;
            stored::<ONE>(cx, p.add(1), msg, has, t, e, odd)
        }
    }
    /// Nine and ten bytes: negative numbers. All that is not in the shortest form,
    /// or not valid, goes on to `any`.
    $(#[$feature])?
    #[inline(never)]
    unsafe fn number_long<const K: u8, const TWO: bool, const ONE: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let q = p.add(1 + TWO as usize);
            let place = at::<u8>(msg, e.offset() as u32);
            if K == Kind::V32 as u8 {
                // The upper half is all ones, which shows from the fifth byte on.
                let ones = load64(q.add(2)) >> 16 | 7 == 0x01ff_ffff_ffff;
                if ones && e.is_signed() {
                    place.cast::<u32>().write(<$cpu>::gather(load64(q), t.lows) as u32);
                    return stored::<ONE>(cx, q.add(10), msg, has, t, e, false);
                }
            }
            if K == Kind::V64 as u8 || K == Kind::Z64 as u8 {
                let last = load16(q.add(8));
                let v = <$cpu>::gather(load64(q), t.lows) | (last as u64 & 127) << 56;
                if last & 0xff80 == 0x0180 {
                    store_varint(kind::<K>(), place, v | 1 << 63);
                    return stored::<ONE>(cx, q.add(10), msg, has, t, e, false);
                }
                if matches!(last as u8, 1..128) {
                    store_varint(kind::<K>(), place, v);
                    return stored::<ONE>(cx, q.add(9), msg, has, t, e, false);
                }
            }
            any(cx, p, msg, has, t, e)
        }
    }
    /// The upper half of the 32-bit numbers, or a varint that loses bits.
    $(#[$feature])?
    #[inline(never)]
    unsafe fn number_large<const K: u8, const TWO: bool, const ONE: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module. The number has at least five bytes.
        unsafe {
            let q = p.add(1 + TWO as usize);
            let signed = K != Kind::Z32 as u8
                && e.is_signed();
            if K == Kind::Enum as u8 || signed || *q.add(4) > 15 {
                return any(cx, p, msg, has, t, e);
            }
            let v = <$cpu>::gather(load64(q) & 0xff_ffff_ffff, LOWS);
            store_varint(kind::<K>(), at(msg, e.offset() as u32), v);
            stored::<ONE>(cx, q.add(5), msg, has, t, e, false)
        }
    }

    /// Whether the string of `len` bytes at `q` needs no more than a pointer. Not
    /// if it is empty: that can be another form of a missing field.
    #[inline(always)]
    unsafe fn is_simple<const TEXT: bool>(cx: &Context, q: *const u8, len: usize) -> bool {
        // SAFETY: see the module.
        unsafe {
            len.wrapping_sub(1) < 127
                && q <= cx.limit
                && len <= cx.limit.addr().wrapping_sub(q.addr())
                && (!TEXT || is_short_ascii(q, len))
        }
    }
    $(#[$feature])?
    unsafe fn text<const TEXT: bool, const TWO: bool, const ONE: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let q = p.add(2 + TWO as usize);
            let len = *q.sub(1) as usize;
            if !is_simple::<TEXT>(cx, q, len) {
                return text_long::<TEXT>(cx, q.sub(1), msg, has, t, e);
            }
            at::<Str>(msg, e.offset() as u32).write(Str { ptr: q, len: len as u32, cap: 0 });
            stored::<ONE>(cx, q.add(len), msg, has, t, e, false)
        }
    }
    /// Any string. Here `q` is after the tag.
    #[inline(never)]
    unsafe fn text_long<const TEXT: bool>(
        cx: &mut Context, q: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let place = at::<Str>(msg, e.offset() as u32);
            let r = string::<TEXT>(cx, q, msg, place);
            if r.is_null() {
                return BAD;
            }
            let odd = (*place).len == 0
                && t.fields.get_unchecked(e.bit() as usize).is(Field::IMPLICIT);
            stored::<true>(cx, r, msg, has, t, e, odd)
        }
    }
    /// Appends to a list with space. The shared function does the rest.
    $(#[$feature])?
    unsafe fn text_list<const TEXT: bool, const TWO: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, mut has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            const SPACE: usize = (FIRST * size_of::<Str>()).next_multiple_of(8);
            let q = p.add(2 + TWO as usize);
            let len = *q.sub(1) as usize;
            let list = at::<List>(msg, e.offset() as u32);
            let bit = 1u64 << e.bit();
            let new = has & bit == 0;
            if new && !(!TWO && looks_like_run(cx, p, len))
                && cx.lim.addr() - cx.cur.addr() >= SPACE
            {
                has |= bit;
                list.write(List { ptr: cx.cur, len: 0, cap: FIRST as u32 });
                cx.cur = cx.cur.add(SPACE);
            }
            if has & bit == 0
                // The capacity of an undivided run is negative here.
                || (*list).len as i32 >= (*list).cap as i32
                || !is_simple::<TEXT>(cx, q, len)
            {
                return run::<TEXT, false>(cx, p, msg, has, t, e);
            }
            let place = (*list).ptr.cast::<Str>().add((*list).len as usize);
            place.write(Str { ptr: q, len: len as u32, cap: 0 });
            (*list).len += 1;
            next(cx, q.add(len), msg, has, t)
        }
    }
    unsafe fn scalar_list<const TWO: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe { run::<false, true>(cx, p, msg, has, t, e) }
    }
    /// A run of elements that starts with the tag at `p`.
    #[inline(never)]
    unsafe fn run<const TEXT: bool, const SCALARS: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            (*msg).has = has;
            let q = p.add(if *p < 128 { 1 } else { 2 });
            let list = open_list(msg, e.offset(), e.bit() as usize);
            let r = if SCALARS {
                let f = t.fields.get_unchecked(e.bit() as usize);
                scalars(cx, q, msg, list, f, e.tag(), *p & 7 == 2)
            } else {
                strings::<TEXT>(cx, q, msg, list, e.tag())
            };
            if r.is_null() {
                return BAD;
            }
            next(cx, r, msg, (*msg).has, t)
        }
    }

    /// Opens a new child: a short length, space for the node, and a free place
    /// in the list. No calls. All else goes to the shared function.
    $(#[$feature])?
    unsafe fn message<const LIST: bool, const GR: bool, const TWO: bool, const ONE: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module. The entry belongs to a message field.
        unsafe {
            const ARRAY: usize = (FIRST * size_of::<*mut Node>()).next_multiple_of(8);
            let tag_end = p.add(1 + TWO as usize);
            let f = t.fields.get_unchecked(e.bit() as usize);
            let sub = f.table();
            debug_assert!(sub.words == 0);
            let (mut q, mut len) = (tag_end, 0);
            if !GR {
                len = *q as usize;
                if len >= 128 {
                    let high = *q.add(1) as usize;
                    if !matches!(high, 1..128) {
                        return wide_field(cx, p, tag_end, msg, has, t, f);
                    }
                    len = len - 128 + (high << 7);
                    q = q.add(1);
                }
                q = q.add(1);
            }
            let (depth, size, bit) = (cx.depth, sub.size as usize, 1u64 << e.bit());
            let space = cx.lim.addr() - cx.cur.addr();
            let known = has & bit != 0;
            let place = at::<u8>(msg, e.offset() as u32);
            let list = place.cast::<List>();
            if depth == DEPTH
                || space < size + if LIST { ARRAY } else { 0 }
                || known && (!LIST || (*list).len == (*list).cap)
                || ONE && has & others(t, e) != 0
            {
                return wide_field(cx, p, tag_end, msg, has, t, f);
            }
            let mut m = cx.cur;
            if !LIST {
                place.cast::<*mut u8>().write(m);
                (*msg).has = has | bit;
            } else if !known {
                let array = m.cast::<*mut u8>();
                m = m.add(ARRAY);
                array.write(m);
                list.write(List { ptr: array.cast(), len: 1, cap: FIRST as u32 });
                (*msg).has = has | bit;
            } else {
                let n = (*list).len;
                (*list).ptr.cast::<*mut u8>().add(n as usize).write(m);
                (*list).len = n + 1;
                (*msg).has = has;
            }
            cx.cur = m.add(size);
            let m = m.cast::<Node>();
            open(m, q, len as u32, if GR { f.number } else { 0 });
            let end = cx.end;
            cx.stack.get_unchecked_mut(depth).write(Frame { msg, table: t, end });
            cx.depth = depth + 1;
            if !GR {
                let new = q.addr().wrapping_add(len);
                if (end.wrapping_sub(new) as isize) < 0 {
                    return BAD;
                }
                cx.end = new;
                cx.set_limit();
            }
            switch(cx, q, m, 0, sub)
        }
    }
    $(#[$feature])?
    unsafe fn end_group<const TWO: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, _: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe { group_ended(cx, p, p.add(1 + TWO as usize), msg, has, t, t.group) }
    }
    #[inline(always)]
    unsafe fn group_ended(
        cx: &mut Context, p: *const u8, q: *const u8, msg: *mut Node, has: u64, t: &'static Table,
        number: u32,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            if (*msg).state & GROUP != number {
                return BAD;
            }
            (*msg).has = has;
            if !t.surely_complete(has) {
                cx.note_incomplete(msg, t);
            }
            close_group(p, msg);
            pop(cx, q)
        }
    }

    /// A field whose entry has only its index.
    #[inline(never)]
    unsafe fn wide<const TWO: bool>(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, e: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let f = t.fields.get_unchecked(e.index());
            wide_field(cx, p, p.add(1 + TWO as usize), msg, has, t, f)
        }
    }
    /// Any field, through memory. The tag is at `p`, the value at `q`.
    #[inline(always)]
    unsafe fn wide_field(
        cx: &mut Context, p: *const u8, q: *const u8, msg: *mut Node, has: u64, t: &'static Table,
        f: &'static Field,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            (*msg).has = has;
            in_memory(cx, p, q, msg, t, f)
        }
    }
    /// Not more arguments than registers, or the call could not be a jump.
    #[inline(never)]
    unsafe fn in_memory(
        cx: &mut Context, p: *const u8, q: *const u8, msg: *mut Node, t: &'static Table,
        f: &'static Field,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            let r = value(cx, p, q, msg, t, f, u32::from(*p & 7));
            if r.is_null() {
                return BAD;
            }
            let (msg, t) = (cx.msg, cx.table);
            switch(cx, r, msg, (*msg).has, t)
        }
    }
    #[cold]
    #[inline(never)]
    unsafe fn slow(
        cx: &mut Context, p: *const u8, msg: *mut Node, has: u64, t: &'static Table, _: Entry,
    ) -> *const u8 {
        // SAFETY: see the module.
        unsafe {
            (*msg).has = has;
            match slow_tag(cx, p, msg, t) {
                Slow::Bad => BAD,
                Slow::Next(q) => next(cx, q, msg, (*msg).has, t),
                Slow::Moved(q) => {
                    let (msg, t) = (cx.msg, cx.table);
                    switch(cx, q, msg, (*msg).has, t)
                }
                Slow::Known(f, q) => wide_field(cx, p, q, msg, has, t, f),
                Slow::End(q) => {
                    let number = (*msg).state & GROUP;
                    group_ended(cx, p, q, msg, has, t, number)
                }
            }
        }
    }

    pub(in super::super) unsafe fn parse(cx: &mut Context) -> bool {
        // SAFETY: the context is at the start of the input.
        unsafe {
            loop {
                let p = cx.at;
                cx.open_window(p);
                let (mut msg, mut t) = (cx.msg, cx.table);
                let mut r = dispatch(cx, p, msg, (*msg).has, t);
                if !$tail {
                    while r.addr() > MORE.addr() {
                        (msg, t) = (cx.msg, cx.table);
                        r = dispatch(cx, r, msg, cx.has, t);
                    }
                }
                if r != MORE {
                    return r == DONE;
                }
            }
        }
    }
}}}

#[cfg(pbrs_tail_calls)]
engine!(tail, Base, true,);
// The same handlers for CPUs from 2013 on. Compiled twice, because the bit
// instructions matter for messages with many numbers.
#[cfg(all(pbrs_tail_calls, target_arch = "x86_64"))]
engine!(tail_v3, super::super::scan::V3, true,
    #[target_feature(enable = "bmi1,bmi2,lzcnt,popcnt,avx,avx2")]);
#[cfg(any(test, fuzzing, not(pbrs_tail_calls)))]
engine!(looped, Base, false,);

/// Parses the input of `cx` into its empty root. False: see
/// [`Context::failure`].
#[inline(always)]
pub(super) unsafe fn run(cx: &mut Context) -> bool {
    // SAFETY: by the contract. The CPU has what the engine needs.
    unsafe {
        #[cfg(any(test, fuzzing))]
        if let Some(engine) = force::get() {
            return engine(cx);
        }
        #[cfg(all(pbrs_tail_calls, target_arch = "x86_64"))]
        if std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("avx2")
        {
            return tail_v3::parse(cx);
        }
        #[cfg(pbrs_tail_calls)]
        return tail::parse(cx);
        #[cfg(not(pbrs_tail_calls))]
        looped::parse(cx)
    }
}

/// Lets tests choose the engine for their thread.
#[cfg(any(test, fuzzing))]
pub(in super::super) mod force {
    use super::Context;
    use std::cell::Cell;

    pub(super) type Engine = unsafe fn(&mut Context) -> bool;
    thread_local! {
        static ENGINE: Cell<Option<Engine>> = const { Cell::new(None) };
    }
    pub(super) fn get() -> Option<Engine> {
        ENGINE.get()
    }
    /// Runs `f` once with every engine of this build.
    pub(in super::super::super) fn each(mut f: impl FnMut()) {
        let mut engines: Vec<Engine> = Vec::new();
        engines.push(super::looped::parse);
        #[cfg(pbrs_tail_calls)]
        engines.push(super::tail::parse);
        #[cfg(all(pbrs_tail_calls, target_arch = "x86_64"))]
        if std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("avx2")
        {
            engines.push(super::tail_v3::parse);
        }
        for engine in engines {
            ENGINE.set(Some(engine));
            f();
            ENGINE.set(None);
        }
    }
}
