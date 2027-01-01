//! Messages to wire bytes.
//!
//! [`by_table`] writes any message from its table. A generated function can
//! take its place in [`Table::encode`]. Both follow one contract, see
//! [`EncodeFn`]:
//!
//! - `m` is a node of type `t` whose `src` is null: someone changed it, or it
//!   never had input. [`message`] has already checked its required fields.
//! - `p` may have no free space behind it. The function calls
//!   [`Out::need`] before it writes, and leaves no promise about space either.
//! - `depth` open slots belong to the parents. Children use slot `depth`.
//! - Fields go in the order of their numbers, unknown fields at the end.
//! - A failure goes to [`Out::fail`]. Writing may go on or stop.
//!
//! A message that did not change is copied from the input. It has the same
//! fields in the same form as if it had been written from the table, and the same
//! length unless a larger map has a key twice. The order of the fields can be
//! that of the input. The parser makes sure of it, see `parse::canonical`.
//!
//! # Safety
//!
//! Besides that contract: the message is live and nobody changes it.
use super::copy::all_children;
use super::map::{Shape, hidden, is_hidden};
use super::node::{List, Node, Present, Str, UNKNOWN, at, unknown_runs};
use super::output::{Finished, Out, ROOM, copy, put_tag, put_varint, varint_len};
use super::table::{Field, Kind, Table, Tag};
use super::{DEPTH, Failure, MAX_LEN, extension, packed};
use std::mem::MaybeUninit;
use std::{ptr, slice};

/// Space on the stack for output that has no buffer yet.
const SCRATCH: usize = 4096;

/// A vector of exactly the length of the message.
#[inline]
pub unsafe fn to_vec(m: *const Node, t: &'static Table) -> Result<Vec<u8>, Failure> {
    // SAFETY: by the contract.
    unsafe { to_vec_with(m, t, false) }
}
/// The same for a message that may lack required fields.
#[inline]
pub unsafe fn to_vec_partial(m: *const Node, t: &'static Table) -> Result<Vec<u8>, Failure> {
    // SAFETY: by the contract.
    unsafe { to_vec_with(m, t, true) }
}
#[inline(always)]
unsafe fn to_vec_with(
    m: *const Node,
    t: &'static Table,
    partial: bool,
) -> Result<Vec<u8>, Failure> {
    // SAFETY: by the contract.
    unsafe {
        if !(*m).src.is_null() {
            return Ok(slice::from_raw_parts((*m).src, (*m).src_len as usize).to_vec());
        }
        changed_to_vec(m, t, partial)
    }
}
/// The same for a message that is known to have changed. This also works for
/// one that did not.
#[inline(never)]
pub unsafe fn changed_to_vec(
    m: *const Node,
    t: &'static Table,
    partial: bool,
) -> Result<Vec<u8>, Failure> {
    let mut scratch = [const { MaybeUninit::<u8>::uninit() }; SCRATCH];
    let (mut w, p) = Out::scratch(&mut scratch);
    w.partial = partial;
    // SAFETY: the first `used` bytes are written.
    unsafe {
        let p = body(m, t, p, &mut w, 0, 0);
        let (
            Finished {
                base,
                used,
                mut vec,
                ..
            },
            failure,
        ) = w.finish(p, 0);
        if let Some(failure) = failure {
            return Err(failure);
        }
        if vec.capacity() == 0 {
            return Ok(slice::from_raw_parts(base, used).to_vec());
        }
        vec.set_len(used);
        vec.shrink_to_fit();
        Ok(vec)
    }
}

/// Appends the message to `buffer`, whose earlier bytes stay. A caller that
/// needs a prefix with the length writes a placeholder first. On failure the
/// buffer is as before.
pub unsafe fn append(
    m: *const Node,
    t: &'static Table,
    buffer: &mut Vec<u8>,
) -> Result<(), Failure> {
    let start = buffer.len();
    let (mut w, p) = Out::append(std::mem::take(buffer));
    // SAFETY: the first `used` bytes are written.
    unsafe {
        let p = body(m, t, p, &mut w, 0, 0);
        let (Finished { used, mut vec, .. }, failure) = w.finish(p, start);
        vec.set_len(if failure.is_some() { start } else { used });
        *buffer = vec;
        failure.map_or(Ok(()), Err)
    }
}

