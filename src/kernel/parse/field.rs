//! What handlers share: lists, unknown fields, and every case that the hot
//! paths leave out. These functions work on memory only, so that both engines
//! and both instruction sets use one copy.
//!
//! `scalars` takes a whole run of elements with one tag, and returns the
//! position after the run. So do `strings` and `map` in their own modules.
//!
//! # Safety
//!
//! `q` is after the tag of a field of the open message `msg`, whose presence
//! words are in memory. Results are the position after the value, or null when
//! the input is malformed or memory ran out.
use super::super::MAX_LEN;
use super::super::block::up8;
use super::super::encode::is_zero;
use super::super::node::{
    List, Node, Str, UNKNOWN, Unknown, at, clear_node, has, link_unknown, mark, word,
};
use super::super::output::varint_len;
use super::super::table::{Field, Kind, Table, Tag};
use super::canonical::{is_number, is_packed, is_shortest};
use super::context::{Context, Frame, GROUP, index_of, run_tag};
use super::scan::{
    Base, TOPS, is_short_ascii, is_text, length, load16, load32, load64, varint, varint_long,
};
use super::strings::strings;
use super::{extension, map};
use std::ptr::{self, null};

/// Reads the string at `q` into `place`.
#[inline(always)]
pub(super) unsafe fn string<const TEXT: bool>(
    cx: &mut Context,
    q: *const u8,
    msg: *mut Node,
    place: *mut Str,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let (len, q) = cx.length(q, msg);
        if q.is_null() || len as isize > cx.left(q) {
            return null();
        }
        let bytes = cx.take(q, len, msg);
        if bytes.is_null() || TEXT && !is_short_ascii(bytes, len) && !is_text(bytes, len) {
            return null();
        }
        place.write(Str {
            ptr: bytes,
            len: len as u32,
            cap: 0,
        });
        q.wrapping_add(len)
    }
}

/// The list of field `index`, made empty when it is new.
#[inline(always)]
pub(super) unsafe fn open_list(msg: *mut Node, offset: usize, index: usize) -> *mut List {
    // SAFETY: see the module.
    unsafe {
        let list = at::<List>(msg, offset as u32);
        if !has(msg, index) {
            mark(msg, index);
            list.write(List::EMPTY);
        }
        list
    }
}
/// Makes space for `extra` more elements. `p` is how far the input was read.
/// False when memory ran out.
#[cold]
#[inline(never)]
pub(super) unsafe fn list_grow(
    cx: &mut Context,
    list: *mut List,
    extra: usize,
    width: usize,
    p: *const u8,
) -> bool {
    // SAFETY: see the module.
    unsafe { array_grow(cx, list, extra, width, 0, p) }
}
/// The same for an array with `front` bytes before the first element. They are
/// copied along. The caller fills them in when the array is new.
pub(super) unsafe fn array_grow(
    cx: &mut Context,
    list: *mut List,
    extra: usize,
    width: usize,
    front: usize,
    p: *const u8,
) -> bool {
    // SAFETY: the old elements move to space that is large enough.
    unsafe {
        let List { ptr: old, len, cap } = *list;
        let (len, cap) = (len as usize, cap as usize);
        // A longer list grows by the share of the input that is left.
        let times = if len < 16 {
            2
        } else {
            cx.times_left(p).clamp(2, 16)
        };
        // Elements take input, so their number stays below `MAX_LEN`.
        let new = cap
            .saturating_mul(times)
            .min(MAX_LEN)
            .max(len + extra)
            .max(4);
        let Some(bytes) = new
            .checked_mul(width)
            .filter(|&n| n <= isize::MAX as usize - 64 - front)
        else {
            return false;
        };
        let (old_bytes, bytes) = (up8(cap * width), up8(bytes));
        let last = cap != 0 && ptr::eq(old.add(old_bytes), cx.cur);
        if last && cx.lim.addr() - cx.cur.addr() >= bytes - old_bytes {
            cx.cur = old.add(bytes);
            (*list).cap = new as u32;
            return true;
        }
        let to = cx.alloc(front + bytes);
        if to.is_null() {
            return false;
        }
        if cap != 0 {
            ptr::copy_nonoverlapping(old.sub(front), to, front + len * width);
        }
        list.write(List {
            ptr: to.add(front),
            len: len as u32,
            cap: new as u32,
        });
        true
    }
}
/// Bytes of the tag at `p` if another element of the run follows, else 0.
#[inline(always)]
pub(super) unsafe fn again(cx: &Context, p: *const u8, tag: u16) -> usize {
    // SAFETY: below the limit a tag can be read.
    unsafe {
        if tag == 0 || p.addr() >= cx.limit.addr() {
            0
        } else if tag & 128 == 0 {
            (*p as u16 == tag) as usize
        } else {
            2 * (load16(p) == tag) as usize
        }
    }
}

