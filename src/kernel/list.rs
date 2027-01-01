//! Repeated fields: what programs do with them.
//!
//! A [`List`] is an array of numbers, [`Str`]s or pointers to messages. Strings
//! have a second form. A run of `RUN_MIN` or more strings of one length below
//! 128, all in one piece of input, stays there: `ptr` is the first string, and
//! the next one starts after a tag byte and a length byte. Such a run costs
//! nothing to parse and is written with one copy. The first change makes it an
//! array. So strings of a list are read with [`string`] and [`strings`], never
//! through `ptr`.
//!
//! `cap` tells the forms apart. Its top bit is set for a run only, because no array
//! has more than `i32::MAX` elements. For example, 16 times `3a 02 61 62` at address
//! 1000 is a list of 16 strings `ab` in field 7:
//!
//! ```text
//! List { ptr: 1002, len: 16, cap: 0x8000_0002 }    0x8000_0000 | length 2
//! string i is at 1002 + 4 * i, all bytes are 1000..1064
//! ```
//!
//! A push compares `len >= cap` as `i32`. The capacity of a run is negative then, so
//! the list counts as full, and [`reserve`] makes an array of 16 [`Str`]s first. As
//! `u32` there would seem to be space for two billion more, and the push would write
//! over the input. The test `equal_strings_are_read_in_all_ways` finds that. Code that
//! uses `cap` as a number of elements calls `List::capacity`, or has tested `is_run`.
//!
//! # Safety
//!
//! `list` is the list of a live message, `h` is that message's header, and `T`
//! or the name of a function fits the kind of the elements. Functions that take
//! `h` change the list, and need the only access to the message. They mark no
//! node as changed: [`node::list_mut`](super::node::list_mut), which returns
//! the list, did that.
//!
//! An index is checked with a panic, as in a slice.
use super::block::{Header, SLACK, copy_exact, up8};
use super::copy;
use super::node::{List, Node, Str, new_node, put, touch};
use super::table::{Field, Kind, Table};
use std::marker::PhantomData;
use std::ptr;

pub use super::node::{push, reserve};

/// Shortest run that stays undivided.
pub(super) const RUN_MIN: usize = 16;
/// In `List::cap`, for a run. The low bits are the length of each string.
const RUN: u32 = 1 << 31;
/// Fewer than [`SLACK`] bytes may be readable behind the run. See `List::divide`.
const TIGHT: u32 = 1 << 30;
/// Bytes before each string of a run: tag and length.
pub(super) const RUN_HEAD: usize = 2;

impl List {
    /// A run of `len` strings of `each` bytes in input, the first at `ptr`.
    pub(super) fn run(ptr: *const u8, len: usize, each: usize, tight: bool) -> List {
        debug_assert!(each < 128 && len >= RUN_MIN);
        List {
            ptr: ptr.cast_mut(),
            len: len as u32,
            cap: RUN | if tight { TIGHT } else { 0 } | each as u32,
        }
    }
    #[inline(always)]
    pub(super) fn is_run(self) -> bool {
        self.cap & RUN != 0
    }
    /// Length of each string of a run.
    #[inline(always)]
    pub(super) fn each(self) -> usize {
        (self.cap & 127) as usize
    }
    /// All bytes of a run, from its first tag on.
    pub(super) unsafe fn run_bytes<'a>(self) -> &'a [u8] {
        // SAFETY: a head comes before every string of a run.
        unsafe {
            let n = self.len as usize * (self.each() + RUN_HEAD);
            std::slice::from_raw_parts(self.ptr.sub(RUN_HEAD), n)
        }
    }
    /// Elements that fit. A run has no space of its own.
    #[inline(always)]
    pub(super) fn capacity(self) -> usize {
        if self.is_run() { 0 } else { self.cap as usize }
    }
    /// Writes the strings of a run to an array. The last ones get space from
    /// `alloc` if a wide copy of them could leave the input. False when it
    /// returns null.
    pub(super) unsafe fn divide(
        self,
        to: *mut Str,
        mut alloc: impl FnMut(usize) -> *mut u8,
    ) -> bool {
        let (each, step) = (self.each(), self.each() + RUN_HEAD);
        let len = self.len as usize;
        let near = if self.cap & TIGHT != 0 {
            len.min(SLACK / step + 1)
        } else {
            0
        };
        for i in 0..len {
            // SAFETY: the array has space for all. The strings are in input.
            unsafe {
                let mut s = Str {
                    ptr: self.ptr.add(i * step),
                    len: each as u32,
                    cap: 0,
                };
                if i >= len - near && each != 0 {
                    let copy = alloc(up8(each));
                    if copy.is_null() {
                        return false;
                    }
                    copy_exact(s.ptr, copy, each);
                    s.ptr = copy;
                    s.cap = up8(each) as u32;
                } else if each == 0 {
                    s = Str::EMPTY;
                }
                to.add(i).write(s);
            }
        }
        true
    }
}

