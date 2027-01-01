//! Typed extensions.
//!
//! The value of an extension lives in a *holder*: a message whose type has this
//! one field. So every function for fields works for extensions, too, with
//! `Slot::of(table, 0)` as the place:
//!
//! ```ignore
//! let holder = extension::find(m, &EXTENSION);
//! let text = node::bytes(holder, Slot::of(&EXTENSION, 0), b"default");
//! ```
//!
//! A holder is never on the wire. Its field is written among those of the
//! message that it extends, after the known fields and before the unknown ones.
//! A repeated extension is a repeated field of its holder.
//!
//! The holders of one message are in a sorted list. The head of that list is the
//! oldest element in the ring of unknown fields, so types without extensions
//! need no space for them, and finding the head takes one step.
//!
//! # Parsing
//!
//! [`Options::registry`](super::parse::Options::registry) says which numbers of
//! which types are extensions. Others stay unknown fields. [`promote`] makes an
//! extension of them later.
//!
//! # MessageSet
//!
//! A type with [`Layout::message_set`](super::table::Layout::message_set) keeps
//! its items as extensions, whose field has to be one singular message. Only the
//! form on the wire differs.
//!
//! # Safety
//!
//! As in [`node`](super::node). `t` is the table of `m`, and `holder` that of an
//! extension of this type.
use super::Failure;
use super::block::{Header, up8};
use super::copy;
use super::encode;
use super::node::{
    List, Node, UNKNOWN, Unknown, new_node, push, push_unknown, touch, unknown_runs, unset,
};
use super::output::{Out, ROOM, put_varint, varint_len};
use super::parse::{self, Options};
use super::table::{Table, Tag};
use std::collections::HashMap;
use std::ptr;

/// An extension that a message has.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Item {
    pub node: *mut Node,
    pub table: &'static Table,
}
impl Item {
    #[inline(always)]
    pub fn number(&self) -> u32 {
        self.table.fields[0].number
    }
}
/// The oldest element of the ring of unknown fields, if there are extensions. See
/// [`Unknown`] for a picture.
#[repr(C)]
struct Head {
    link: Unknown,
    /// Of [`Item`]s, by number.
    items: List,
    message_set: bool,
}
/// `Unknown::len` of a head. No input is so long.
const MARK: usize = usize::MAX;

#[inline(always)]
pub(super) unsafe fn is_head(run: *const Unknown) -> bool {
    // SAFETY: the run is live.
    unsafe { (*run).len == MARK }
}
#[inline(always)]
unsafe fn head(m: *const Node) -> *mut Head {
    // SAFETY: the last bit of `has` gates the ring.
    unsafe {
        if (*m).has & UNKNOWN != 0 {
            let first = (*(*m).unknown).next;
            if is_head(first) {
                return first.cast();
            }
        }
        ptr::null_mut()
    }
}
/// Writes a head to fresh memory and puts it in front of the ring.
unsafe fn link(m: *mut Node, new: *mut Head, message_set: bool) {
    // SAFETY: by the contract.
    unsafe {
        let run = new.cast::<Unknown>();
        let next = if (*m).has & UNKNOWN != 0 {
            let first = (*(*m).unknown).next;
            (*(*m).unknown).next = run;
            first
        } else {
            (*m).unknown = run;
            (*m).has |= UNKNOWN;
            run
        };
        new.write(Head {
            link: Unknown {
                next,
                ptr: ptr::null(),
                len: MARK,
            },
            items: List::EMPTY,
            message_set,
        });
    }
}

/// Leaves only unknown fields in the ring, when the extensions have moved.
pub(super) unsafe fn forget(m: *mut Node) {
    // SAFETY: by the contract.
    unsafe {
        let head = head(m);
        if head.is_null() {
        } else if ptr::eq((*m).unknown, head.cast()) {
            (*m).has &= !UNKNOWN;
        } else {
            (*(*m).unknown).next = (*head).link.next;
        }
    }
}