#[inline(always)]
pub(super) unsafe fn store_varint(kind: Kind, to: *mut u8, v: u64) {
    // SAFETY: `to` has space for a value of this kind.
    unsafe {
        match kind {
            Kind::Bool => to.write((v != 0) as u8),
            Kind::V32 | Kind::Enum => to.cast::<u32>().write(v as u32),
            Kind::Z32 => {
                to.cast::<u32>()
                    .write((v as u32 >> 1) ^ (v as u32 & 1).wrapping_neg());
            }
            Kind::Z64 => to.cast::<u64>().write((v >> 1) ^ (v & 1).wrapping_neg()),
            _ => to.cast::<u64>().write(v),
        }
    }
}
/// Reads one scalar.
#[inline(always)]
pub(super) unsafe fn scalar(kind: Kind, q: *const u8, to: *mut u8) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        match kind {
            Kind::F32 => {
                to.cast::<u32>().write(load32(q));
                q.add(4)
            }
            Kind::F64 => {
                to.cast::<u64>().write(load64(q));
                q.add(8)
            }
            _ => {
                let (v, r) = varint::<Base>(q);
                store_varint(kind, to, v);
                r
            }
        }
    }
}

/// Scalars of one list: a packed payload, or single values while the tag is
/// `tag`. Not for closed enums.
#[inline(never)]
pub(super) unsafe fn scalars(
    cx: &mut Context,
    q: *const u8,
    msg: *mut Node,
    list: *mut List,
    f: &'static Field,
    tag: u16,
    packed: bool,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        if packed != f.is(Field::PACKED) {
            cx.detach(msg);
        }
        if packed {
            return scalars_packed(cx, q, msg, list, f);
        }
        // One loop for each kind.
        macro_rules! loops { ($($kind:ident)*) => {
            match f.kind {
                $(Kind::$kind => loose(cx, q, msg, list, Kind::$kind, f.is(Field::SIGNED), tag),)*
                kind => loose(cx, q, msg, list, kind, false, tag),
            }
        }}
        loops!(V32 V64 Z32 Z64 Bool F32 F64)
    }
}
/// Values that are not packed.
#[inline(always)]
unsafe fn loose(
    cx: &mut Context,
    mut q: *const u8,
    msg: *mut Node,
    list: *mut List,
    kind: Kind,
    signed: bool,
    tag: u16,
) -> *const u8 {
    let width = kind.width();
    // Values to read before the next look for short ones.
    let mut wait = 0;
    let may_be_short = !matches!(kind, Kind::F32 | Kind::F64) && tag < 128 && tag != 0;
    // SAFETY: see the module.
    unsafe {
        loop {
            let (len, cap) = ((*list).len as usize, (*list).cap as usize);
            if len == cap && !list_grow(cx, list, 1, width, q) {
                return null();
            }
            let to = (*list).ptr.add(len * width);
            let p = if may_be_short && wait == 0 && cap - len >= 8 && short(cx, q, tag) {
                let mut all = 0;
                for i in 0..8 {
                    all |= *q.add(2 * i);
                    store_varint(kind, to.add(i * width), *q.add(2 * i) as u64);
                }
                if kind == Kind::Bool && all > 1 {
                    cx.detach(msg);
                }
                (*list).len += 8;
                q.add(15)
            } else {
                wait = if wait == 0 { 8 } else { wait - 1 };
                (*list).len += 1;
                let (p, good) = if matches!(kind, Kind::F32 | Kind::F64) {
                    (scalar(kind, q, to), true)
                } else {
                    let (v, p) = varint::<Base>(q);
                    if p.is_null() {
                        return p;
                    }
                    store_varint(kind, to, v);
                    (p, is_shortest(kind, signed, v, q, p))
                };
                if !good {
                    cx.detach(msg);
                }
                p
            };
            let n = again(cx, p, tag);
            if n == 0 {
                return p;
            }
            q = p.add(n);
        }
    }
}
/// Whether eight values of one byte start at `q`, with this tag between them.
#[inline(always)]
unsafe fn short(cx: &Context, q: *const u8, tag: u16) -> bool {
    const TAGS: u64 = 0x00ff_00ff_00ff_00ff;
    let tags = tag as u64 * (TAGS / 255);
    // SAFETY: the tag before `q` and 15 bytes after it are in the message.
    unsafe {
        cx.limit.addr().wrapping_sub(q.addr()) as isize >= 15
            && (load64(q.sub(1)) ^ tags) & (TAGS | TOPS) == 0
            && (load64(q.add(7)) ^ tags) & (TAGS | TOPS) == 0
    }
}
unsafe fn scalars_packed(
    cx: &mut Context,
    q: *const u8,
    msg: *mut Node,
    list: *mut List,
    f: &'static Field,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let kind = f.kind;
        let (len, q) = cx.length(q, msg);
        if q.is_null() || len as isize > cx.left(q) {
            return null();
        }
        let after = q.wrapping_add(len);
        if len == 0 || (*list).len != 0 {
            cx.detach(msg);
        }
        if len == 0 {
            return after;
        }
        let bytes = cx.take(q, len, msg);
        if bytes.is_null() {
            return bytes;
        }
        let width = kind.width();
        let count = match kind {
            Kind::F32 | Kind::F64 if len % width != 0 => return null(),
            Kind::F32 | Kind::F64 => len / width,
            _ => {
                // The last byte ends a value, so none runs past the payload.
                let payload = std::slice::from_raw_parts(bytes, len);
                if payload[len - 1] >= 128 {
                    return null();
                }
                if len < BULK {
                    payload.iter().map(|&b| (b < 128) as usize).sum()
                } else {
                    crate::wire::count_varints(payload)
                }
            }
        };
        let (used, cap) = ((*list).len as usize, (*list).cap as usize);
        if count > cap - used && !list_grow(cx, list, count, width, after) {
            return null();
        }
        let to = (*list).ptr.add(used * width);
        let mut good = true;
        let ok = if matches!(kind, Kind::F32 | Kind::F64) {
            if cfg!(target_endian = "little") {
                ptr::copy_nonoverlapping(bytes, to, len);
            } else {
                for i in (0..len).step_by(width) {
                    scalar(kind, bytes.add(i), to.add(i));
                }
            }
            true
        } else if len < BULK {
            // One loop for each kind.
            macro_rules! loops { ($($kind:ident)*) => {
                match kind {
                    $(Kind::$kind => each_varint(bytes, len, |i, v, q, end| {
                        store_varint(Kind::$kind, to.add(i * Kind::$kind.width()), v);
                        good &= is_shortest(Kind::$kind, f.is(Field::SIGNED), v, q, end);
                    }),)*
                    _ => false,
                }
            }}
            loops!(V32 V64 Z32 Z64 Bool)
        } else {
            let payload = std::slice::from_raw_parts(bytes, len);
            good = (*msg).src.is_null() || is_packed(f, payload, count);
            varints(kind, payload, to, count)
        };
        if !ok {
            return null();
        }
        (*list).len = (used + count) as u32;
        if !good {
            cx.detach(msg);
        }
        after
    }
}
/// From this length on, the decoder of [`crate::wire`] is worth its start.
const BULK: usize = 16;
/// Decodes a payload of `count` values, whose last byte ends one.
#[inline(never)]
unsafe fn varints(kind: Kind, payload: &[u8], to: *mut u8, count: usize) -> bool {
    use crate::wire::{decode_varints_to, decode_zigzag32, decode_zigzag64};
    // SAFETY: there is space for `count` values of this kind.
    unsafe {
        match kind {
            Kind::Bool => decode_varints_to::<false, u8>(payload, to, count, |v| (v != 0) as u8),
            Kind::V32 => decode_varints_to::<true, u32>(payload, to.cast(), count, |v| v as u32),
            Kind::Z32 => decode_varints_to::<true, i32>(payload, to.cast(), count, decode_zigzag32),
            Kind::Z64 => {
                decode_varints_to::<false, i64>(payload, to.cast(), count, decode_zigzag64)
            }
            _ => decode_varints_to::<false, u64>(payload, to.cast(), count, |v| v),
        }
    }
}
/// Calls `f` with each varint of a payload whose last byte ends one: its index,
/// its value, and where it was read from.
#[inline(always)]
pub(super) unsafe fn each_varint(
    bytes: *const u8,
    len: usize,
    mut f: impl FnMut(usize, u64, *const u8, *const u8),
) -> bool {
    /// A varint may be read up to here.
    const READ: usize = 10;
    // SAFETY: the first loop stops where a read could pass the end. The rest is
    // read from a copy with zeroes behind it.
    unsafe {
        let mut i = 0;
        let mut run = |mut p: *const u8, stop: *const u8| {
            while p < stop {
                let (v, r) = varint::<Base>(p);
                if r.is_null() {
                    return r;
                }
                f(i, v, p, r);
                i += 1;
                p = r;
            }
            p
        };
        let end = bytes.add(len);
        let mut p = bytes;
        if len > READ {
            p = run(p, end.sub(READ));
            if p.is_null() {
                return false;
            }
        }
        let rest = end.offset_from(p) as usize;
        let mut tail = [0u8; 2 * READ];
        debug_assert!(rest <= READ);
        ptr::copy_nonoverlapping(p, tail.as_mut_ptr(), rest);
        let tail = tail.as_ptr();
        !run(tail, tail.add(rest)).is_null()
    }
}

