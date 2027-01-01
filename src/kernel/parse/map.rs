//! Entries of maps.
//!
//! The usual entry has a key and then a value, and is stored at once. If the
//! value is a message, that becomes the open message, below a frame that stands
//! for the entry.
//!
//! Everything else that is valid also works, but slower: another order, repeated
//! or missing fields, unknown fields. An entry with a number or a string for a
//! value is read right here. One with a message is parsed as a message of the
//! entry's own type. Its place in the map is reserved, and [`finish`] fills it
//! when parsing ends.
//!
//! As in upb, an entry with unknown fields is not part of the map. This includes
//! an unknown value of a closed enum. It becomes an unknown field of the message
//! that has the map.
//!
//! # Safety
//!
//! As in [`field`](super::field).
use super::super::block::{copy_exact, up8};
use super::super::encode;
use super::super::map::{HEAD, SMALL, Shape, head, position, settle_small, write_head};
use super::super::node::{List, Node, Slot, Str, UNKNOWN, at, clear_node, get, has};
use super::super::output::varint_len;
use super::super::table::{Field, Kind, Layout, Table, Tag};
use super::canonical::is_number;
use super::context::{Context, Frame, index_of, run_tag};
use super::field::{add_run, again, array_grow, open_list, push, scalar};
use super::scan::{Base, is_short_ascii, is_text, length, varint};
use std::mem::MaybeUninit;
use std::ptr::{self, null};

/// An entry that was parsed as a message.
#[repr(C)]
pub(super) struct Odd {
    next: *mut Odd,
    /// The message with the map, and the field.
    msg: *mut Node,
    f: &'static Field,
    list: *mut List,
    /// Depth of `msg`.
    depth: u32,
    /// The place in the map.
    at: u32,
    entry: *mut Node,
}

/// A key or a value of any kind before it has a place.
type Any = MaybeUninit<[u64; 2]>;
const _: () = assert!(size_of::<Str>() <= size_of::<Any>());

/// The type of the frame that stands for an entry. It has no fields.
// SAFETY: it has no fields.
static ENTRY: Table = unsafe { Table::new(Layout::EMPTY) };

/// Entries of one map, while the tag stays the same. The first one starts at
/// `q`. The result is like that of [`value`](super::field::value).
#[inline(never)]
pub(super) unsafe fn entries(
    cx: &mut Context,
    p: *const u8,
    q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let tag = run_tag(p, q);
        let list = open_list(msg, f.offset as usize, index_of(t, f));
        if !cx.may_nest(0) {
            return null();
        }
        let fields = f.table().fields;
        // One loop for each of the common types.
        macro_rules! loops { ($($kind:ident)*) => {
            match (fields[0].kind, fields[1].kind) {
                $((Kind::Str, Kind::$kind) =>
                    short_entries::<{ Kind::$kind as u8 }>(cx, q, msg, t, f, list, tag),)*
                _ => all_entries(cx, q, msg, t, f, list, tag),
            }
        }}
        loops!(Str F64 V64 V32 Bool)
    }
}
/// The same for entries of any form.
#[inline(never)]
unsafe fn all_entries(
    cx: &mut Context,
    mut q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
    list: *mut List,
    tag: u16,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let shape = Shape::of(f);
        let depth = cx.depth;
        let mut seen = ((*list).len == 0).then(Seen::default);
        loop {
            let (len, body) = cx.length(q, msg);
            if body.is_null() || len as isize > cx.left(body) {
                return null();
            }
            let p = if shape.value_is_message() {
                let p = message_entry(cx, body, len, msg, t, f, list, shape);
                if cx.depth != depth {
                    return p;
                }
                p
            } else {
                plain_entry(cx, body, len, msg, f, list, shape, &mut seen)
            };
            if p.is_null() {
                return p;
            }
            let n = again(cx, p, tag);
            if n == 0 {
                return p;
            }
            q = p.add(n);
        }
    }
}