/// Output in several parts. Long values are not copied: they are parts of the
/// message, which has to stay as it is for `'a`.
pub struct Segments<'a> {
    done: Finished,
    len: usize,
    message: std::marker::PhantomData<&'a ()>,
}
// SAFETY: plain bytes, owned or shared for `'a`.
unsafe impl Send for Segments<'_> {}
// SAFETY: as above.
unsafe impl Sync for Segments<'_> {}
impl Segments<'_> {
    /// Bytes in all parts.
    #[expect(
        clippy::len_without_is_empty,
        reason = "a message may be empty as any other"
    )]
    pub fn len(&self) -> usize {
        self.len
    }
    /// The parts in order. None is empty.
    pub fn iter(&self) -> impl Iterator<Item = &[u8]> {
        // SAFETY: the parts are initialized. They live in `done` or the message.
        self.done
            .parts()
            .map(|(p, n)| unsafe { slice::from_raw_parts(p, n) })
    }
}
/// Encodes with values of `split` bytes and more left in place.
pub unsafe fn to_segments<'a>(
    m: *const Node,
    t: &'static Table,
    split: usize,
) -> Result<Segments<'a>, Failure> {
    let (mut w, p) = Out::append(Vec::new());
    w.split_from(split);
    // SAFETY: by the contract.
    unsafe {
        let p = body(m, t, p, &mut w, 0, 0);
        let (done, failure) = w.finish(p, 0);
        if let Some(failure) = failure {
            return Err(failure);
        }
        let len = done.parts().map(|part| part.1).sum();
        Ok(Segments {
            done,
            len,
            message: std::marker::PhantomData,
        })
    }
}

/// The fields of `m`: a copy of the input when it did not change.
#[inline(always)]
pub unsafe fn body(
    m: *const Node,
    t: &'static Table,
    p: *mut u8,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe {
        if !(*m).src.is_null() {
            return w.put(p, (*m).src, (*m).src_len as usize, room, depth);
        }
        if !t.complete(m) && !w.partial {
            w.fail(Failure::Incomplete);
        }
        (t.encode)(m, t, p, w, depth)
    }
}

/// Writes one child with its tag. The caller made space for the tag. Generated
/// encoders pass the child's own function, which then needs no lookup.
#[inline(always)]
pub unsafe fn message(
    c: *const Node,
    t: &'static Table,
    encode: EncodeFn,
    tag: Tag,
    p: *mut u8,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe {
        let body = put_tag(p, tag);
        if !(*c).src.is_null() {
            let p = put_varint(body, (*c).src_len as u64);
            return w.put(p, (*c).src, (*c).src_len as usize, room, depth);
        }
        let Some((p, start)) = w.open(body, depth) else {
            // Without the tag, so that the space is still there.
            return p;
        };
        if !t.complete(c) && !w.partial {
            w.fail(Failure::Incomplete);
        }
        let p = encode(c, t, p, w, depth + 1);
        let p = w.close(p, start, depth);
        w.need(p, room)
    }
}
/// The same for a group. `tag` is that of the start.
#[inline(always)]
pub unsafe fn group(
    c: *const Node,
    t: &'static Table,
    encode: EncodeFn,
    tag: Tag,
    p: *mut u8,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: by the contract. The end tag differs from the start in one bit.
    unsafe {
        let body = put_tag(p, tag);
        let p = if !(*c).src.is_null() {
            w.put(body, (*c).src, (*c).src_len as usize, room + ROOM, depth)
        } else {
            if depth + w.groups >= DEPTH {
                w.fail(Failure::Depth);
                return p;
            }
            if !t.complete(c) && !w.partial {
                w.fail(Failure::Incomplete);
            }
            w.groups += 1;
            let p = encode(c, t, body, w, depth);
            w.groups -= 1;
            w.need(p, room + ROOM)
        };
        let end = put_tag(p, tag);
        *p ^= 3 ^ 4;
        end
    }
}
pub use super::table::EncodeFn;