/// Values of a repeated closed enum. Unknown ones go to the unknown fields.
unsafe fn enums(
    cx: &mut Context,
    p: *const u8,
    q: *const u8,
    msg: *mut Node,
    f: &'static Field,
    index: usize,
    packed: bool,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let values = f.enum_values();
        let offset = f.offset as usize;
        if packed != f.is(Field::PACKED) || packed && has(msg, index) {
            cx.detach(msg);
        }
        if !packed {
            let (v, r) = varint::<Base>(q);
            if r.is_null() {
                return r;
            }
            if !values.contains(v as i32) {
                return add_unknown(cx, msg, p, r);
            }
            let list = open_list(msg, offset, index);
            if (*list).len == (*list).cap && !list_grow(cx, list, 1, 4, q) {
                return null();
            }
            (*list)
                .ptr
                .cast::<i32>()
                .add((*list).len as usize)
                .write(v as i32);
            (*list).len += 1;
            if !is_shortest(Kind::Enum, true, v, q, r) {
                cx.detach(msg);
            }
            return r;
        }
        let (len, q) = cx.length(q, msg);
        if q.is_null() || len as isize > cx.left(q) {
            return null();
        }
        let after = q.wrapping_add(len);
        if len == 0 {
            cx.detach(msg);
            return after;
        }
        let bytes = cx.take(q, len, msg);
        if bytes.is_null() || *bytes.add(len - 1) >= 128 {
            return null();
        }
        let (mut ok, mut good) = (true, true);
        let whole = each_varint(bytes, len, |_, v, q, end| {
            if !ok {
            } else if values.contains(v as i32) {
                good &= is_shortest(Kind::Enum, true, v, q, end);
                let list = open_list(msg, offset, index);
                ok = (*list).len < (*list).cap || list_grow(cx, list, 1, 4, after);
                if ok {
                    (*list)
                        .ptr
                        .cast::<i32>()
                        .add((*list).len as usize)
                        .write(v as i32);
                    (*list).len += 1;
                }
            } else {
                good = false;
                ok = unknown_enum(cx, msg, f.number, v);
            }
        });
        if !whole || !ok {
            return null();
        }
        if !good {
            cx.detach(msg);
        }
        after
    }
}
/// Makes an unknown field of a value from a packed list, with its own tag.
unsafe fn unknown_enum(cx: &mut Context, msg: *mut Node, number: u32, v: u64) -> bool {
    use super::super::output::{put_tag, put_varint};
    // SAFETY: see the module. The writes touch eight and ten bytes.
    unsafe {
        let tag = Tag::new(number, 0);
        let n = tag.len() + varint_len(v);
        let run = cx.alloc(up8(tag.len() + 10));
        if run.is_null() {
            return false;
        }
        put_varint(put_tag(run, tag), v);
        !add_run(cx, msg, run, n).is_null()
    }
}

