//! The layout of a message, and access to its fields.
//!
//! # Safety
//!
//! `m` is a live node, `h` the header of the block that owns it. A [`Slot`]
//! belongs to the table of `m`, and `T` is the type that its kind stores.
//! Functions that change something need the only access to the whole message.
//! No Rust reference to a node may be live across them.
use super::block::{Header, SLACK, copy_exact, up8};
use super::copy;
use super::extension;
use super::table::{Field, Table};
use std::ptr;

/// The start of every message. Only this and the presence words after it are
/// always initialized.
#[repr(C)]
pub struct Node {
    /// Bit i: field i is present. Bit 63: there are unknown fields or extensions.
    pub has: u64,
    /// Newest run of unknown fields. The runs form a ring, see [`Unknown`].
    pub unknown: *mut Unknown,
    /// The unchanged body on the wire, or null.
    pub src: *const u8,
    pub src_len: u32,
    /// Used by the parser. See `parse::context`.
    pub(super) state: u32,
}
pub const UNKNOWN: u64 = 1 << 63;

/// A string. With capacity 0 it points into input that must not be written to.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Str {
    pub ptr: *const u8,
    pub len: u32,
    pub cap: u32,
}
/// A plain array: scalars, [`Str`]s or pointers to nodes.
///
/// A list of strings has a second form, for which `cap` has its top bit set: see
/// [`list`](super::list). A map uses this struct for an array of its entries, see
/// [`map`](super::map).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct List {
    pub ptr: *mut u8,
    pub len: u32,
    pub cap: u32,
}
/// Adjacent unknown fields, tags included. The oldest one in the ring can be the
/// head of the [extensions](super::extension) instead.
///
/// Example: fields 20 and 21 are unknown, and a known field is between them. That
/// makes the runs A, `a0 01 05`, and B, `a8 01 06`:
///
/// ```text
/// Node::unknown ->  B -> A -> B     `next` of the newest is the oldest
/// then run C:       C -> A -> B -> C
/// then extensions:  C -> H -> A -> B -> C
/// only extensions:  H -> H
/// ```
///
/// The node points to the newest run, so adding one and finding the oldest both
/// take one step. Three things have to stay true:
///
/// - Without [`UNKNOWN`] in `has`, `Node::unknown` is not read. The parser leaves it
///   uninitialized.
/// - The head H is the oldest, or `extension::head` does not find it. A new run goes
///   behind the newest, and H goes in front of A without becoming the newest.
/// - H has no bytes: its `ptr` is null and its `len` is a mark. Read the runs with
///   `unknown_items`, which leaves it out.
///
/// The tests `programs_agree_with_a_plain_struct`, for extensions, and
/// `agrees_with_reflection` find a broken ring.
#[repr(C)]
pub struct Unknown {
    pub next: *mut Unknown,
    pub ptr: *const u8,
    pub len: usize,
}

/// Readable bytes behind an empty string.
static PAD: [u8; SLACK] = [0; SLACK];
impl Str {
    pub const EMPTY: Str = Str {
        ptr: (&raw const PAD).cast(),
        len: 0,
        cap: 0,
    };
    /// # Safety
    /// The string is live for `'a`.
    #[inline(always)]
    pub unsafe fn as_slice<'a>(self) -> &'a [u8] {
        // SAFETY: `ptr` is never null.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len as usize) }
    }
}
impl List {
    pub const EMPTY: List = List {
        ptr: ptr::null_mut(),
        len: 0,
        cap: 0,
    };
    /// # Safety
    /// `T` is the element type, and the list is live for `'a`.
    #[inline(always)]
    pub unsafe fn as_slice<'a, T>(self) -> &'a [T] {
        debug_assert!(!self.is_run(), "use `list::strings`");
        if self.len == 0 {
            return &[];
        }
        // SAFETY: by the contract. The first `len` elements are initialized.
        unsafe { std::slice::from_raw_parts(self.ptr.cast::<T>(), self.len as usize) }
    }
}