/// The same for keys that are text and values of kind `V`, with short strings and
/// all in the encoder's form. The first other entry goes on in [`all_entries`].
#[inline(never)]
unsafe fn short_entries<const V: u8>(
    cx: &mut Context,
    mut q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
    list: *mut List,
    tag: u16,
) -> *const u8 {
    const KINDS: [Kind; 4] = [Kind::Bool, Kind::V32, Kind::V64, Kind::F64];
    let kind = KINDS.into_iter().find(|&kind| kind as u8 == V);
    let kind = kind.unwrap_or(Kind::Str);
    let (offset, width) = Shape::places(Kind::Str, kind);
    let text = |ptr: *const u8, len: usize| Str {
        ptr,
        len: len as u32,
        cap: 0,
    };
    // SAFETY: an entry that ends before `limit` is in the message and padded.
    unsafe {
        let value = &f.table().fields[1];
        debug_assert!(Shape::of(f).offset == offset && Shape::of(f).width == width);
        let value_tag = value.tag.bits() as u8;
        let mut seen = Seen::default();
        let mut searches = (*list).len != 0;
        loop {
            let (len, body) = (*q as usize, q.add(1));
            let (end, key_len) = (body.wrapping_add(len), *body.add(1) as usize);
            let room = cx.limit.addr().wrapping_sub(body.addr()) as isize;
            if len >= 128 || len as isize > room || *body != 0x0a || key_len + 3 > len {
                break;
            }
            let key = body.add(2);
            let at = key.add(key_len + 1);
            if *at.sub(1) != value_tag || !is_short_ascii(key, key_len) {
                break;
            }
            let key = text(key, key_len);
            let (mut string, mut number) = (Str::EMPTY, 0u64);
            if kind == Kind::Str {
                let n = *at as usize;
                string = text(at.add(1), n);
                if n >= 128 || string.ptr.add(n) != end || !is_short_ascii(string.ptr, n) {
                    break;
                }
            } else {
                let r = scalar(kind, at, (&raw mut number).cast());
                if r != end || !is_number(kind, value.is(Field::SIGNED), at, r) {
                    break;
                }
            }
            let known = !seen.adds(Kind::Str, (&raw const key).cast());
            let old = (*list).len as usize;
            let to = if (known || searches) && old <= SMALL {
                searches = true;
                place(cx, msg, list, Shape::of(f), (&raw const key).cast(), end)
            } else if old < (*list).cap as usize {
                (*list).len = old as u32 + 1;
                (*list).ptr.add(old * width)
            } else {
                append(cx, list, Shape::of(f), end)
            };
            if to.is_null() {
                return null();
            }
            to.cast::<Str>().write(key);
            let to = to.add(offset);
            let number = (&raw const number).cast::<u8>();
            match kind.width() {
                _ if kind == Kind::Str => to.cast::<Str>().write(string),
                1 => to.write(*number),
                4 => to.cast::<u32>().write(*number.cast()),
                _ => to.cast::<u64>().write(*number.cast()),
            }
            let n = again(cx, end, tag);
            if n == 0 {
                return end;
            }
            q = end.add(n);
        }
        all_entries(cx, q, msg, t, f, list, tag)
    }
}

/// Reads the value of a field in an entry. `end` is that of the entry, which is
/// padded. The result may be after it, which the caller checks.
#[inline(always)]
unsafe fn read(kind: Kind, q: *const u8, end: *const u8, to: *mut u8) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        if !matches!(kind, Kind::Str | Kind::Bytes) {
            return scalar(kind, q, to);
        }
        let (len, q) = length(q);
        if q.is_null() || len as isize > end.addr().wrapping_sub(q.addr()) as isize {
            return null();
        }
        if kind == Kind::Str && !is_short_ascii(q, len) && !is_text(q, len) {
            return null();
        }
        to.cast::<Str>().write(Str {
            ptr: q,
            len: len as u32,
            cap: 0,
        });
        q.add(len)
    }
}
/// Whether the encoder writes the bytes from `q` to `end` for the value at `v`,
/// which was read from them.
#[inline(always)]
unsafe fn is_canonical(f: &Field, q: *const u8, end: *const u8, v: *const u8) -> bool {
    let len = end.addr() - q.addr();
    // SAFETY: `v` holds a value of this kind.
    unsafe {
        if matches!(f.kind, Kind::Str | Kind::Bytes) {
            let n = (*v.cast::<Str>()).len as usize;
            return n + varint_len(n as u64) == len;
        }
        is_number(f.kind, f.is(Field::SIGNED), q, end)
    }
}
/// The value of a field that is not on the wire.
#[inline(always)]
unsafe fn write_default(kind: Kind, to: *mut u8) {
    // SAFETY: `to` has space for this kind.
    unsafe {
        if matches!(kind, Kind::Str | Kind::Bytes) {
            to.cast::<Str>().write(Str::EMPTY);
        } else {
            to.write_bytes(0, kind.width());
        }
    }
}