/// The varint of a scalar, for kinds that use one.
#[inline(always)]
unsafe fn varint_of(f: &Field, v: *const u8) -> u64 {
    // SAFETY: by the contract.
    unsafe { number(f.kind, f.is(Field::SIGNED), v) }
}
/// The same for a field that is known by its kind and [`Field::SIGNED`].
#[inline(always)]
unsafe fn number(kind: Kind, signed: bool, v: *const u8) -> u64 {
    // SAFETY: `v` holds an initialized value of this kind.
    unsafe {
        match kind {
            Kind::V32 if !signed => *v.cast::<u32>() as u64,
            Kind::V32 | Kind::Enum => *v.cast::<i32>() as i64 as u64,
            Kind::Bool => *v as u64,
            Kind::Z32 => {
                let v = *v.cast::<i32>();
                ((v << 1) ^ (v >> 31)) as u32 as u64
            }
            Kind::Z64 => {
                let v = *v.cast::<i64>();
                ((v << 1) ^ (v >> 63)) as u64
            }
            _ => *v.cast::<u64>(),
        }
    }
}
#[inline(always)]
unsafe fn put_scalar(p: *mut u8, kind: Kind, f: &Field, v: *const u8) -> *mut u8 {
    // SAFETY: there are at least ten bytes of space.
    unsafe {
        match kind {
            Kind::F32 => {
                p.cast::<u32>().write_unaligned((*v.cast::<u32>()).to_le());
                p.add(4)
            }
            Kind::F64 => {
                p.cast::<u64>().write_unaligned((*v.cast::<u64>()).to_le());
                p.add(8)
            }
            _ => put_varint(p, number(kind, f.is(Field::SIGNED), v)),
        }
    }
}
/// Whether a field without presence holds its default.
#[inline(always)]
pub(crate) unsafe fn is_zero(kind: Kind, v: *const u8) -> bool {
    // SAFETY: `v` holds an initialized value of this kind.
    unsafe {
        match kind {
            Kind::Str | Kind::Bytes => (*v.cast::<Str>()).len == 0,
            Kind::Bool => *v == 0,
            Kind::V32 | Kind::F32 | Kind::Z32 | Kind::Enum => *v.cast::<u32>() == 0,
            _ => *v.cast::<u64>() == 0,
        }
    }
}

/// The encoder for every type without a generated one.
pub unsafe fn by_table(
    m: *const Node,
    t: &'static Table,
    p: *mut u8,
    w: &mut Out,
    depth: usize,
) -> *mut u8 {
    // SAFETY: present fields are initialized. Every step leaves `ROOM` bytes.
    unsafe {
        let mut p = w.need(p, ROOM);
        for f in Present::new(m, t) {
            p = field(p, m, f, w, ROOM, depth);
            if w.failed() {
                return p;
            }
        }
        last(p, m, w, depth)
    }
}
/// Writes the unknown fields, which end every message.
#[inline(always)]
pub unsafe fn last(p: *mut u8, m: *const Node, w: &mut Out, depth: usize) -> *mut u8 {
    // SAFETY: by the contract.
    unsafe {
        if (*m).has & UNKNOWN != 0 {
            return w.unknown(p, m, ROOM, depth);
        }
        p
    }
}
/// Most bytes that [`space`] asks for.
const MOST: usize = 640;
/// The `room` for an encoder that has a call of [`field`] for each of these:
/// enough for all numbers at once, if that is not too much. Then there is no test
/// of the space between them.
pub const fn space(fields: &[Field]) -> usize {
    let (mut n, mut i) = (ROOM, 0);
    while i < fields.len() {
        if fields[i].kind.is_scalar() && !fields[i].is(Field::REPEATED) {
            n += fields[i].tag.len() + 10;
        }
        i += 1;
    }
    if n <= MOST { n } else { ROOM }
}