/// Bytes behind [`unset`]. No table may need more for its presence words.
pub(super) const UNSET: usize = 2048;
#[repr(align(8))]
struct Zero(#[expect(dead_code, reason = "only its address is used")] [u8; UNSET]);
static ZERO: Zero = Zero([0; UNSET]);
/// Stands for a child that is not set. All presence bits are zero, for up to
/// 16,000 fields. Only its presence words are there, not its fields.
#[inline(always)]
pub fn unset() -> *const Node {
    (&raw const ZERO).cast()
}

/// Where a field is: for accessors, which know it when they are compiled.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub offset: u32,
    pub index: u32,
}
impl Slot {
    pub const fn new(offset: usize, index: usize) -> Slot {
        Slot {
            offset: offset as u32,
            index: index as u32,
        }
    }
    pub fn of(t: &Table, index: usize) -> Slot {
        Slot {
            offset: t.fields[index].offset,
            index: index as u32,
        }
    }
}

/// Presence word `i` after the node.
#[inline(always)]
pub unsafe fn word(m: *const Node, i: usize) -> *mut u64 {
    // SAFETY: the words follow the node.
    unsafe { m.cast_mut().add(1).cast::<u64>().add(i) }
}
#[inline(always)]
pub unsafe fn has(m: *const Node, index: usize) -> bool {
    // SAFETY: see the module.
    unsafe {
        if index < 63 {
            (*m).has >> index & 1 != 0
        } else {
            *word(m, (index - 63) / 64) >> ((index - 63) % 64) & 1 != 0
        }
    }
}
/// The presence word with the field at `index`, and its bit.
#[inline(always)]
unsafe fn presence(m: *mut Node, index: usize) -> (*mut u64, u64) {
    // SAFETY: see the module.
    unsafe {
        if index < 63 {
            (&raw mut (*m).has, 1 << index)
        } else {
            (word(m, (index - 63) / 64), 1 << ((index - 63) % 64))
        }
    }
}
/// Volatile, so that it stays a store of the whole word. The compiler would write
/// only the byte with the bit. The next test of another field then waits until
/// that byte is in the cache, since a store cannot be forwarded to a wider load.
#[inline(always)]
pub(super) unsafe fn mark(m: *mut Node, index: usize) {
    // SAFETY: see the module.
    unsafe {
        let (word, bit) = presence(m, index);
        word.write_volatile(*word | bit);
    }
}
#[inline(always)]
unsafe fn unmark(m: *mut Node, index: usize) {
    // SAFETY: see the module.
    unsafe {
        let (word, bit) = presence(m, index);
        word.write_volatile(*word & !bit);
    }
}
/// The address of a field. Reading it needs presence.
#[inline(always)]
pub unsafe fn at<T>(m: *const Node, offset: u32) -> *mut T {
    // SAFETY: the offset lies inside the node's allocation.
    unsafe { m.cast_mut().cast::<u8>().add(offset as usize).cast() }
}

/// The present fields of a node, in order.
pub struct Present {
    m: *const Node,
    fields: &'static [Field],
    bits: u64,
    base: usize,
}
impl Present {
    #[inline(always)]
    pub unsafe fn new(m: *const Node, t: &'static Table) -> Present {
        // SAFETY: see the module.
        Present {
            m,
            fields: t.fields,
            bits: unsafe { (*m).has } & !UNKNOWN,
            base: 0,
        }
    }
}
impl Iterator for Present {
    type Item = &'static Field;
    #[inline(always)]
    fn next(&mut self) -> Option<&'static Field> {
        while self.bits == 0 {
            let next = if self.base == 0 { 63 } else { self.base + 64 };
            if next >= self.fields.len() {
                return None;
            }
            self.base = next;
            // SAFETY: a table with more fields has that word.
            self.bits = unsafe { *word(self.m, (next - 63) / 64) };
        }
        let i = self.base + self.bits.trailing_zeros() as usize;
        self.bits &= self.bits - 1;
        // SAFETY: only bits of fields are ever set.
        Some(unsafe { self.fields.get_unchecked(i) })
    }
}

/// Makes `m` an empty message.
#[inline(always)]
pub unsafe fn clear_node(m: *mut Node, words: u32) {
    // SAFETY: the node and its words are allocated.
    unsafe {
        m.write(Node {
            has: 0,
            unknown: ptr::null_mut(),
            src: ptr::null(),
            src_len: 0,
            state: 0,
        });
        if words != 0 {
            word(m, 0).write_bytes(0, words as usize);
        }
    }
}
#[inline(always)]
pub unsafe fn new_node(h: *mut Header, t: &Table) -> *mut Node {
    // SAFETY: `alloc` returns `size` bytes.
    unsafe {
        let m = Header::alloc(h, t.size as usize).cast();
        clear_node(m, t.words);
        m
    }
}