/// A set of keys that can only be wrong in one way: it may know a new one. It
/// spares most small maps the search for each key.
#[derive(Default)]
struct Seen([u64; 4]);
impl Seen {
    /// Adds a key. True when it is certainly new.
    #[inline(always)]
    unsafe fn adds(&mut self, kind: Kind, key: *const u8) -> bool {
        // SAFETY: `key` is of this kind. A string is read inside its bounds.
        let word = unsafe {
            if matches!(kind, Kind::Str | Kind::Bytes) {
                let s = *key.cast::<Str>();
                let n = s.len as usize;
                let read = |i: usize| s.ptr.add(i).cast::<u64>().read_unaligned();
                match n {
                    8.. => read(0).rotate_left(29) ^ read(n - 8),
                    4..8 => {
                        let read = |i: usize| s.ptr.add(i).cast::<u32>().read_unaligned() as u64;
                        read(0) << 32 | read(n - 4)
                    }
                    1..4 => (*s.ptr as u64) << 8 | *s.ptr.add(n - 1) as u64,
                    0 => 0,
                }
            } else {
                match kind.width() {
                    1 => *key as u64,
                    4 => *key.cast::<u32>() as u64,
                    _ => *key.cast::<u64>(),
                }
            }
        };
        let hash = (word ^ word >> 32).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56;
        let (word, bit) = (&mut self.0[hash as usize / 64], 1 << (hash % 64));
        let new = *word & bit == 0;
        *word |= bit;
        new
    }
}

/// The place for an entry with this key. In a small map that is the place of an
/// earlier entry with the same key. Null when memory ran out.
#[inline(always)]
unsafe fn place(
    cx: &mut Context,
    msg: *mut Node,
    list: *mut List,
    shape: Shape,
    key: *const u8,
    q: *const u8,
) -> *mut u8 {
    // SAFETY: see the module. The head says whether all keys are there.
    unsafe {
        let len = (*list).len as usize;
        if len <= SMALL && len != 0 && (*head(*list)).pending == 0 {
            if let Some(i) = position(*list, shape, key) {
                cx.detach(msg);
                return (*list).ptr.add(i * shape.width);
            }
        }
        append(cx, list, shape, q)
    }
}
#[inline(always)]
unsafe fn append(cx: &mut Context, list: *mut List, shape: Shape, q: *const u8) -> *mut u8 {
    // SAFETY: see the module.
    unsafe {
        let len = (*list).len;
        if len == (*list).cap && !grow(cx, list, shape, q) {
            return ptr::null_mut();
        }
        (*list).len = len + 1;
        (*list).ptr.add(len as usize * shape.width)
    }
}
#[inline(never)]
unsafe fn grow(cx: &mut Context, list: *mut List, shape: Shape, q: *const u8) -> bool {
    /// Entries in the first array.
    const FIRST: u32 = 4;
    // SAFETY: an array starts with space for a head.
    unsafe {
        if (*list).cap != 0 {
            return array_grow(cx, list, 1, shape.width, HEAD, q);
        }
        let space = cx.alloc(HEAD + up8(FIRST as usize * shape.width));
        if space.is_null() {
            return false;
        }
        write_head(space, cx.block());
        list.write(List {
            ptr: space.add(HEAD),
            len: 0,
            cap: FIRST,
        });
        true
    }
}