// ---------------------------------------------------------------- reading

/// Element `i` of a list of numbers or messages.
#[inline(always)]
pub unsafe fn get<T: Copy>(list: List, i: usize) -> T {
    // SAFETY: by the contract.
    unsafe { list.as_slice::<T>()[i] }
}
#[inline(always)]
pub unsafe fn string<'a>(list: List, i: usize) -> &'a [u8] {
    assert!(i < list.len as usize, "index {i} of {}", list.len);
    // SAFETY: the index was checked. Strings of a run are `each` bytes long.
    unsafe {
        if list.is_run() {
            let at = list.ptr.add(i * (list.each() + RUN_HEAD));
            return std::slice::from_raw_parts(at, list.each());
        }
        (*list.ptr.cast::<Str>().add(i)).as_slice()
    }
}

/// The strings of a list, in order.
#[derive(Clone)]
pub struct Strings<'a> {
    at: *const u8,
    left: usize,
    /// Length and distance of the strings of a run. The distance is 0 for an
    /// array.
    each: usize,
    step: usize,
    list: PhantomData<&'a [u8]>,
}
// SAFETY: shared bytes that nobody changes for `'a`.
unsafe impl Send for Strings<'_> {}
// SAFETY: as above.
unsafe impl Sync for Strings<'_> {}

/// The caller chooses `'a`: the list does not change for that long.
#[inline(always)]
pub unsafe fn strings<'a>(list: List) -> Strings<'a> {
    let (each, step) = if list.is_run() {
        (list.each(), list.each() + RUN_HEAD)
    } else {
        (0, 0)
    };
    Strings {
        at: list.ptr,
        left: list.len as usize,
        each,
        step,
        list: PhantomData,
    }
}
impl<'a> Strings<'a> {
    /// # Safety
    /// `i` is below `left`.
    #[inline(always)]
    unsafe fn peek(&self, i: usize) -> &'a [u8] {
        // SAFETY: `at` is the first of `left` live elements.
        unsafe {
            if self.step != 0 {
                return std::slice::from_raw_parts(self.at.add(i * self.step), self.each);
            }
            (*self.at.cast::<Str>().add(i)).as_slice()
        }
    }
    #[inline(always)]
    fn skip_front(&mut self, n: usize) {
        let step = if self.step != 0 {
            self.step
        } else {
            size_of::<Str>()
        };
        // After the last string of a run this may be past the input.
        self.at = self.at.wrapping_add(n * step);
        self.left -= n;
    }
}
impl<'a> Iterator for Strings<'a> {
    type Item = &'a [u8];
    #[inline(always)]
    fn next(&mut self) -> Option<&'a [u8]> {
        if self.left == 0 {
            return None;
        }
        // SAFETY: at least one is left.
        let item = unsafe { self.peek(0) };
        self.skip_front(1);
        Some(item)
    }
    #[inline(always)]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
    #[inline(always)]
    fn nth(&mut self, n: usize) -> Option<&'a [u8]> {
        self.skip_front(n.min(self.left));
        self.next()
    }
    // One test of the form for all elements.
    #[inline(always)]
    fn fold<A, F: FnMut(A, &'a [u8]) -> A>(self, mut acc: A, mut f: F) -> A {
        // SAFETY: as in `peek`.
        unsafe {
            if self.step != 0 {
                for i in 0..self.left {
                    let at = self.at.add(i * self.step);
                    acc = f(acc, std::slice::from_raw_parts(at, self.each));
                }
            } else {
                for i in 0..self.left {
                    acc = f(acc, (*self.at.cast::<Str>().add(i)).as_slice());
                }
            }
        }
        acc
    }
}
impl DoubleEndedIterator for Strings<'_> {
    #[inline(always)]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.left = self.left.checked_sub(1)?;
        // SAFETY: this element was the last one.
        Some(unsafe { self.peek(self.left) })
    }
}
impl ExactSizeIterator for Strings<'_> {}
impl std::iter::FusedIterator for Strings<'_> {}

// ---------------------------------------------------------------- writing