/// Keeps the input from `p` to `end` as unknown. Returns `end`, or null when
/// that is after the end of the message.
#[cold]
#[inline(never)]
pub(super) unsafe fn add_unknown(
    cx: &mut Context,
    msg: *mut Node,
    p: *const u8,
    end: *const u8,
) -> *const u8 {
    if cx.left(end) < 0 {
        return null();
    }
    // SAFETY: the bytes are inside the message.
    unsafe {
        let len = end.addr().wrapping_sub(p.addr());
        let bytes = cx.take(p, len, msg);
        if bytes.is_null() || add_run(cx, msg, bytes, len).is_null() {
            return null();
        }
        end
    }
}
pub(super) unsafe fn add_run(
    cx: &mut Context,
    msg: *mut Node,
    bytes: *const u8,
    len: usize,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        if (*msg).has & UNKNOWN != 0 {
            let last = (*msg).unknown;
            // Adjacent fields join one run, as long as both are in one buffer.
            let next = ptr::eq((*last).ptr.wrapping_add((*last).len), bytes);
            if next && cx.same_buffer((*last).ptr) && cx.same_buffer(bytes) {
                (*last).len += len;
                return bytes;
            }
        }
        let run = cx.alloc(up8(size_of::<Unknown>())).cast::<Unknown>();
        if run.is_null() {
            return null();
        }
        link_unknown(msg, run, bytes, len);
        bytes
    }
}

