//! Walks over whole trees. None of them recurses: a program may nest messages
//! deeper than the wire allows.
//!
//! # Safety
//!
//! `h` is a live header whose root has the type `t`. Nobody changes the message
//! during the call.
use super::block::{HEADER, Header, copy_exact, out_of_memory, scatter, up8};
use super::index::Index;
use super::list::strings;
use super::map::{self, Shape};
use super::node::{
    List, Node, Present, Str, UNKNOWN, Unknown, at, clear_node, link_unknown, unknown_runs, unset,
};
use super::table::{Field, Kind, Table};
use super::{extension, list};
use std::ptr;

/// Nodes that still have to be visited.
type Todo<P> = Vec<(P, &'static Table)>;

/// Adds the messages in the values of a map to `todo`.
#[inline(always)]
pub(super) unsafe fn entry_messages(list: List, shape: Shape, todo: &mut Todo<*const Node>) {
    // SAFETY: the map is live.
    unsafe {
        if shape.value_is_message() {
            let values = list.ptr.wrapping_add(shape.offset);
            let at = |i| *values.add(i * shape.width).cast::<*const Node>();
            let t = shape.value.table();
            todo.extend((0..list.len as usize).map(|i| (at(i), t)));
        }
    }
}
/// Adds the messages below `m` to `todo`.
#[inline(always)]
pub(super) unsafe fn all_children(m: *const Node, t: &'static Table, todo: &mut Todo<*const Node>) {
    // SAFETY: the message is live. A holder counts as a message.
    unsafe {
        Present::new(m, t).for_each(|f| children(m, f, todo));
        for item in extension::items(m) {
            todo.push((item.node, item.table));
        }
    }
}
/// Adds the messages in a present field to `todo`.
#[inline(always)]
unsafe fn children(m: *const Node, f: &Field, todo: &mut Todo<*const Node>) {
    // SAFETY: the field is present.
    unsafe {
        if !matches!(f.kind, Kind::Msg | Kind::Group) {
        } else if f.is(Field::MAP) {
            entry_messages(*at(m, f.offset), Shape::of(f), todo);
        } else if f.is(Field::REPEATED) {
            let list = (*at::<List>(m, f.offset)).as_slice::<*const Node>();
            todo.extend(list.iter().map(|&c| (c, f.table())));
        } else {
            todo.push((*at(m, f.offset), f.table()));
        }
    }
}

/// Whether every message of the tree has its required fields.
pub unsafe fn complete(m: *const Node, t: &'static Table) -> bool {
    let mut todo = vec![(m, t)];
    while let Some((m, t)) = todo.pop() {
        // SAFETY: the tree is live.
        unsafe {
            if !t.complete(m) {
                return false;
            }
            all_children(m, t, &mut todo);
        }
    }
    true
}

/// Bytes that a tree uses.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    /// Nodes, lists and strings with their own space.
    pub owned: usize,
    /// Strings and unknown fields that are part of input.
    pub borrowed: usize,
}
impl Usage {
    unsafe fn string(&mut self, s: Str) {
        if s.cap == 0 {
            self.borrowed += s.len as usize
        } else {
            self.owned += s.cap as usize
        }
    }
    /// Strings in the keys and values of a map.
    pub(super) unsafe fn entries(&mut self, list: List, shape: Shape) {
        for (f, offset) in [(shape.key, 0), (shape.value, shape.offset)] {
            if matches!(f.kind, Kind::Str | Kind::Bytes) {
                for i in 0..list.len as usize {
                    // SAFETY: the map is live.
                    unsafe { self.string(*list.ptr.add(i * shape.width + offset).cast()) };
                }
            }
        }
    }
    /// What a present field points to, but not what its messages point to.
    unsafe fn field(&mut self, m: *const Node, f: &Field) {
        // SAFETY: the field is present.
        unsafe {
            if f.is(Field::MAP) {
                let (list, shape) = (*at::<List>(m, f.offset), Shape::of(f));
                if !list.ptr.is_null() {
                    self.owned += shape.space(list.cap as usize);
                    let index = map::index(list);
                    if !index.is_null() {
                        self.owned += Index::bytes(index);
                    }
                    self.entries(list, shape);
                }
            } else if f.is(Field::REPEATED) {
                let list = *at::<List>(m, f.offset);
                self.owned += up8(list.capacity() * f.kind.width());
                if list.is_run() {
                    self.borrowed += list.run_bytes().len();
                } else if matches!(f.kind, Kind::Str | Kind::Bytes) {
                    list.as_slice::<Str>().iter().for_each(|&s| self.string(s));
                }
            } else if matches!(f.kind, Kind::Str | Kind::Bytes) {
                self.string(*at(m, f.offset));
            }
        }
    }
    pub(super) unsafe fn tree(&mut self, todo: &mut Todo<*const Node>) {
        while let Some((m, t)) = todo.pop() {
            // SAFETY: the tree is live.
            unsafe {
                self.owned += t.size as usize;
                for run in unknown_runs(m) {
                    self.owned += size_of::<Unknown>();
                    self.borrowed += run.len();
                }
                Present::new(m, t).for_each(|f| self.field(m, f));
                self.owned += extension::space(m);
                all_children(m, t, todo);
            }
        }
    }
}
/// What the tree uses now. The rest of the held memory is garbage or spare.
pub unsafe fn usage(m: *const Node, t: &'static Table) -> Usage {
    let mut usage = Usage::default();
    // SAFETY: by the contract.
    unsafe { usage.tree(&mut vec![(m, t)]) };
    usage
}
/// The space that a present field of `m` would leave unused if it went away.
/// This walks what is removed, so it costs no more than building it did.
pub(crate) unsafe fn owned_bytes(m: *const Node, f: &Field) -> usize {
    let mut usage = Usage::default();
    // SAFETY: the field is present.
    unsafe {
        usage.field(m, f);
        if matches!(f.kind, Kind::Msg | Kind::Group) {
            let mut todo = Vec::new();
            children(m, f, &mut todo);
            usage.tree(&mut todo);
        }
    }
    usage.owned
}