/// Writes a field that is present. Starts with `room` bytes of space, less those
/// of earlier numbers. It ends the same way, with at least `ROOM`. So `room` is
/// either `ROOM`, or the [`space`] for all fields.
///
/// An encoder that has a call for each field of its type, with `f` as a
/// constant, turns each into code for that field alone.
#[inline(always)]
pub unsafe fn field(
    p: *mut u8,
    m: *const Node,
    f: &'static Field,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: a present field is initialized.
    unsafe {
        let v = at::<u8>(m, f.offset);
        if f.is(Field::REPEATED) {
            return repeated(p, f, v.cast(), w, room, depth);
        }
        if f.is(Field::IMPLICIT) && is_zero(f.kind, v) {
            return p;
        }
        if f.kind.is_scalar() {
            let p = put_scalar(put_tag(p, f.tag), f.kind, f, v);
            return if room > ROOM { p } else { w.need(p, ROOM) };
        }
        one(p, f.kind, f, v, w, room, depth)
    }
}
/// Writes one value with its tag. `kind` is that of the field.
#[inline(always)]
unsafe fn one(
    p: *mut u8,
    kind: Kind,
    f: &Field,
    v: *const u8,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: the value is initialized, and there are `ROOM` bytes of space.
    unsafe {
        match kind {
            Kind::Msg => {
                let (c, t) = (*v.cast::<*const Node>(), f.table());
                message(c, t, t.encode, f.tag, p, w, room, depth)
            }
            Kind::Group => {
                let (c, t) = (*v.cast::<*const Node>(), f.table());
                group(c, t, t.encode, f.tag, p, w, room, depth)
            }
            Kind::Str | Kind::Bytes => w.string(p, f.tag, v.cast(), room, depth),
            _ => w.need(put_scalar(put_tag(p, f.tag), kind, f, v), room),
        }
    }
}

/// Writes a list, with its tags. Starts with `ROOM` bytes of space and ends with
/// `room`, if the list is not empty. Each kind has a function of its own: with a
/// constant `f` only a call is left.
#[inline(always)]
pub unsafe fn repeated(
    p: *mut u8,
    f: &'static Field,
    list: *const List,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: the elements are initialized and of this kind.
    unsafe {
        if (*list).len == 0 {
            return p;
        }
        let write = match f.kind {
            _ if f.is(Field::MAP) => map,
            Kind::Msg => elements::messages,
            Kind::Group => elements::groups,
            Kind::Str | Kind::Bytes => strings,
            Kind::F32 | Kind::F64 if f.is(Field::PACKED) => packed::fixed,
            _ if f.is(Field::PACKED) => packed::varints,
            Kind::F32 => elements::f32,
            Kind::F64 => elements::f64,
            Kind::Bool => elements::bool,
            Kind::V32 => elements::v32,
            Kind::Enum => elements::enums,
            Kind::Z32 => elements::z32,
            Kind::Z64 => elements::z64,
            _ => elements::v64,
        };
        write(p, f, list, w, room, depth)
    }
}
mod elements {
    use super::*;
    /// A loop for lists of each kind, where every element has a tag.
    macro_rules! loops { ($($name:ident: $kind:ident,)*) => {$(
        #[inline(never)]
        pub(super) unsafe fn $name(
            mut p: *mut u8,
            f: &Field,
            list: *const List,
            w: &mut Out,
            room: usize,
            depth: usize,
        ) -> *mut u8 {
            // SAFETY: as in `repeated`.
            unsafe {
                let (from, len) = ((*list).ptr, (*list).len as usize);
                for i in 0..len {
                    let v = from.add(i * Kind::$kind.width());
                    p = one(p, Kind::$kind, f, v, w, room, depth);
                    if matches!(Kind::$kind, Kind::Msg | Kind::Group) && w.failed() {
                        break;
                    }
                }
                p
            }
        }
    )*}}
    loops! {
        messages: Msg,
        groups: Group,
        f32: F32,
        f64: F64,
        bool: Bool,
        v32: V32,
        enums: Enum,
        v64: V64,
        z32: Z32,
        z64: Z64,
    }
}
#[inline(never)]
unsafe fn strings(
    mut p: *mut u8,
    f: &Field,
    list: *const List,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: as in `repeated`.
    unsafe {
        let list = *list;
        if list.is_run() {
            // The run starts with its first tag.
            let (run, len) = (list.ptr.sub(super::list::RUN_HEAD), list.run_bytes().len());
            return w.put(p, run, len, room, depth);
        }
        for s in list.as_slice::<Str>() {
            p = w.string(p, f.tag, s, room, depth);
        }
        p
    }
}