/// All extensions of a message, by number.
#[inline(always)]
pub unsafe fn items<'a>(m: *const Node) -> &'a [Item] {
    // SAFETY: by the contract.
    unsafe {
        let head = head(m);
        if head.is_null() {
            &[]
        } else {
            (*head).items.as_slice()
        }
    }
}
fn place(items: &[Item], number: u32) -> Result<usize, usize> {
    items.binary_search_by_key(&number, Item::number)
}
/// The holder, or [`unset`].
#[inline]
pub unsafe fn find(m: *const Node, holder: &'static Table) -> *const Node {
    // SAFETY: by the contract.
    unsafe {
        let items = items(m);
        match place(items, holder.fields[0].number) {
            Ok(i) if ptr::eq(items[i].table, holder) => items[i].node,
            // Also when another extension has this number.
            _ => unset(),
        }
    }
}
/// The holder for changes, added when it is missing. Panics when the message has
/// another extension with this number, which no valid schema allows. An unknown field with this
/// number is not looked at: see [`promote`].
pub unsafe fn find_mut(
    h: *mut Header,
    m: *mut Node,
    t: &Table,
    holder: &'static Table,
) -> *mut Node {
    // SAFETY: by the contract.
    unsafe {
        touch(m);
        let mut list = head(m);
        if list.is_null() {
            list = Header::alloc(h, size_of::<Head>()).cast();
            link(m, list, t.message_set);
        }
        let items = &raw mut (*list).items;
        match place((*items).as_slice(), holder.fields[0].number) {
            Ok(i) => {
                let item = (*items).as_slice::<Item>()[i];
                assert!(
                    ptr::eq(item.table, holder),
                    "two extensions have the same number"
                );
                item.node
            }
            Err(i) => {
                let node = new_node(h, holder);
                push::<Item>(h, items);
                insert(items, i, node, holder);
                node
            }
        }
    }
}
/// Writes an item to place `i` of a list that was made longer by one.
unsafe fn insert(items: *mut List, i: usize, node: *mut Node, table: &'static Table) {
    // SAFETY: by the contract.
    unsafe {
        let at = (*items).ptr.cast::<Item>().add(i);
        ptr::copy(at, at.add(1), (*items).len as usize - 1 - i);
        at.write(Item { node, table });
    }
}
/// Removes an extension.
pub unsafe fn clear(h: *mut Header, m: *mut Node, holder: &'static Table) {
    // SAFETY: by the contract.
    unsafe {
        touch(m);
        let list = head(m);
        if list.is_null() {
            return;
        }
        let items = &raw mut (*list).items;
        if let Ok(i) = place((*items).as_slice(), holder.fields[0].number) {
            let at = (*items).ptr.cast::<Item>().add(i);
            Header::waste(h, copy::usage((*at).node, holder).owned);
            (*items).len -= 1;
            ptr::copy(at.add(1), at, (*items).len as usize - i);
        }
    }
}

/// Which numbers of which types are extensions, and of what type.
#[derive(Default)]
pub struct Registry {
    all: HashMap<(usize, u32), &'static Table>,
}
impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }
    /// Adds an extension of `extended`. False when its number is taken.
    pub fn add(&mut self, extended: &'static Table, holder: &'static Table) -> bool {
        assert!(holder.fields.len() == 1, "a holder has one field");
        let key = (ptr::from_ref(extended).addr(), holder.fields[0].number);
        self.all.insert(key, holder).is_none()
    }
    pub fn find(&self, extended: &Table, number: u32) -> Option<&'static Table> {
        let key = (ptr::from_ref(extended).addr(), number);
        self.all.get(&key).copied()
    }
}
// Two registries are equal when they are one. `Options` needs this.
impl PartialEq for Registry {
    fn eq(&self, other: &Registry) -> bool {
        ptr::eq(self, other)
    }
}
impl Eq for Registry {}
impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Registry({} extensions)", self.all.len())
    }
}