// ---------------------------------------------------------------- reading

#[inline(always)]
pub unsafe fn get<T: Copy>(m: *const Node, s: Slot, default: T) -> T {
    // SAFETY: a present field is initialized.
    unsafe {
        if has(m, s.index as usize) {
            *at(m, s.offset)
        } else {
            default
        }
    }
}
#[inline(always)]
pub unsafe fn bytes<'a>(m: *const Node, s: Slot, default: &'static [u8]) -> &'a [u8] {
    // SAFETY: as above.
    unsafe {
        if has(m, s.index as usize) {
            (*at::<Str>(m, s.offset)).as_slice()
        } else {
            default
        }
    }
}
/// The child, or [`unset`].
#[inline(always)]
pub unsafe fn child(m: *const Node, s: Slot) -> *const Node {
    // SAFETY: as above.
    unsafe { get(m, s, unset()) }
}
#[inline(always)]
pub unsafe fn list(m: *const Node, s: Slot) -> List {
    // SAFETY: as above.
    unsafe { get(m, s, List::EMPTY) }
}

// ---------------------------------------------------------------- writing

/// Every change goes through here: the input no longer describes `m`. Callers
/// that hold a child have done the same to its parents.
#[inline(always)]
pub unsafe fn touch(m: *mut Node) {
    // SAFETY: see the module.
    unsafe { (*m).src = ptr::null() }
}
#[inline(always)]
pub unsafe fn set<T>(m: *mut Node, s: Slot, v: T) {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        mark(m, s.index as usize);
        at::<T>(m, s.offset).write(v);
    }
}
/// Call before setting a member of a oneof: removes the other one.
#[inline(always)]
pub unsafe fn select(h: *mut Header, m: *mut Node, f: &Field, t: &'static Table) {
    // SAFETY: see the module.
    unsafe {
        if (*m).has & f.others != 0 || !f.others_wide.is_empty() {
            select_cold(h, m, f, t);
        }
    }
}
#[cold]
#[inline(never)]
unsafe fn select_cold(h: *mut Header, m: *mut Node, f: &Field, t: &'static Table) {
    // SAFETY: the masks hold bits of fields only.
    unsafe {
        let old = (*m).has & f.others;
        if old != 0 {
            clear(h, m, old.trailing_zeros() as usize, t);
        }
        for &(i, bits) in f.others_wide {
            let old = *word(m, i as usize) & bits;
            if old != 0 {
                clear(
                    h,
                    m,
                    63 + i as usize * 64 + old.trailing_zeros() as usize,
                    t,
                );
            }
        }
    }
}
/// Removes a scalar.
#[inline(always)]
pub unsafe fn clear_scalar(m: *mut Node, s: Slot) {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        unmark(m, s.index as usize);
    }
}
/// Removes a field of any kind.
#[inline(never)]
pub unsafe fn clear(h: *mut Header, m: *mut Node, index: usize, t: &'static Table) {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        if has(m, index) {
            Header::waste(h, copy::owned_bytes(m, &t.fields[index]));
            unmark(m, index);
        }
    }
}
/// Removes all unknown fields. Extensions stay.
pub unsafe fn clear_unknown(m: *mut Node) {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        if (*m).has & UNKNOWN != 0 {
            let first = (*(*m).unknown).next;
            if extension::is_head(first) {
                (*first).next = first;
                (*m).unknown = first;
            } else {
                (*m).has &= !UNKNOWN;
            }
        }
    }
}