/// Writes all entries of a map, each with its key and its value. A map that was
/// parsed and never looked at can have several entries with one key, as the
/// input had. The last one counts then, too.
#[inline(never)]
unsafe fn map(
    p: *mut u8,
    f: &Field,
    list: *const List,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: a map field has the table of its entries.
    unsafe {
        let fields = f.table().fields;
        // One loop for each of the common types.
        macro_rules! loops { ($($kind:ident)*) => {
            match (fields[0].kind, fields[1].kind) {
                $((Kind::Str, Kind::$kind) => {
                    entries(p, f, list, w, room, depth, Some(Kind::$kind))
                })*
                _ => entries(p, f, list, w, room, depth, None),
            }
        }}
        loops!(Str F64 V64 V32 Bool)
    }
}
/// `short` is the kind of the values, if the keys are text and the entries may be
/// short.
#[inline(always)]
unsafe fn entries(
    mut p: *mut u8,
    f: &Field,
    list: *const List,
    w: &mut Out,
    room: usize,
    depth: usize,
    short: Option<Kind>,
) -> *mut u8 {
    // SAFETY: the entries are initialized. Every step leaves `ROOM` bytes.
    unsafe {
        let (list, shape) = (*list, Shape::of(f));
        let hidden = hidden(list);
        // An entry counts as a level. If that is too deep, `entry` says so.
        let fits = depth + w.groups < DEPTH;
        for i in 0..list.len as usize {
            if is_hidden(hidden, i) {
                continue;
            }
            if let (Some(kind), true) = (short, fits) {
                let (offset, width) = Shape::places(Kind::Str, kind);
                let entry = list.ptr.add(i * width);
                let q = short_entry(p, f.tag, entry, kind, shape.value, offset, w, room);
                if !q.is_null() {
                    p = q;
                    continue;
                }
            }
            p = entry(
                p,
                f.tag,
                list.ptr.add(i * shape.width),
                shape,
                w,
                room,
                depth,
            );
            if w.failed() {
                break;
            }
        }
        p
    }
}
/// Writes an entry whose length takes one byte, and is known before. Null if it
/// may be longer.
#[inline(always)]
unsafe fn short_entry(
    p: *mut u8,
    tag: Tag,
    entry: *const u8,
    kind: Kind,
    value: &Field,
    offset: usize,
    w: &mut Out,
    room: usize,
) -> *mut u8 {
    // SAFETY: as in `entries`. A key and a number take at most 2 + 64 + 11 bytes.
    unsafe {
        let (key, v) = (&*entry.cast::<Str>(), entry.add(offset));
        let n = key.len as usize;
        let text = if kind == Kind::Str {
            (*v.cast::<Str>()).len as usize
        } else {
            0
        };
        if n > 64 || text > 56 {
            return ptr::null_mut();
        }
        let length = put_tag(p, tag);
        let body = w.need(length.add(1), 128 + room);
        let length = body.sub(1);
        body.cast::<[u8; 2]>().write([0x0a, n as u8]);
        copy(key.ptr, body.add(2), n);
        let at = body.add(2 + n);
        *at = value.tag.bits() as u8;
        let end = if kind == Kind::Str {
            *at.add(1) = text as u8;
            copy((*v.cast::<Str>()).ptr, at.add(2), text);
            at.add(2 + text)
        } else {
            put_scalar(at.add(1), kind, value, v)
        };
        *length = (end.addr() - body.addr()) as u8;
        end
    }
}
#[inline(never)]
unsafe fn entry(
    p: *mut u8,
    tag: Tag,
    entry: *const u8,
    shape: Shape,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: as in `entries`.
    unsafe {
        let Some((body, start)) = w.open(put_tag(p, tag), depth) else {
            return p;
        };
        let (key, value) = (shape.key, shape.value);
        let p = w.need(body, ROOM);
        let p = one(p, key.kind, key, entry, w, ROOM, depth + 1);
        let v = entry.add(shape.offset);
        let p = one(p, value.kind, value, v, w, ROOM, depth + 1);
        let p = w.close(p, start, depth);
        w.need(p, room)
    }
}