/// An entry whose value is a number or a string.
#[inline(always)]
unsafe fn plain_entry(
    cx: &mut Context,
    body: *const u8,
    len: usize,
    msg: *mut Node,
    f: &'static Field,
    list: *mut List,
    shape: Shape,
    seen: &mut Option<Seen>,
) -> *const u8 {
    // SAFETY: see the module.
    unsafe {
        let after = body.wrapping_add(len);
        let p = cx.take_padded(body, len, msg);
        if p.is_null() {
            return p;
        }
        let end = p.add(len);
        let (key, value) = (shape.key, shape.value);
        let (mut k, mut v) = (Any::uninit(), Any::uninit());
        let (kp, vp) = (k.as_mut_ptr().cast::<u8>(), v.as_mut_ptr().cast::<u8>());
        let mut q = p;
        let mut canonical = false;
        if q < end && *q as u64 == key.tag.bits() {
            q = read(key.kind, q.add(1), end, kp);
            canonical = !q.is_null() && is_canonical(key, p.add(1), q, kp);
        } else {
            write_default(key.kind, kp);
        }
        if !q.is_null() && q < end && *q as u64 == value.tag.bits() {
            let start = q.add(1);
            q = read(value.kind, start, end, vp);
            canonical &= q == end && is_canonical(value, start, end, vp);
            if value.kind == Kind::Enum && !value.enum_values().contains(*vp.cast::<i32>()) {
                q = p;
            }
        } else {
            write_default(value.kind, vp);
            canonical = false;
        }
        if !canonical {
            cx.detach(msg);
        }
        if q != end {
            // Invalid, or in some other form. That finds out.
            match unusual_entry(cx, p, end, msg, f, shape, kp, vp) {
                Unusual::Bad => return null(),
                Unusual::Unknown => return after,
                Unusual::Entry => {}
            }
        }
        let new = |seen: &mut Seen| seen.adds(key.kind, kp);
        let to = if (*list).len as usize > SMALL || seen.as_mut().is_some_and(new) {
            append(cx, list, shape, after)
        } else {
            place(cx, msg, list, shape, kp, after)
        };
        if to.is_null() {
            return null();
        }
        copy_exact(kp, to, key.kind.width());
        copy_exact(vp, to.add(shape.offset), value.kind.width());
        after
    }
}