/// Marks a singular field, and clears the other members of its oneof.
#[inline(always)]
unsafe fn select(cx: &mut Context, msg: *mut Node, f: &Field, index: usize) {
    // SAFETY: the masks belong to the table of `msg`.
    unsafe {
        let mut old = (*msg).has & f.others | has(msg, index) as u64;
        (*msg).has &= !f.others;
        for &(i, bits) in f.others_wide {
            old |= *word(msg, i as usize) & bits;
            *word(msg, i as usize) &= !bits;
        }
        mark(msg, index);
        if old != 0 {
            cx.detach(msg);
        }
    }
}

/// Makes the child of field `f` the open message. Its body, or its length,
/// starts at `q`. A singular field that is present goes on with the same child.
unsafe fn enter(
    cx: &mut Context,
    mut q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
) -> *const u8 {
    // SAFETY: see the module. The new child is linked before it is read.
    unsafe {
        let (index, child_table) = (index_of(t, f), f.table());
        if !cx.may_nest(0) {
            return null();
        }
        let (mut end, mut len) = (cx.end, 0);
        if f.kind == Kind::Msg {
            (len, q) = cx.length(q, msg);
            if q.is_null() || len as isize > cx.left(q) {
                return null();
            }
            end = q.addr().wrapping_add(len);
        }
        let place = at::<*mut Node>(msg, f.offset);
        let repeated = f.is(Field::REPEATED);
        let child;
        if !repeated && has(msg, index) {
            // Two parts make one message, which has no single place in the input.
            child = *place;
            (*child).src = null();
            cx.detach(msg);
        } else {
            let list = if repeated {
                open_list(msg, f.offset as usize, index)
            } else {
                place.cast()
            };
            if repeated
                && (*list).len == (*list).cap
                && !list_grow(cx, list, 1, size_of::<*mut Node>(), q)
            {
                return null();
            }
            child = cx.alloc(child_table.size as usize).cast();
            if child.is_null() {
                return null();
            }
            clear_node(child, child_table.words);
            (*child).src = q;
            (*child).src_len = len as u32;
            if repeated {
                (*list)
                    .ptr
                    .cast::<*mut Node>()
                    .add((*list).len as usize)
                    .write(child);
                (*list).len += 1;
            } else {
                select(cx, msg, f, index);
                place.write(child);
            }
        }
        push(cx, msg, t, child, child_table, end);
        (*child).state = if f.kind == Kind::Group { f.number } else { 0 };
        q
    }
}
/// Makes `child` the open message, up to `end`. The caller checked the depth.
#[inline(always)]
pub(super) unsafe fn push(
    cx: &mut Context,
    msg: *mut Node,
    t: &'static Table,
    child: *mut Node,
    child_table: &'static Table,
    end: usize,
) {
    let depth = cx.depth;
    cx.stack[depth].write(Frame {
        msg,
        table: t,
        end: cx.end,
    });
    cx.depth = depth + 1;
    cx.end = end;
    cx.set_limit();
    cx.msg = child;
    cx.table = child_table;
}

