//! Joins two messages of one type.
//!
//! The engine only parses into a fresh message. To add input to a message that
//! has fields already, parse it on its own, [`adopt`](Header::adopt) the memory,
//! and merge the two trees. The parts of the donor move over by pointer.
//!
//! # Safety
//!
//! Both nodes have the type `t` and belong to `h`, which has a single owner.
//! The donor is not reachable from elsewhere, and is not used afterwards.
use super::block::{Header, up8};
use super::copy;
use super::encode::is_zero;
use super::node::{self, List, Node, Present, Slot, UNKNOWN, at, has};
use super::table::{Field, Kind, Table};
use super::{extension, list, map};
use std::ptr;

/// Adds the fields of `from` to `m`, by the rules for merging: a later value
/// replaces an earlier one, also in maps, lists are joined, and messages are
/// merged.
///
/// Fields without presence that hold a zero replace a value in `m` when
/// `zeroes` is set. That is right for input. A message would not write them.
pub unsafe fn merge(
    h: *mut Header,
    m: *mut Node,
    from: *mut Node,
    t: &'static Table,
    zeroes: bool,
) {
    let mut todo = vec![(m, from, t)];
    while let Some((m, from, t)) = todo.pop() {
        // SAFETY: by the contract. A present field is initialized, and both
        // sides store a field in the same form.
        unsafe {
            node::touch(m);
            for f in Present::new(from, t) {
                let index = ptr::from_ref(f).offset_from(t.fields.as_ptr()) as usize;
                let (to, value) = (at::<u8>(m, f.offset), at::<u8>(from, f.offset));
                if f.is(Field::REPEATED) {
                    lists(h, m, index, f, *value.cast());
                    continue;
                }
                if f.is(Field::IMPLICIT) && !zeroes && is_zero(f.kind, value) {
                    continue;
                }
                let message = matches!(f.kind, Kind::Msg | Kind::Group);
                if message && has(m, index) {
                    todo.push((*to.cast(), *value.cast(), f.table()));
                    Header::waste(h, f.table().size as usize);
                    continue;
                }
                node::select(h, m, f, t);
                if has(m, index) {
                    Header::waste(h, copy::owned_bytes(m, f));
                }
                node::mark(m, index);
                ptr::copy_nonoverlapping(value, to, f.kind.width());
            }
            for &extension::Item { node, table } in extension::items(from) {
                let holder = extension::find_mut(h, m, t, table);
                todo.push((holder, node, table));
                Header::waste(h, table.size as usize);
            }
            extension::forget(from);
            unknown(m, from);
        }
    }
}

/// Whether [`merge`] gives what one parse of both inputs would give.
///
/// It does not when `from` was parsed from `a = {..}, b = 1, a = {..}` with `a`
/// and `b` in one oneof. That removes an `a` in `m`, but in the result there is
/// only an `a` that looks as if it had to be merged. This says no whenever that
/// is possible.
pub unsafe fn is_plain(m: *const Node, from: *const Node, t: &'static Table) -> bool {
    let mut todo = vec![(m, from, t)];
    while let Some((m, from, t)) = todo.pop() {
        // SAFETY: both are live messages of this type.
        unsafe {
            for f in Present::new(from, t) {
                let index = ptr::from_ref(f).offset_from(t.fields.as_ptr()) as usize;
                let message = matches!(f.kind, Kind::Msg | Kind::Group);
                if !message || f.is(Field::REPEATED) || !has(m, index) {
                    continue;
                }
                if f.others != 0 || !f.others_wide.is_empty() {
                    return false;
                }
                todo.push((*at(m, f.offset), *at(from, f.offset), f.table()));
            }
            // Holders have one field, which is in no oneof.
            for item in extension::items(from) {
                todo.push((extension::find(m, item.table), item.node, item.table));
            }
        }
    }
    true
}

unsafe fn lists(h: *mut Header, m: *mut Node, index: usize, f: &Field, mut new: List) {
    // SAFETY: the elements move as they are. `reserve` made space for them.
    unsafe {
        let slot = Slot {
            offset: f.offset,
            index: index as u32,
        };
        let list = node::list_mut(m, slot);
        if f.is(Field::MAP) {
            map::append(h, list, new, f);
            return;
        }
        let (len, width) = (new.len as usize, f.kind.width());
        if (*list).len == 0 && (*list).capacity() <= new.capacity().max(len) {
            Header::waste(h, up8((*list).capacity() * width));
            *list = new;
            return;
        }
        if new.is_run() {
            list::string_array(h, &mut new);
        }
        if len != 0 {
            node::reserve(h, list, len, width);
            let end = (*list).ptr.add((*list).len as usize * width);
            ptr::copy_nonoverlapping(new.ptr, end, len * width);
            (*list).len += new.len;
        }
        Header::waste(h, up8(new.capacity() * width));
    }
}

/// Joins the two rings of unknown fields.
unsafe fn unknown(m: *mut Node, from: *mut Node) {
    // SAFETY: bit 63 says that there is a ring.
    unsafe {
        if (*from).has & UNKNOWN == 0 {
            return;
        }
        if (*m).has & UNKNOWN != 0 {
            // Each points to its newest run, which points to the oldest one, or
            // to the extensions. Those of `m` stay in front.
            std::mem::swap(&mut (*(*m).unknown).next, &mut (*(*from).unknown).next);
        }
        (*m).unknown = (*from).unknown;
        (*m).has |= UNKNOWN;
    }
}