enum Unusual {
    Bad,
    /// Went to the unknown fields.
    Unknown,
    Entry,
}
/// Reads an entry field by field. The last key and the last value count.
#[cold]
#[inline(never)]
unsafe fn unusual_entry(
    cx: &mut Context,
    p: *const u8,
    end: *const u8,
    msg: *mut Node,
    f: &Field,
    shape: Shape,
    k: *mut u8,
    v: *mut u8,
) -> Unusual {
    let len = end.addr() - p.addr();
    // SAFETY: the entry is in one piece and padded.
    let wire = unsafe { std::slice::from_raw_parts(p, len) };
    let (mut key, mut value) = (&[][..], &[][..]);
    let mut unknown: Vec<&[u8]> = Vec::new();
    // SAFETY: `k` and `v` have space for their kinds.
    unsafe {
        write_default(shape.key.kind, k);
        write_default(shape.value.kind, v);
        let mut start = 0;
        while start < len {
            let mut pos = start;
            let Ok((number, wire_type)) = crate::wire::decode_tag(wire, &mut pos) else {
                return Unusual::Bad;
            };
            let at = p.add(pos);
            let known = [(shape.key, k), (shape.value, v)]
                .into_iter()
                .find(|(f, _)| f.number == number && f.kind.wire_type() == wire_type);
            let mut is_known = false;
            if let Some((f, to)) = known {
                is_known = true;
                if f.kind == Kind::Enum {
                    let (v, _) = varint::<Base>(at);
                    is_known = f.enum_values().contains(v as i32);
                }
                if is_known {
                    let q = read(f.kind, at, end, to);
                    if q.is_null() || q > end {
                        return Unusual::Bad;
                    }
                    pos = q.addr() - p.addr();
                }
            }
            if !is_known {
                let depth = cx.depth as u32 + 1;
                if crate::wire::skip_field_with_number_and_depth(
                    wire, &mut pos, number, wire_type, depth,
                )
                .is_err()
                {
                    return Unusual::Bad;
                }
            }
            let field = &wire[start..pos];
            if !is_known {
                unknown.push(field);
            } else if number == shape.key.number {
                key = field;
            } else {
                value = field;
            }
            start = pos;
        }
        if unknown.is_empty() {
            return Unusual::Entry;
        }
        unknown.splice(0..0, [key, value]);
        if add_entry(cx, msg, f, &unknown) {
            Unusual::Unknown
        } else {
            Unusual::Bad
        }
    }
}
/// Adds an entry with these fields to the unknown fields of `msg`.
unsafe fn add_entry(cx: &mut Context, msg: *mut Node, f: &Field, parts: &[&[u8]]) -> bool {
    use super::super::output::{put_tag, put_varint};
    let tag = Tag::new(f.number, 2);
    let body: usize = parts.iter().map(|part| part.len()).sum();
    let len = tag.len() + varint_len(body as u64) + body;
    // SAFETY: the writes of tag and length touch at most 16 bytes.
    unsafe {
        let run = cx.alloc(up8(len + 16));
        if run.is_null() {
            return false;
        }
        let mut to = put_varint(put_tag(run, tag), body as u64);
        for part in parts {
            to.copy_from_nonoverlapping(part.as_ptr(), part.len());
            to = to.add(part.len());
        }
        !add_run(cx, msg, run, len).is_null()
    }
}

/// An entry whose value is a message. When that message became the open one, the
/// depth is greater than before.
#[inline(always)]
unsafe fn message_entry(
    cx: &mut Context,
    body: *const u8,
    len: usize,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
    list: *mut List,
    shape: Shape,
) -> *const u8 {
    // SAFETY: see the module. The first bytes of the entry are in the buffer:
    // with a key that is a number they are no more than a tag, a length and a
    // fixed-width value.
    unsafe {
        let (key, value) = (shape.key, shape.value);
        let end = body.wrapping_add(len);
        let mut k = Any::uninit();
        let kp = k.as_mut_ptr().cast::<u8>();
        let mut q = body;
        let mut canonical = false;
        if len > 0 && *q as u64 == key.tag.bits() {
            q = q.add(1);
            if matches!(key.kind, Kind::Str | Kind::Bytes) {
                let (n, text) = length(q);
                // The key itself may be in another part of the input.
                if text.is_null() || !cx.is_padded(text.wrapping_add(n)) || n > len {
                    return odd_entry(cx, body, len, msg, t, f, list, shape);
                }
                q = read(key.kind, q, end, kp);
            } else {
                q = scalar(key.kind, q, kp);
            }
            if q.is_null() || (end.addr().wrapping_sub(q.addr()) as isize) < 0 {
                return odd_entry(cx, body, len, msg, t, f, list, shape);
            }
            canonical = is_canonical(key, body.add(1), q, kp);
        } else {
            write_default(key.kind, kp);
        }
        if q == end && !value.is(Field::REQUIRED) {
            // Some encoders leave out an empty value.
            cx.detach(msg);
            return empty_value(cx, msg, list, shape, kp, end);
        }
        if q == end || !cx.in_buffer(q) || *q as u64 != value.tag.bits() || value.kind != Kind::Msg
        {
            return odd_entry(cx, body, len, msg, t, f, list, shape);
        }
        let (n, start) = length(q.add(1));
        // One for the entry and one for the value.
        if start.is_null() || start.wrapping_add(n) != end || !cx.may_nest(1) {
            return odd_entry(cx, body, len, msg, t, f, list, shape);
        }
        if !canonical || varint_len(n as u64) != start.offset_from(q.add(1)) as usize {
            cx.detach(msg);
        }
        let to = place(cx, msg, list, shape, kp, end);
        let table = value.table();
        let child = cx.alloc(table.size as usize).cast::<Node>();
        if to.is_null() || child.is_null() || !entry_frame(cx, msg, t, end) {
            return null();
        }
        clear_node(child, table.words);
        (*child).src = start;
        (*child).src_len = n as u32;
        copy_exact(kp, to, key.kind.width());
        to.add(shape.offset).cast::<*mut Node>().write(child);
        push(cx, cx.entry, &ENTRY, child, table, end.addr());
        start
    }
}
/// An entry with an empty message.
#[inline(never)]
unsafe fn empty_value(
    cx: &mut Context,
    msg: *mut Node,
    list: *mut List,
    shape: Shape,
    key: *const u8,
    end: *const u8,
) -> *const u8 {
    // SAFETY: as in `message_entry`.
    unsafe {
        let table = shape.value.table();
        let child = cx.alloc(table.size as usize).cast::<Node>();
        let to = place(cx, msg, list, shape, key, end);
        if child.is_null() || to.is_null() {
            return null();
        }
        clear_node(child, table.words);
        copy_exact(key, to, shape.key.kind.width());
        to.add(shape.offset).cast::<*mut Node>().write(child);
        end
    }
}
/// Opens the frame for an entry that ends at `end`.
#[inline(always)]
unsafe fn entry_frame(cx: &mut Context, msg: *mut Node, t: &'static Table, end: *const u8) -> bool {
    // SAFETY: the caller checked the depth.
    unsafe {
        if cx.entry.is_null() {
            cx.entry = cx.alloc(up8(size_of::<Node>())).cast();
            if cx.entry.is_null() {
                return false;
            }
            clear_node(cx.entry, 0);
        }
        cx.stack[cx.depth].write(Frame {
            msg,
            table: t,
            end: cx.end,
        });
        cx.depth += 1;
        cx.end = end.addr();
        true
    }
}