/// The length that `to_vec` would return, without writing anything.
pub unsafe fn encoded_len(m: *const Node, t: &'static Table) -> Result<usize, Failure> {
    // SAFETY: by the contract.
    unsafe { len_with(m, t, false) }
}
/// The length that `to_vec_partial` would return.
pub unsafe fn encoded_len_partial(m: *const Node, t: &'static Table) -> Result<usize, Failure> {
    // SAFETY: by the contract.
    unsafe { len_with(m, t, true) }
}
unsafe fn len_with(m: *const Node, t: &'static Table, partial: bool) -> Result<usize, Failure> {
    // SAFETY: by the contract.
    let len = unsafe { body_len(m, t, 0, partial)? };
    if len > MAX_LEN {
        Err(Failure::TooLong)
    } else {
        Ok(len)
    }
}
unsafe fn body_len(
    m: *const Node,
    t: &'static Table,
    depth: usize,
    partial: bool,
) -> Result<usize, Failure> {
    // SAFETY: as in `by_table`. The depth is bounded, so recursion is too.
    unsafe {
        if !(*m).src.is_null() {
            return Ok((*m).src_len as usize);
        }
        if depth > DEPTH {
            return Err(Failure::Depth);
        }
        if !partial && !t.complete(m) {
            return Err(Failure::Incomplete);
        }
        let mut n = 0;
        let with_len = |n: usize| varint_len(n as u64) + n;
        for f in Present::new(m, t) {
            let v = at::<u8>(m, f.offset);
            if f.is(Field::MAP) {
                n += map_len(f, *v.cast(), depth, partial)?;
                continue;
            }
            if f.is(Field::REPEATED) && (*v.cast::<List>()).is_run() {
                n += (*v.cast::<List>()).run_bytes().len();
                continue;
            }
            let (first, len, tag) = if f.is(Field::REPEATED) {
                let list = *v.cast::<List>();
                (list.ptr, list.len as usize, f.tag.len())
            } else if f.is(Field::IMPLICIT) && is_zero(f.kind, v) {
                continue;
            } else {
                (v, 1, f.tag.len())
            };
            if len == 0 {
                continue;
            }
            let packed = f.is(Field::PACKED);
            n += if packed { tag } else { tag * len };
            match f.kind {
                Kind::Str | Kind::Bytes => {
                    let list = slice::from_raw_parts(first.cast::<Str>(), len);
                    n += list.iter().map(|s| with_len(s.len as usize)).sum::<usize>();
                }
                Kind::Msg | Kind::Group => {
                    for &c in slice::from_raw_parts(first.cast::<*const Node>(), len) {
                        let body = body_len(c, f.table(), depth + 1, partial)?;
                        n += if f.kind == Kind::Msg {
                            with_len(body)
                        } else {
                            body + tag
                        };
                    }
                }
                kind => {
                    let bytes = match kind {
                        Kind::F32 | Kind::F64 => len * kind.width(),
                        _ => (0..len)
                            .map(|i| varint_len(varint_of(f, first.add(i * kind.width()))))
                            .sum(),
                    };
                    n += if packed { with_len(bytes) } else { bytes };
                }
            }
        }
        n += extension::items_len(m, |m, t, more| body_len(m, t, depth + more, partial))?;
        Ok(n + unknown_runs(m).map(<[u8]>::len).sum::<usize>())
    }
}

unsafe fn map_len(f: &Field, list: List, depth: usize, partial: bool) -> Result<usize, Failure> {
    // SAFETY: as in `body_len`.
    unsafe {
        let (shape, hidden) = (Shape::of(f), hidden(list));
        let mut n = 0;
        for i in (0..list.len as usize).filter(|&i| !is_hidden(hidden, i)) {
            let entry = list.ptr.add(i * shape.width);
            let mut body = 0;
            for (f, v) in [(shape.key, entry), (shape.value, entry.add(shape.offset))] {
                let len = match f.kind {
                    Kind::Msg | Kind::Group => body_len(*v.cast(), f.table(), depth + 2, partial)?,
                    Kind::Str | Kind::Bytes => (*v.cast::<Str>()).len as usize,
                    Kind::F32 | Kind::F64 => f.kind.width(),
                    _ => varint_len(varint_of(f, v)),
                };
                body += f.tag.len() + len;
                if matches!(f.kind, Kind::Msg | Kind::Str | Kind::Bytes) {
                    body += varint_len(len as u64);
                } else if f.kind == Kind::Group {
                    body += f.tag.len();
                }
            }
            n += f.tag.len() + varint_len(body as u64) + body;
        }
        Ok(n)
    }
}

/// Used by tests and tools: makes every message forget its input.
pub unsafe fn forget_input(m: *mut Node, t: &'static Table) {
    let mut todo = vec![(m.cast_const(), t)];
    while let Some((m, t)) = todo.pop() {
        let m = m.cast_mut();
        // SAFETY: by the contract, with exclusive access.
        unsafe {
            (*m).src = ptr::null();
            all_children(m, t, &mut todo);
        }
    }
}