/// Makes an extension of the unknown fields with its number, for a message that
/// was parsed without a registry. `registry` is for the extensions inside the
/// value. True when there were any fields. On failure the message stays as it
/// was, for example when the value lacks a required field.
pub unsafe fn promote(
    h: *mut Header,
    m: *mut Node,
    t: &Table,
    holder: &'static Table,
    registry: Option<&'static Registry>,
) -> Result<bool, Failure> {
    let number = holder.fields[0].number;
    let (mut taken, mut kept) = (Vec::new(), Vec::new());
    // SAFETY: by the contract. The runs are copied before they go.
    unsafe {
        for run in unknown_runs(m) {
            let mut rest = run;
            while !rest.is_empty() {
                let (this, len) = next_field(rest, t.message_set).ok_or(Failure::Malformed)?;
                let (field, after) = rest.split_at(len);
                if this.number == number {
                    match this.item {
                        // The holder has a normal field.
                        Some(body) => {
                            taken.extend(tag_bytes(Tag::new(number, 2)));
                            varint(&mut taken, body.len() as u64);
                            taken.extend(body);
                        }
                        None => taken.extend(field),
                    }
                } else {
                    kept.extend(field);
                }
                rest = after;
            }
        }
        if taken.is_empty() {
            return Ok(false);
        }
        // The known value came later or was set by the program.
        let known = find(m, holder);
        if !ptr::eq(known, unset()) {
            encode::append(known, holder, &mut taken)?;
        }
        let options = Options {
            registry,
            ..Options::default()
        };
        let block = parse::parse(holder, &taken, options)?.as_ptr();
        let new = Header::root(block);
        // Fields of another wire type stay unknown.
        unknown_runs(new).for_each(|run| kept.extend(run));
        super::node::clear_unknown(new);
        let place = find_mut(h, m, t, holder);
        let list = head(m);
        super::node::clear_unknown(m);
        push_unknown(h, m, &kept);
        Header::waste(h, copy::usage(place, holder).owned);
        for item in (*list).items.items_mut() {
            if item.node == place {
                item.node = new;
            }
        }
        Header::adopt(h, block);
        Ok(true)
    }
}
impl List {
    /// The list belongs to a [`Head`].
    unsafe fn items_mut<'a>(self) -> &'a mut [Item] {
        // SAFETY: by the contract of the caller, which has the only access.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.cast(), self.len as usize) }
    }
}
struct Found<'a> {
    number: u32,
    /// The message of a MessageSet item, whose number is its type then.
    item: Option<&'a [u8]>,
}
/// The first field of valid wire bytes, and its length.
fn next_field(wire: &[u8], message_set: bool) -> Option<(Found<'_>, usize)> {
    use crate::wire::{decode_tag, decode_varint, read_len_bytes};
    let end = |pos: usize| {
        let mut end = pos;
        let (number, wire_type) = decode_tag(wire, &mut end).ok()?;
        crate::wire::skip_field_with_number_and_depth(wire, &mut end, number, wire_type, 0).ok()?;
        Some(end)
    };
    let mut pos = 0;
    let (number, wire_type) = decode_tag(wire, &mut pos).ok()?;
    let len = end(0)?;
    let mut item = None;
    if message_set && number == 1 && wire_type == 3 {
        let (mut id, mut body) = (None, None);
        while pos < len {
            let start = pos;
            match decode_tag(wire, &mut pos).ok()? {
                (_, 4) => break,
                (2, 0) => {
                    let v = decode_varint(wire, &mut pos).ok()? as u32;
                    id = id.or(Some(v));
                }
                (3, 2) => {
                    let v = read_len_bytes(wire, &mut pos).ok()?;
                    body = body.or(Some(v));
                }
                _ => pos = end(start)?,
            }
        }
        item = id.zip(body);
    }
    let found = match item {
        Some((number, body)) => Found {
            number,
            item: Some(body),
        },
        None => Found { number, item: None },
    };
    Some((found, len))
}
fn tag_bytes(tag: Tag) -> Vec<u8> {
    tag.bits().to_le_bytes()[..tag.len()].to_vec()
}
fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 127 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}

// ---------------------------------------------------------------- the engine