#[inline(always)]
pub unsafe fn set_bytes(h: *mut Header, m: *mut Node, s: Slot, v: &[u8]) {
    // SAFETY: see the module.
    unsafe {
        let place = at::<Str>(m, s.offset);
        if !has(m, s.index as usize) {
            place.write(Str::EMPTY);
        }
        touch(m);
        mark(m, s.index as usize);
        put(h, place, v);
    }
}
/// [`set_bytes`] for a buffer that the message can keep.
pub unsafe fn set_buffer(h: *mut Header, m: *mut Node, s: Slot, v: Vec<u8>) {
    // SAFETY: see the module.
    unsafe {
        let place = at::<Str>(m, s.offset);
        if !has(m, s.index as usize) {
            place.write(Str::EMPTY);
        }
        touch(m);
        mark(m, s.index as usize);
        put_buffer(h, place, v);
    }
}
/// Replaces a string that is initialized. It keeps its space where `v` fits.
///
/// # Panics
/// When `v` is longer than [`MAX_LEN`](super::MAX_LEN).
#[inline(always)]
pub unsafe fn put(h: *mut Header, place: *mut Str, v: &[u8]) {
    // SAFETY: space with a capacity belongs to this message alone.
    unsafe {
        if v.len() > (*place).cap as usize {
            put_new(h, place, v.len());
        }
        copy_exact(v.as_ptr(), (*place).ptr.cast_mut(), v.len());
        (*place).len = v.len() as u32;
    }
}
#[inline(always)]
unsafe fn put_new(h: *mut Header, place: *mut Str, len: usize) {
    // SAFETY: as in `put`.
    unsafe {
        assert!(len <= super::MAX_LEN, "string is longer than 2 GiB");
        let cap = (*place).cap as usize;
        let want = if cap == 0 {
            up8(len)
        } else {
            Header::waste(h, cap);
            up8(len.max((cap * 2).min(super::MAX_LEN)))
        };
        (*place).ptr = Header::alloc(h, want);
        (*place).cap = want as u32;
    }
}

/// From this length on a buffer that a program gives away is kept instead of
/// copied.
pub const KEEP_FROM: usize = 2048;
/// Whether [`put_buffer`] would keep a buffer. A value that fits the space of
/// the old one is copied there, so that many changes need no new memory.
#[inline(always)]
pub unsafe fn keeps(place: *const Str, len: usize) -> bool {
    // SAFETY: the string is initialized.
    unsafe { len >= KEEP_FROM && len > (*place).cap as usize }
}
/// [`put`] for a buffer that the message can keep.
///
/// # Panics
/// As `put`.
pub unsafe fn put_buffer(h: *mut Header, place: *mut Str, v: Vec<u8>) {
    // SAFETY: as in `put`. The message owns the buffer from here on.
    unsafe {
        let (len, capacity) = (v.len(), v.capacity());
        if !keeps(place, len) || capacity / 2 > len || capacity > super::MAX_LEN {
            return put(h, place, &v);
        }
        Header::waste(h, (*place).cap as usize);
        *place = Str {
            ptr: Header::keep_buffer(h, v),
            len: len as u32,
            cap: capacity as u32,
        };
    }
}

/// The child of a singular message field, created when it is missing. For a
/// oneof member call [`select`] first.
#[inline(always)]
pub unsafe fn child_mut(h: *mut Header, m: *mut Node, s: Slot, t: &Table) -> *mut Node {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        let place = at::<*mut Node>(m, s.offset);
        if !has(m, s.index as usize) {
            place.write(new_node(h, t));
            mark(m, s.index as usize);
        }
        *place
    }
}
/// Sets a child whose memory was joined to `h`. `t` is the table of `m`.
#[inline(always)]
pub unsafe fn set_child(
    h: *mut Header,
    m: *mut Node,
    s: Slot,
    child: *mut Node,
    t: &'static Table,
) {
    // SAFETY: see the module.
    unsafe {
        if has(m, s.index as usize) {
            clear(h, m, s.index as usize, t);
        }
        set(m, s, child);
    }
}