/// Replaces element `i` of a list of numbers.
#[inline(always)]
pub unsafe fn set<T: Copy>(list: *mut List, i: usize, v: T) {
    // SAFETY: the index is checked.
    unsafe {
        assert!(i < (*list).len as usize, "index {i} of {}", (*list).len);
        (*list).ptr.cast::<T>().add(i).write(v);
    }
}
/// Appends numbers. `from` may be the list itself.
#[inline(always)]
pub unsafe fn extend<T: Copy>(h: *mut Header, list: *mut List, from: &[T]) {
    // SAFETY: `reserve` keeps the old array readable, and makes space.
    unsafe {
        reserve(h, list, from.len(), size_of::<T>());
        if !from.is_empty() {
            let end = (*list).ptr.cast::<T>().add((*list).len as usize);
            ptr::copy_nonoverlapping(from.as_ptr(), end, from.len());
            (*list).len += from.len() as u32;
        }
    }
}
/// Appends `n` copies of a number.
pub unsafe fn extend_with<T: Copy>(h: *mut Header, list: *mut List, n: usize, v: T) {
    // SAFETY: as above.
    unsafe {
        reserve(h, list, n, size_of::<T>());
        let end = (*list).ptr.cast::<T>().add((*list).len as usize);
        for i in 0..n {
            end.add(i).write(v);
        }
        (*list).len += n as u32;
    }
}

/// Keeps the first `len` elements of field `f`. The array keeps its space.
#[inline]
pub unsafe fn truncate(h: *mut Header, list: *mut List, len: usize, f: &Field) {
    // SAFETY: the elements that go are live until here.
    unsafe {
        if len < (*list).len as usize {
            if !f.kind.is_scalar() {
                waste_from(h, list, len, f);
            }
            (*list).len = len as u32;
        }
    }
}
#[inline(always)]
pub unsafe fn clear(h: *mut Header, list: *mut List, f: &Field) {
    // SAFETY: by the contract.
    unsafe { truncate(h, list, 0, f) }
}
/// Counts the space of the elements from `len` on, and ends a run.
#[inline(never)]
unsafe fn waste_from(h: *mut Header, list: *mut List, len: usize, f: &Field) {
    // SAFETY: by the contract of `truncate`.
    unsafe {
        if (*list).is_run() {
            if len < RUN_MIN {
                (*list).len = len as u32;
                array(h, list, 0);
            }
            return;
        }
        let first = (*list).ptr.add(len * f.kind.width());
        let gone = (*list).len as usize - len;
        Header::waste(h, copy::owned_by(first, gone, f));
    }
}

/// Gives a run an array of its own, with space for `extra` more strings.
#[cold]
#[inline(never)]
pub(super) unsafe fn array(h: *mut Header, list: *mut List, extra: usize) {
    // SAFETY: the strings stay where they are, in input.
    unsafe {
        let run = *list;
        *list = List::EMPTY;
        // A sum that is too large panics in `reserve`.
        let room = (run.len as usize).saturating_add(extra);
        if room != 0 {
            reserve(h, list, room, size_of::<Str>());
            run.divide((*list).ptr.cast(), |n| Header::alloc(h, n));
            (*list).len = run.len;
        }
    }
}
/// The array of a list of strings, for changes with [`put`].
#[inline(always)]
pub unsafe fn string_array(h: *mut Header, list: *mut List) -> *mut Str {
    // SAFETY: by the contract.
    unsafe {
        if (*list).is_run() {
            array(h, list, 0);
        }
        (*list).ptr.cast()
    }
}
/// String `i`, for [`put`].
#[inline(always)]
pub unsafe fn string_place(h: *mut Header, list: *mut List, i: usize) -> *mut Str {
    // SAFETY: the index is checked.
    unsafe {
        assert!(i < (*list).len as usize, "index {i} of {}", (*list).len);
        string_array(h, list).add(i)
    }
}
#[inline(always)]
pub unsafe fn set_string(h: *mut Header, list: *mut List, i: usize, v: &[u8]) {
    // SAFETY: by the contract.
    unsafe { put(h, string_place(h, list, i), v) }
}
#[inline(always)]
pub unsafe fn push_string(h: *mut Header, list: *mut List, v: &[u8]) {
    // SAFETY: the new place is initialized before it is used. `put` can panic
    // when `v` is too long, and an empty string is a valid one then.
    unsafe {
        let place = push::<Str>(h, list);
        place.write(Str::EMPTY);
        put(h, place, v);
    }
}
/// Appends copies of the strings of another list, of this or another message.
pub unsafe fn extend_strings(h: *mut Header, list: *mut List, from: List) {
    // SAFETY: `from` keeps its elements: a list that grows copies them.
    unsafe {
        reserve(h, list, from.len as usize, size_of::<Str>());
        strings(from).for_each(|v| push_string(h, list, v));
    }
}