/// The same for `n` elements of a list whose type is `f`. They start at `first`.
pub(super) unsafe fn owned_by(first: *const u8, n: usize, f: &Field) -> usize {
    let mut usage = Usage::default();
    // SAFETY: the elements are live.
    unsafe {
        match f.kind {
            Kind::Str | Kind::Bytes => {
                (0..n).for_each(|i| usage.string(*first.cast::<Str>().add(i)));
            }
            Kind::Msg | Kind::Group => {
                let nodes = first.cast::<*const Node>();
                let mut todo = (0..n).map(|i| (*nodes.add(i), f.table())).collect();
                usage.tree(&mut todo);
            }
            _ => {}
        }
    }
    usage.owned
}

struct Copy {
    to: *mut Header,
    /// The old input and where its copy is. Empty when it is not copied.
    input: usize,
    input_len: usize,
    copied: *mut u8,
}
impl Copy {
    /// The same place in the copied input.
    #[inline(always)]
    fn moved(&self, p: *const u8) -> Option<*const u8> {
        let distance = p.addr().wrapping_sub(self.input);
        // An empty string may start at the end.
        (self.input_len != 0 && distance <= self.input_len)
            .then(|| self.copied.wrapping_add(distance).cast_const())
    }
    #[inline(always)]
    unsafe fn string(&self, s: *mut Str) {
        // SAFETY: `s` is an initialized copy of a live string.
        unsafe {
            let Str { ptr, len, cap } = *s;
            if len == 0 {
                *s = Str::EMPTY;
                return;
            }
            if cap == 0 {
                if let Some(ptr) = self.moved(ptr) {
                    (*s).ptr = ptr;
                    return;
                }
            }
            let p = Header::alloc(self.to, len as usize);
            copy_exact(ptr, p, len as usize);
            *s = Str {
                ptr: p,
                len,
                cap: up8(len as usize) as u32,
            };
        }
    }
    /// A run stays one if its input is copied. Otherwise it becomes an array.
    unsafe fn run(&self, list: *mut List) {
        // SAFETY: `list` is a copy of a live list.
        unsafe {
            if let Some(ptr) = self.moved((*list).ptr) {
                (*list).ptr = ptr.cast_mut();
                return;
            }
            let run = *list;
            *list = List::EMPTY;
            list::reserve(self.to, list, run.len as usize, size_of::<Str>());
            for s in strings(run) {
                list::push_string(self.to, list, s);
            }
        }
    }
    unsafe fn map(&self, map: *mut List, shape: Shape, todo: &mut Todo<*mut Node>) {
        // SAFETY: `map` is a copy of a live map, whose entries it gets.
        unsafe {
            map::copy_entries(self.to, map, shape);
            let List { ptr, len, .. } = *map;
            for (f, offset) in [(shape.key, 0), (shape.value, shape.offset)] {
                let places = (0..len as usize).map(|i| ptr.add(i * shape.width + offset));
                match f.kind {
                    Kind::Str | Kind::Bytes => places.for_each(|p| self.string(p.cast())),
                    Kind::Msg | Kind::Group => {
                        places.for_each(|p| self.child(p.cast(), f.table(), todo));
                    }
                    _ => {}
                }
            }
        }
    }
    /// Replaces the message at `place` by a byte copy of it.
    #[inline(always)]
    unsafe fn child(&self, place: *mut *mut Node, t: &'static Table, todo: &mut Todo<*mut Node>) {
        // SAFETY: the message is live.
        unsafe {
            let child = Header::alloc(self.to, t.size as usize);
            copy_node(*place, child, t);
            *place = child.cast();
            todo.push((child.cast(), t));
        }
    }
    /// Gives a byte copy of a node its own strings, lists and children. The
    /// children become byte copies, which are added to `todo`.
    unsafe fn node(&self, m: *mut Node, t: &'static Table, todo: &mut Todo<*mut Node>) {
        // SAFETY: `m` is owned by `to`. It points into the live old message.
        unsafe {
            // Input that is not copied belongs to the old message.
            (*m).src = self.moved((*m).src).unwrap_or(ptr::null());
            if (*m).has & UNKNOWN != 0 {
                let old = ptr::read(m);
                (*m).has &= !UNKNOWN;
                extension::copy_items(self.to, m, &raw const old, |from, to, t| {
                    copy_node(from, to, t);
                    todo.push((to.cast(), t));
                });
                for run in unknown_runs(&raw const old) {
                    let p = self.moved(run.as_ptr()).unwrap_or_else(|| {
                        let p = Header::alloc(self.to, run.len());
                        ptr::copy_nonoverlapping(run.as_ptr(), p, run.len());
                        p
                    });
                    let link = Header::alloc(self.to, size_of::<Unknown>()).cast();
                    link_unknown(m, link, p, run.len());
                }
            }
            for f in Present::new(m, t) {
                let place = at::<u8>(m, f.offset);
                let mut values = (place, 1);
                if f.is(Field::MAP) {
                    self.map(place.cast(), Shape::of(f), todo);
                    continue;
                }
                if f.is(Field::REPEATED) {
                    let list = place.cast::<List>();
                    if (*list).is_run() {
                        self.run(list);
                        continue;
                    }
                    let len = (*list).len as usize;
                    if len == 0 {
                        *list = List::EMPTY;
                        continue;
                    }
                    let bytes = len * f.kind.width();
                    let p = Header::alloc(self.to, bytes);
                    ptr::copy_nonoverlapping((*list).ptr, p, bytes);
                    *list = List {
                        ptr: p,
                        len: len as u32,
                        cap: len as u32,
                    };
                    values = (p, len);
                }
                let (first, len) = values;
                match f.kind {
                    Kind::Str | Kind::Bytes => {
                        (0..len).for_each(|i| self.string(first.cast::<Str>().add(i)));
                    }
                    Kind::Msg | Kind::Group => {
                        let t = f.table();
                        (0..len).for_each(|i| {
                            self.child(first.cast::<*mut Node>().add(i), t, todo);
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}
#[inline(always)]
unsafe fn copy_node(from: *const Node, to: *mut u8, t: &Table) {
    // SAFETY: both have the size of the table. Uninitialized fields are copied
    // as such.
    unsafe { ptr::copy_nonoverlapping(from.cast::<u8>(), to, t.size as usize) }
}

/// A separate copy of the whole message, with a count of one.
///
/// The copy keeps its own input when `with_input` is set. Otherwise it copies
/// the strings that point there. Pinned input is never kept.
pub unsafe fn deep(
    h: *mut Header,
    t: &'static Table,
    with_input: bool,
    room: usize,
) -> *mut Header {
    // SAFETY: the new block has space for the root and the input.
    unsafe {
        let size = t.size as usize;
        let input_len = if with_input { Header::input_len(h) } else { 0 };
        let room = if scatter::on() { 0 } else { room };
        let to = Header::block(size, input_len, room);
        if to.is_null() {
            out_of_memory(HEADER + size + input_len + room);
        }
        let (from, root) = (Header::root(h), Header::root(to));
        copy_node(from, root.cast(), t);
        let copied = Header::input(to);
        ptr::copy_nonoverlapping(Header::input(h), copied, input_len);
        let copy = Copy {
            to,
            input: Header::input(h).addr(),
            input_len,
            copied,
        };
        let mut todo = vec![(root, t)];
        while let Some((m, t)) = todo.pop() {
            copy.node(m, t, &mut todo);
        }
        to
    }
}

/// Copies the message `from`, of another block, over the node `m` of `h`.
///
/// When `from` did not change since it was parsed, its input is copied too, in
/// one piece, and its strings point there. It can also be [`unset`].
///
/// `h` has a single owner. What `m` held before is not looked at.
pub unsafe fn into(h: *mut Header, m: *mut Node, from: *const Node, t: &'static Table) {
    // SAFETY: by the contract. The copied input is as long as `from` says.
    unsafe {
        // That one may be shorter than a message of this type.
        if ptr::eq(from, unset()) {
            return clear_node(m, t.words);
        }
        let src = (*from).src;
        let input_len = if src.is_null() {
            0
        } else {
            (*from).src_len as usize
        };
        let copied = if input_len == 0 {
            ptr::null_mut()
        } else {
            Header::alloc(h, input_len)
        };
        if input_len != 0 {
            ptr::copy_nonoverlapping(src, copied, input_len);
        }
        copy_node(from, m.cast(), t);
        let copy = Copy {
            to: h,
            input: src.addr(),
            input_len,
            copied,
        };
        let mut todo = vec![(m, t)];
        while let Some((m, t)) = todo.pop() {
            copy.node(m, t, &mut todo);
        }
    }
}
/// A copy of the message `m` with memory from `h`, a message that may be the same
/// one. All strings are copied. Needs the only access to that of `h`.
pub unsafe fn node_into(h: *mut Header, m: *const Node, t: &'static Table) -> *mut Node {
    // SAFETY: by the contract. Nothing below `m` changes.
    unsafe {
        let copy = Copy {
            to: h,
            input: 0,
            input_len: 0,
            copied: ptr::null_mut(),
        };
        let mut place = m.cast_mut();
        let mut todo = Vec::new();
        copy.child(&raw mut place, t, &mut todo);
        while let Some((m, t)) = todo.pop() {
            copy.node(m, t, &mut todo);
        }
        place
    }
}

/// The copy for the first change of a shared message.
pub unsafe fn unshare(h: *mut Header, t: &'static Table) -> *mut Header {
    // SAFETY: by the contract.
    unsafe {
        // Some of it was unused before. A series of copies must not add to it.
        let room = Header::used(h, t.size as usize).min(1 << 20);
        deep(h, t, true, room)
    }
}

/// A copy without garbage. Keeps the input only while most of it is in use.
pub unsafe fn compact(h: *mut Header, t: &'static Table) -> *mut Header {
    // SAFETY: by the contract.
    unsafe {
        let usage = usage(Header::root(h), t);
        let with_input = usage.borrowed * 2 >= Header::input_len(h);
        let borrowed = if with_input { 0 } else { usage.borrowed * 2 };
        let room = usage.owned.saturating_sub(t.size as usize) + borrowed;
        deep(h, t, with_input, room.min(1 << 20))
    }
}