/// The list of a repeated field for changes. An empty list may stay present.
#[inline(always)]
pub unsafe fn list_mut(m: *mut Node, s: Slot) -> *mut List {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        let list = at::<List>(m, s.offset);
        if !has(m, s.index as usize) {
            list.write(List::EMPTY);
            mark(m, s.index as usize);
        }
        list
    }
}
/// Space for one more element, which the caller has to write.
#[inline(always)]
pub unsafe fn push<T>(h: *mut Header, list: *mut List) -> *mut T {
    // SAFETY: after `reserve` there is space for another element.
    unsafe {
        // The capacity of a run of strings is negative here.
        if (*list).len as i32 >= (*list).cap as i32 {
            reserve(h, list, 1, size_of::<T>());
        }
        let p = (*list).ptr.cast::<T>().add((*list).len as usize);
        (*list).len += 1;
        p
    }
}
/// Space for `extra` more elements of `width` bytes. The old array stays
/// readable.
///
/// # Panics
/// When the list would have more than `i32::MAX` elements.
#[inline(never)]
pub unsafe fn reserve(h: *mut Header, list: *mut List, extra: usize, width: usize) {
    /// Elements in the first array.
    const FIRST: usize = 4;
    // SAFETY: the old elements are copied to space that is large enough.
    unsafe {
        if (*list).cap == 0 && extra <= FIRST {
            (*list).ptr = Header::alloc(h, up8(FIRST * width));
            (*list).cap = FIRST as u32;
            return;
        }
        if (*list).is_run() {
            return super::list::array(h, list, extra);
        }
        let List { ptr: old, len, cap } = *list;
        let (len, cap) = (len as usize, cap as usize);
        if cap - len >= extra {
            return;
        }
        let need = len.checked_add(extra).filter(|&n| n <= super::MAX_LEN);
        let new = need.map(|n| n.max((cap * 2).min(super::MAX_LEN)).max(FIRST));
        let sizes = new.and_then(|n| Some((n, n.checked_mul(width)?.checked_next_multiple_of(8)?)));
        let Some((new, bytes)) = sizes else {
            capacity_overflow()
        };
        let old_bytes = up8(cap * width);
        let more = bytes - old_bytes;
        // Grow in place at the end of the used space.
        let last = cap != 0 && ptr::eq(old.add(old_bytes), (*h).cur);
        if last && (*h).end.addr() - (*h).cur.addr() >= more {
            (*h).cur = (*h).cur.add(more);
        } else {
            let p = Header::alloc(h, bytes);
            if len != 0 {
                ptr::copy_nonoverlapping(old, p, len * width);
            }
            Header::waste(h, old_bytes);
            (*list).ptr = p;
        }
        (*list).cap = new as u32;
    }
}
#[cold]
#[expect(clippy::panic, reason = "as in Vec")]
pub(super) fn capacity_overflow() -> ! {
    panic!("list is too long")
}

/// The runs of unknown fields, oldest first.
pub unsafe fn unknown_runs<'a>(m: *const Node) -> impl Iterator<Item = &'a [u8]> {
    // SAFETY: the bytes live as long as the message.
    unsafe { unknown_items(m).map(|(run, len)| std::slice::from_raw_parts(run, len)) }
}
/// As [`unknown_runs`], with pointers that may be read past the end of a run,
/// for the padding there.
pub(super) unsafe fn unknown_items(m: *const Node) -> impl Iterator<Item = (*const u8, usize)> {
    // SAFETY: bit 63 gates the ring. Its runs are live as long as the message.
    unsafe {
        let mut last = if (*m).has & UNKNOWN != 0 {
            (*m).unknown
        } else {
            ptr::null_mut()
        };
        let mut next = if last.is_null() { last } else { (*last).next };
        if !next.is_null() && extension::is_head(next) {
            if next == last {
                last = ptr::null_mut();
            }
            next = if last.is_null() { last } else { (*next).next };
        }
        std::iter::from_fn(move || {
            if next.is_null() {
                return None;
            }
            let run = next;
            next = if run == last {
                ptr::null_mut()
            } else {
                (*run).next
            };
            Some(((*run).ptr, (*run).len))
        })
    }
}
/// Adds a run at the end of the ring. `ptr` stays valid as long as the message.
#[inline(always)]
pub(super) unsafe fn link_unknown(m: *mut Node, run: *mut Unknown, ptr: *const u8, len: usize) {
    // SAFETY: `run` is fresh memory.
    unsafe {
        let next = if (*m).has & UNKNOWN != 0 {
            let first = (*(*m).unknown).next;
            (*(*m).unknown).next = run;
            first
        } else {
            run
        };
        run.write(Unknown { next, ptr, len });
        (*m).unknown = run;
        (*m).has |= UNKNOWN;
    }
}
/// Appends unknown fields. `v` must be valid wire bytes.
pub unsafe fn push_unknown(h: *mut Header, m: *mut Node, v: &[u8]) {
    // SAFETY: see the module.
    unsafe {
        touch(m);
        if v.is_empty() {
            return;
        }
        let p = Header::alloc(h, v.len());
        ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
        let run = Header::alloc(h, size_of::<Unknown>()).cast();
        link_unknown(m, run, p, v.len());
    }
}