/// Message `i`, for changes.
#[inline(always)]
pub unsafe fn message_mut(list: *mut List, i: usize) -> *mut Node {
    // SAFETY: by the contract.
    unsafe {
        let m = get::<*mut Node>(*list, i);
        touch(m);
        m
    }
}
/// Appends an empty message of type `t`.
#[inline(always)]
pub unsafe fn push_new(h: *mut Header, list: *mut List, t: &Table) -> *mut Node {
    // SAFETY: a new node belongs to `h`.
    unsafe {
        let m = new_node(h, t);
        push::<*mut Node>(h, list).write(m);
        m
    }
}
/// Appends a message whose memory was joined to `h`, without a copy. See
/// [`Owned::give`](super::owned::Owned::give).
#[inline(always)]
pub unsafe fn push_message(h: *mut Header, list: *mut List, m: *mut Node) {
    // SAFETY: by the contract.
    unsafe { push::<*mut Node>(h, list).write(m) }
}
/// Replaces message `i` by one whose memory was joined to `h`.
pub unsafe fn set_message(h: *mut Header, list: *mut List, i: usize, m: *mut Node, f: &Field) {
    // SAFETY: the index is checked.
    unsafe {
        assert!(i < (*list).len as usize, "index {i} of {}", (*list).len);
        let place = (*list).ptr.cast::<*mut Node>().add(i);
        Header::waste(h, copy::owned_by(place.cast(), 1, f));
        place.write(m);
    }
}
/// Appends copies of the messages of another list of the same type `t`.
pub unsafe fn extend_messages(h: *mut Header, list: *mut List, from: List, t: &'static Table) {
    // SAFETY: as in `extend_strings`.
    unsafe {
        reserve(h, list, from.len as usize, size_of::<*mut Node>());
        for &m in from.as_slice::<*const Node>() {
            let copy = copy::node_into(h, m, t);
            push_message(h, list, copy);
        }
    }
}
/// Appends copies of all elements of `from`, which has the same type `f`.
pub unsafe fn extend_field(h: *mut Header, list: *mut List, from: List, f: &Field) {
    // SAFETY: by the contract, with the type that belongs to each kind.
    unsafe {
        match f.kind {
            Kind::Str | Kind::Bytes => extend_strings(h, list, from),
            Kind::Msg | Kind::Group => extend_messages(h, list, from, f.table()),
            kind => match kind.width() {
                1 => extend(h, list, from.as_slice::<u8>()),
                4 => extend(h, list, from.as_slice::<u32>()),
                _ => extend(h, list, from.as_slice::<u64>()),
            },
        }
    }
}
/// Makes the list `n` elements long. New ones are zero, empty or without fields.
pub unsafe fn resize(h: *mut Header, list: *mut List, n: usize, f: &Field) {
    // SAFETY: by the contract. All bits zero are a valid number.
    unsafe {
        truncate(h, list, n, f);
        let more = n - (*list).len as usize;
        match f.kind {
            Kind::Str | Kind::Bytes => extend_with(h, list, more, Str::EMPTY),
            Kind::Msg | Kind::Group => {
                reserve(h, list, more, size_of::<*mut Node>());
                (0..more).for_each(|_| {
                    push_new(h, list, f.table());
                });
            }
            kind => match kind.width() {
                1 => extend_with(h, list, more, 0u8),
                4 => extend_with(h, list, more, 0u32),
                _ => extend_with(h, list, more, 0u64),
            },
        }
    }
}
/// Exchanges two elements.
pub unsafe fn swap(h: *mut Header, list: *mut List, a: usize, b: usize, f: &Field) {
    // SAFETY: the indices are checked. The elements are plain words.
    unsafe {
        let len = (*list).len as usize;
        assert!(a < len && b < len, "index {} of {len}", a.max(b));
        if matches!(f.kind, Kind::Str | Kind::Bytes) {
            string_array(h, list);
        }
        let (ptr, width) = ((*list).ptr, f.kind.width());
        if a != b {
            ptr::swap_nonoverlapping(ptr.add(a * width), ptr.add(b * width), width);
        }
    }
}