/// Reads one value of any kind, or a run of a list. `p` is the start of the tag
/// and `wire_type` its type, which fits the field.
///
/// On return `cx.msg` and `cx.table` are the open message, which is the child
/// when the field is one.
#[inline(never)]
pub(super) unsafe fn value(
    cx: &mut Context,
    p: *const u8,
    q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
    wire_type: u32,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let index = index_of(t, f);
        let offset = f.offset as usize;
        cx.msg = msg;
        cx.table = t;
        if matches!(f.kind, Kind::Msg | Kind::Group) {
            if f.is(Field::MAP) {
                return map::entries(cx, p, q, msg, t, f);
            }
            return enter(cx, q, msg, t, f);
        }
        if f.is(Field::REPEATED) {
            let tag = run_tag(p, q);
            let packed = wire_type == 2;
            if f.kind == Kind::Enum {
                return enums(cx, p, q, msg, f, index, packed);
            }
            let list = open_list(msg, offset, index);
            return match f.kind {
                Kind::Str => strings::<true>(cx, q, msg, list, tag),
                Kind::Bytes => strings::<false>(cx, q, msg, list, tag),
                _ => scalars(cx, q, msg, list, f, tag, packed),
            };
        }
        let place = at::<u8>(msg, f.offset);
        let r = match f.kind {
            // The value is read first: the space may hold another member now.
            Kind::Str => string::<true>(cx, q, msg, place.cast()),
            Kind::Bytes => string::<false>(cx, q, msg, place.cast()),
            Kind::Enum => {
                let (v, r) = varint::<Base>(q);
                if !r.is_null() && !f.enum_values().contains(v as i32) {
                    return add_unknown(cx, msg, p, r);
                }
                store_varint(Kind::Enum, place, v);
                r
            }
            kind => scalar(kind, q, place),
        };
        if r.is_null() {
            return r;
        }
        select(cx, msg, f, index);
        let written = !f.kind.is_scalar() || is_number(f.kind, f.is(Field::SIGNED), q, r);
        if !written || f.is(Field::IMPLICIT) && is_zero(f.kind, place) {
            cx.detach(msg);
        }
        r
    }
}

/// What [`slow_tag`] found.
pub(super) enum Slow {
    /// Go on at this position.
    Next(*const u8),
    /// The same in the message that `Context::msg` is now.
    Moved(*const u8),
    /// A known field, with its value at this position.
    Known(&'static Field, *const u8),
    /// The end tag of the open group.
    End(*const u8),
    Bad,
}
/// A tag without a hot entry: the other form of a list, a long tag, the end of
/// a group, or an unknown field.
#[cold]
#[inline(never)]
pub(super) unsafe fn slow_tag(
    cx: &mut Context,
    p: *const u8,
    msg: *mut Node,
    t: &'static Table,
) -> Slow {
    // SAFETY: see the module.
    unsafe {
        let (tag, q) = varint::<Base>(p);
        let number = (tag >> 3) as u32;
        if q.is_null() || tag > u32::MAX as u64 || number == 0 || q.addr() - p.addr() > 5 {
            return Slow::Bad;
        }
        let wire_type = (tag & 7) as u32;
        let long = varint_len(tag) != q.offset_from(p) as usize;
        if t.message_set {
            if let Some(slow) = extension::item(cx, p, q, msg, t, tag as u32) {
                return slow;
            }
        }
        if wire_type == 4 {
            let open = (*msg).state & GROUP;
            if open != number || cx.left(q) < 0 {
                return Slow::Bad;
            }
            if long {
                cx.detach(msg);
            }
            return Slow::End(q);
        }
        if let Some(i) = t.find(number) {
            let f = &t.fields[i];
            let scalar_list = f.is(Field::REPEATED) && f.kind.is_scalar();
            if wire_type == f.kind.wire_type() || scalar_list && wire_type == 2 {
                if long {
                    cx.detach(msg);
                }
                return Slow::Known(f, q);
            }
        }
        if let Some(registry) = cx.registry() {
            if let Some(holder) = registry.find(t, number) {
                if long {
                    cx.detach(msg);
                }
                if let Some(slow) = extension::field(cx, p, q, msg, t, holder, wire_type) {
                    return slow;
                }
            }
        }
        let end = match wire_type {
            0 if *q < 128 => q.add(1),
            0 => varint_long::<Base>(q).1,
            1 => q.wrapping_add(8),
            2 => match length(q) {
                (_, q) if q.is_null() => q,
                (len, q) if len as isize > cx.left(q) => null(),
                (len, q) => q.wrapping_add(len),
            },
            3 => cx.skip_group(q, number),
            5 => q.wrapping_add(4),
            _ => null(),
        };
        if end.is_null() {
            return Slow::Bad;
        }
        match add_unknown(cx, msg, p, end) {
            end if end.is_null() => Slow::Bad,
            end => Slow::Next(end),
        }
    }
}

/// Ends the open group. Its end tag is at `p`.
#[inline(always)]
pub(super) unsafe fn close_group(p: *const u8, msg: *mut Node) {
    // SAFETY: `src` is null or in the same buffer as `p`.
    unsafe {
        (*msg).src_len = p.addr().wrapping_sub((*msg).src.addr()) as u32;
        (*msg).state = 0;
    }
}