/// Makes the entry itself the open message, and reserves a place for it.
///
/// Example: a map from `int32` to messages is field 5. It gets the entries
/// `2a 06 12 02 08 05 08 07`, with the value first, and `2a 04 08 07 12 00`.
///
/// 1. [`message_entry`] finds a value that ends before the entry does, and calls
///    this. Place 0 is taken but stays uninitialized, and `pending` is 1. The entry
///    becomes a message with a key and a value, and an [`Odd`] with `at: 0`.
/// 2. The second entry is a usual one. `place` must not compare its key to that of
///    place 0, so it appends while anything is pending. `len` is 2.
/// 3. [`finish`] moves key 7 and the pointer to the value to place 0. Nothing is
///    pending now. Both keys are 7, and `settle_small` keeps the later entry.
///
/// Had the first entry an unknown field, such as `18 09` at its end, then place 0
/// would be closed by moving the later entries down. The entry would be encoded
/// again, as `2a 08 08 07 12 02 08 05 18 09`, and go to the unknown fields of `msg`.
///
/// So a place number in an [`Odd`] has to stay right until the end: before that,
/// entries are only appended or replaced, never moved or removed. And whoever reads
/// keys looks at `pending` first. The tests
/// `agrees_with_reflection` and `programs_agree_with_a_hash_map` find both mistakes.
#[cold]
#[inline(never)]
unsafe fn odd_entry(
    cx: &mut Context,
    body: *const u8,
    len: usize,
    msg: *mut Node,
    t: &'static Table,
    f: &'static Field,
    list: *mut List,
    shape: Shape,
) -> *const u8 {
    // SAFETY: see the module. What is in the place until the end is never read:
    // `pending` tells so.
    unsafe {
        cx.detach(msg);
        let to = append(cx, list, shape, body);
        let table = f.table();
        let entry = cx.alloc(table.size as usize).cast::<Node>();
        let odd = cx.alloc(up8(size_of::<Odd>())).cast::<Odd>();
        if to.is_null() || entry.is_null() || odd.is_null() {
            return null();
        }
        (*head(*list)).pending += 1;
        clear_node(entry, table.words);
        odd.write(Odd {
            next: cx.odd,
            msg,
            f,
            list,
            depth: cx.depth as u32,
            at: (*list).len - 1,
            entry,
        });
        cx.odd = odd;
        push(cx, msg, t, entry, table, body.addr().wrapping_add(len));
        body
    }
}

