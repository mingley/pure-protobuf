//! Runs of strings of one repeated field.
//!
//! # UTF-8
//!
//! The first few strings of a run are checked one by one, which is fast for
//! short ASCII. After them the rest of the run is checked at once, tags and
//! lengths included. That is right as long as tag and length take one byte
//! each: they are ASCII then, and an ASCII byte never is a part of a longer
//! character. So a string that is not UTF-8 makes the whole run invalid.
//!
//! # Safety
//!
//! As in [`field`](super::field).
use super::super::list::{RUN_HEAD, RUN_MIN};
use super::super::node::{List, Node, Str};
use super::context::Context;
use super::field::{again, list_grow, string};
use super::scan::{is_text, load16};
use std::ptr::null;

/// Strings that are checked one by one.
const SINGLY: u32 = 4;

/// Strings of one list, while the tag is `tag`.
#[inline(never)]
pub(super) unsafe fn strings<const TEXT: bool>(
    cx: &mut Context,
    mut q: *const u8,
    msg: *mut Node,
    list: *mut List,
    tag: u16,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        if (*list).is_run() {
            if !divide(cx, list, q) {
                return null();
            }
        } else if (*list).len == 0 && tag & 128 == 0 && tag != 0 {
            let p = run::<TEXT>(cx, q, list);
            if p != q {
                if p.is_null() || again(cx, p, tag) == 0 {
                    return p;
                }
                if !divide(cx, list, p) {
                    return null();
                }
                q = p.add(1);
            }
        }
        let mut one_by_one = SINGLY;
        loop {
            if (*list).len == (*list).cap && !list_grow(cx, list, 1, size_of::<Str>(), q) {
                return null();
            }
            let place = (*list).ptr.cast::<Str>().add((*list).len as usize);
            let p = string::<TEXT>(cx, q, msg, place);
            if p.is_null() {
                return p;
            }
            (*list).len += 1;
            let n = again(cx, p, tag);
            if n == 0 {
                return p;
            }
            q = p.add(n);
            if TEXT && n == 1 {
                one_by_one -= 1;
                if one_by_one == 0 {
                    let p = checked_at_once(cx, q, list, tag);
                    if p.is_null() {
                        return p;
                    }
                    let n = again(cx, p, tag);
                    if n == 0 {
                        return p;
                    }
                    q = p.add(n);
                    one_by_one = SINGLY;
                }
            }
        }
    }
}

/// Reads strings of less than 128 bytes and checks them together. The caller
/// goes on after them with a long string, one that is split, or another field.
///
/// `q` is after a tag. The result is where a tag may start, or null.
#[inline(always)]
unsafe fn checked_at_once(
    cx: &mut Context,
    mut q: *const u8,
    list: *mut List,
    tag: u16,
) -> *const u8 {
    // SAFETY: see the module. A length can be read below the limit.
    unsafe {
        // The byte before `q` is a tag, and so is part of the text.
        let first = q;
        let mut p = q.sub(1);
        loop {
            let len = *q as usize;
            let end = q.add(1).wrapping_add(len);
            if len >= 128 || cx.left(end) < 0 || !cx.same_buffer(end) {
                break;
            }
            if (*list).len == (*list).cap && !list_grow(cx, list, 1, size_of::<Str>(), q) {
                return null();
            }
            let place = (*list).ptr.cast::<Str>().add((*list).len as usize);
            place.write(Str {
                ptr: q.add(1),
                len: len as u32,
                cap: 0,
            });
            (*list).len += 1;
            p = end;
            if again(cx, p, tag) == 0 {
                break;
            }
            q = p.add(1);
        }
        if p > first && !is_text(first, p.offset_from(first) as usize) {
            return null();
        }
        p
    }
}

/// Turns a run into an array with space for more strings.
#[cold]
#[inline(never)]
unsafe fn divide(cx: &mut Context, list: *mut List, p: *const u8) -> bool {
    // SAFETY: the strings of the run stay where they are.
    unsafe {
        let run = *list;
        *list = List::EMPTY;
        if !list_grow(cx, list, run.len as usize + 4, size_of::<Str>(), p) {
            return false;
        }
        (*list).len = run.len;
        run.divide((*list).ptr.cast(), |n| cx.alloc(n))
    }
}

/// Makes `list` a run, if at least [`RUN_MIN`] strings of one short length start
/// at `q`. Returns the position after it, `q` when there is no run, or null when
/// it is not UTF-8. Works for tags of one byte.
#[inline(always)]
unsafe fn run<const TEXT: bool>(cx: &mut Context, q: *const u8, list: *mut List) -> *const u8 {
    // SAFETY: a tag is before `q`, a length at it. More is read only where the
    // message and the buffer have it.
    unsafe {
        let each = *q as usize;
        let step = each + RUN_HEAD;
        let left = cx.left(q).min(cx.bytes_from(q));
        // One look at the last string of the shortest run rejects most lists.
        if each >= 128
            || left < (RUN_MIN * step - 1) as isize
            || load16(q.add((RUN_MIN - 1) * step - 1)) != load16(q.sub(1))
        {
            return q;
        }
        let end = long_run::<TEXT>(q, each, (left as usize + 1) / step);
        if !end.is_null() && end != q {
            let first = q.sub(1);
            let n = (end.addr() - first.addr()) / step;
            *list = List::run(first.add(RUN_HEAD), n, each, !cx.is_padded(end));
        }
        end
    }
}
#[inline(never)]
unsafe fn long_run<const TEXT: bool>(q: *const u8, each: usize, most: usize) -> *const u8 {
    // SAFETY: `most` whole strings of this length fit the message.
    unsafe {
        let (first, step) = (q.sub(1), each + RUN_HEAD);
        let head = load16(first);
        let mut n = 0;
        // Eight at a time, without a branch for each.
        while n + 8 <= most {
            let differ = (n..n + 8).fold(0, |bits, i| bits | (load16(first.add(i * step)) ^ head));
            if differ != 0 {
                break;
            }
            n += 8;
        }
        while n < most && load16(first.add(n * step)) == head {
            n += 1;
        }
        if n < RUN_MIN {
            return q;
        }
        let bytes = n * step;
        if TEXT && each != 0 && !is_text(first, bytes) {
            return null();
        }
        first.add(bytes)
    }
}