/// A new head and items for a byte copy `m` of the message `old`. `copy` makes
/// byte copies of the holders.
pub(super) unsafe fn copy_items(
    h: *mut Header,
    m: *mut Node,
    old: *const Node,
    mut copy: impl FnMut(*const Node, *mut u8, &'static Table),
) {
    // SAFETY: by the contract of `copy::deep`. The ring of `m` is empty.
    unsafe {
        let from = head(old);
        if from.is_null() || (*from).items.len == 0 {
            return;
        }
        let new = Header::alloc(h, size_of::<Head>()).cast();
        link(m, new, (*from).message_set);
        for item in (*from).items.as_slice::<Item>() {
            let node = Header::alloc(h, item.table.size as usize);
            copy(item.node, node, item.table);
            push::<Item>(h, &raw mut (*new).items).write(Item {
                node: node.cast(),
                table: item.table,
            });
        }
    }
}
/// Bytes of the list, without the holders.
pub(super) unsafe fn space(m: *const Node) -> usize {
    // SAFETY: by the contract.
    unsafe {
        let head = head(m);
        if head.is_null() {
            return 0;
        }
        up8(size_of::<Head>()) + (*head).items.cap as usize * size_of::<Item>()
    }
}
/// What the parser needs to add an item: memory comes from `alloc`, which returns
/// null when there is none.
pub(super) unsafe fn find_or_add(
    m: *mut Node,
    t: &Table,
    holder: &'static Table,
    mut alloc: impl FnMut(usize) -> *mut u8,
) -> *mut Node {
    // SAFETY: by the contract.
    unsafe {
        let mut list = head(m);
        if list.is_null() {
            list = alloc(up8(size_of::<Head>())).cast();
            if list.is_null() {
                return ptr::null_mut();
            }
            link(m, list, t.message_set);
        }
        let items = &raw mut (*list).items;
        match place((*items).as_slice(), holder.fields[0].number) {
            Ok(i) => (*items).as_slice::<Item>()[i].node,
            Err(i) => {
                let len = (*items).len as usize;
                if (*items).len == (*items).cap {
                    let cap = (len * 2).max(4);
                    let p = alloc(cap * size_of::<Item>());
                    if p.is_null() {
                        return ptr::null_mut();
                    }
                    if len != 0 {
                        ptr::copy_nonoverlapping((*items).ptr, p, len * size_of::<Item>());
                    }
                    (*items).ptr = p;
                    (*items).cap = cap as u32;
                }
                let node = alloc(holder.size as usize).cast::<Node>();
                if !node.is_null() {
                    super::node::clear_node(node, holder.words);
                    (*items).len += 1;
                    insert(items, i, node, holder);
                }
                node
            }
        }
    }
}

/// Writes all extensions of `m`. Starts and ends with `room` bytes of space.
#[inline(never)]
pub(super) unsafe fn encode_items(
    mut p: *mut u8,
    m: *const Node,
    w: &mut Out,
    room: usize,
    depth: usize,
) -> *mut u8 {
    // SAFETY: by the contract of `encode`.
    unsafe {
        let head = head(m);
        if head.is_null() {
            return p;
        }
        for item in (*head).items.as_slice::<Item>() {
            if w.failed() {
                return p;
            }
            if !(*head).message_set {
                p = (item.table.encode)(item.node, item.table, p, w, depth);
                continue;
            }
            let Some((c, t)) = set_message(item) else {
                continue;
            };
            p = w.need(p, ROOM);
            *p = START_ITEM;
            *p.add(1) = TYPE_ID;
            p = put_varint(p.add(2), item.number() as u64);
            p = encode::message(c, t, t.encode, Tag::new(3, 2), p, w, ROOM, depth);
            *p = END_ITEM;
            p = p.add(1);
        }
        w.need(p, room)
    }
}
pub(super) const START_ITEM: u8 = 0x0b;
pub(super) const END_ITEM: u8 = 0x0c;
const TYPE_ID: u8 = 0x10;

/// The message of a MessageSet item, if it is there.
unsafe fn set_message(item: &Item) -> Option<(*const Node, &'static Table)> {
    let f = &item.table.fields[0];
    // SAFETY: the field of such a holder is a singular message.
    unsafe {
        let c = super::node::child(item.node, super::node::Slot::of(item.table, 0));
        (!ptr::eq(c, unset())).then(|| (c, f.table()))
    }
}
/// The length of what `encode_items` writes. `body` is the length of a message.
pub(super) unsafe fn items_len(
    m: *const Node,
    mut body: impl FnMut(*const Node, &'static Table, usize) -> Result<usize, Failure>,
) -> Result<usize, Failure> {
    // SAFETY: by the contract.
    unsafe {
        let head = head(m);
        if head.is_null() {
            return Ok(0);
        }
        let mut n = 0;
        for item in (*head).items.as_slice::<Item>() {
            if !(*head).message_set {
                n += body(item.node, item.table, 0)?;
            } else if let Some((c, t)) = set_message(item) {
                let len = body(c, t, 1)?;
                n += 4 + varint_len(item.number() as u64) + varint_len(len as u64) + len;
            }
        }
        Ok(n)
    }
}