/// Fills in the entries that were parsed as messages. False when memory ran out.
#[inline(always)]
pub(super) unsafe fn finish(cx: &mut Context) -> bool {
    // SAFETY: the tree is complete, and only the parser has it.
    cx.odd.is_null() || unsafe { finish_odd(cx) }
}
#[cold]
#[inline(never)]
unsafe fn finish_odd(cx: &mut Context) -> bool {
    // SAFETY: as above.
    unsafe {
        let mut all: Vec<*const Odd> = Vec::new();
        let mut next = cx.odd.cast_const();
        while !next.is_null() {
            all.push(next);
            next = (*next).next;
        }
        // From the newest to the oldest up to here. A map inside of an entry has
        // to be complete before that entry is written to the unknown fields.
        all.reverse();
        all.sort_by_key(|&odd| (std::cmp::Reverse((*odd).depth), (*odd).list.addr()));
        for one in all.chunk_by(|&a, &b| ptr::eq((*a).list, (*b).list)) {
            let first = one[0];
            if !finish_map(cx, (*first).list, Shape::of((*first).f), one) {
                return false;
            }
        }
    }
    true
}
/// `odd` are the entries to fill in, in order.
unsafe fn finish_map(cx: &mut Context, list: *mut List, shape: Shape, odd: &[*const Odd]) -> bool {
    // SAFETY: as above.
    unsafe {
        let entry = |i: usize| (*list).ptr.add(i * shape.width);
        // Entries from `from` on are where they were. Those before that count
        // are the first `kept` ones.
        let (mut kept, mut from) = (0, 0);
        for &one in odd {
            let (one, i) = (&*one, (*one).at as usize);
            if (*one.entry).has & UNKNOWN == 0 {
                if !fill(cx, one, shape, entry(i)) {
                    return false;
                }
                continue;
            }
            ptr::copy(entry(from), entry(kept), (i - from) * shape.width);
            kept += i - from;
            from = i + 1;
            // Written anew as in upb, so the bytes do not depend on whether the
            // input was in one piece.
            encode::forget_input(one.entry, one.f.table());
            let body = if cx.partial() {
                encode::to_vec_partial(one.entry, one.f.table())
            } else {
                encode::to_vec(one.entry, one.f.table())
            };
            let body = match body {
                Ok(body) => body,
                Err(failure) => {
                    cx.fail(failure);
                    return false;
                }
            };
            if !add_entry(cx, one.msg, one.f, &[&body]) {
                return false;
            }
        }
        let rest = (*list).len as usize - from;
        ptr::copy(entry(from), entry(kept), rest * shape.width);
        kept += rest;
        (*list).len = kept as u32;
        (*head(*list)).pending = 0;
        if kept <= SMALL {
            settle_small(list, shape);
        }
    }
    true
}
/// Moves the fields of an entry to its place in the map.
unsafe fn fill(cx: &mut Context, odd: &Odd, shape: Shape, to: *mut u8) -> bool {
    // SAFETY: as above.
    unsafe {
        let entry = odd.entry;
        if has(entry, 0) {
            let from = at::<u8>(entry, shape.key.offset);
            copy_exact(from, to, shape.key.kind.width());
        } else {
            write_default(shape.key.kind, to);
        }
        let slot = Slot::new(shape.value.offset as usize, 1);
        let mut value = get(entry, slot, ptr::null_mut::<Node>());
        if value.is_null() {
            let table = shape.value.table();
            value = cx.alloc(table.size as usize).cast();
            if value.is_null() {
                return false;
            }
            clear_node(value, table.words);
        }
        to.add(shape.offset).cast::<*mut Node>().write(value);
        true
    }
}
