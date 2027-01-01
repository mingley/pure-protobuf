//! Fields that are extensions, and the items of a MessageSet.
//!
//! # Safety
//!
//! As in [`field`](super::field).
use super::super::extension::{END_ITEM, START_ITEM, find_or_add};
use super::super::node::{Node, UNKNOWN, at, clear_node, has, mark, unknown_items};
use super::super::output::varint_len;
use super::super::table::{Field, Kind, Table};
use super::context::{Context, Frame, ITEM};
use super::field::{Slow, add_run, add_unknown, push, value};
use std::ptr::null;

/// Reads a field into its holder. The tag starts at `p`, the value at `q`. None
/// when the wire type does not fit: the field is an unknown one then.
#[inline(never)]
pub(super) unsafe fn field(
    cx: &mut Context,
    p: *const u8,
    q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    holder: &'static Table,
    wire_type: u32,
) -> Option<Slow> {
    let f = &holder.fields[0];
    let scalar_list = f.is(Field::REPEATED) && f.kind.is_scalar();
    if t.message_set && wire_type != 2
        || wire_type != f.kind.wire_type() && !(scalar_list && wire_type == 2)
    {
        return None;
    }
    // SAFETY: see the module. The holder is a node of its table.
    unsafe {
        let node = find_or_add(msg, t, holder, |n| cx.alloc(n));
        if node.is_null() {
            return Some(Slow::Bad);
        }
        let depth = cx.depth;
        // The holder has no input. Its `src` tells whether `value` detached it.
        (*node).src = p;
        let r = value(cx, p, q, node, holder, f, wire_type);
        if r.is_null() {
            return Some(Slow::Bad);
        }
        // In a MessageSet it should have been an item.
        if (*node).src.is_null() || t.message_set {
            cx.detach(msg);
        }
        (*node).src = null();
        if cx.depth > depth {
            // Parsing goes on in a child, and after it in `msg`.
            let end = cx.stack[depth].assume_init().end;
            cx.stack[depth].write(Frame { msg, table: t, end });
            return Some(Slow::Moved(r));
        }
        cx.msg = msg;
        cx.table = t;
        // `value` only knows the holder.
        let r = jump(cx, msg, r);
        if (*node).has & UNKNOWN != 0 {
            // Unknown values of a closed enum belong to the message.
            for (run, len) in unknown_items(node) {
                if add_run(cx, msg, run, len).is_null() {
                    return Some(Slow::Bad);
                }
            }
            (*node).has &= !UNKNOWN;
        }
        Some(Slow::Next(r))
    }
}

/// Goes on at `to`. If that is in another part of the input, the bytes of `msg`
/// are not in one piece.
#[inline(always)]
unsafe fn jump(cx: &mut Context, msg: *mut Node, to: *const u8) -> *const u8 {
    if !cx.same_buffer(to) {
        // SAFETY: see the module.
        unsafe { cx.detach(msg) };
    }
    to
}

/// Handles the tag of a MessageSet at `p` that starts an item or belongs to one.
/// None for all others.
///
/// Items are looked through first. After the message of a known type the parser
/// still has to pass the rest of the item, which is there and well formed.
#[inline(never)]
pub(super) unsafe fn item(
    cx: &mut Context,
    p: *const u8,
    q: *const u8,
    msg: *mut Node,
    t: &'static Table,
    tag: u32,
) -> Option<Slow> {
    // SAFETY: see the module.
    unsafe {
        if (*msg).state & ITEM != 0 {
            // The rest of an item does not nest, so this scan takes it all.
            (*msg).state &= !ITEM;
            if tag == END_ITEM as u32 {
                return Some(Slow::Next(q));
            }
            let end = cx.scan_item(p).end;
            return Some(if end.is_null() {
                Slow::Bad
            } else {
                Slow::Next(jump(cx, msg, end))
            });
        }
        if tag != START_ITEM as u32 {
            return None;
        }
        let item = cx.scan_item(q);
        if item.end.is_null() {
            return Some(Slow::Bad);
        }
        // As in upb, an item without a type or a message means nothing.
        let (Some(number), Some((body, len))) = (item.number, item.body) else {
            cx.detach(msg);
            return Some(Slow::Next(jump(cx, msg, item.end)));
        };
        let holder = cx.registry().and_then(|all| all.find(t, number));
        let is_message = |f: &Field| f.kind == Kind::Msg && !f.is(Field::REPEATED);
        let Some(holder) = holder.filter(|t| is_message(&t.fields[0])) else {
            let end = add_unknown(cx, msg, p, item.end);
            return Some(if end.is_null() {
                Slow::Bad
            } else {
                Slow::Next(jump(cx, msg, end))
            });
        };
        let node = find_or_add(msg, t, holder, |n| cx.alloc(n));
        if node.is_null() || !cx.may_nest(1) {
            return Some(Slow::Bad);
        }
        let f = &holder.fields[0];
        let (place, table) = (at::<*mut Node>(node, f.offset), f.table());
        // Tag, number, tag, length, message and end tag.
        let written = 1 + varint_len(number as u64) + 1 + varint_len(len as u64) + len + 1;
        if item.end.addr().wrapping_sub(p.addr()) != 1 + written || *q != 0x10 {
            cx.detach(msg);
        }
        if has(node, 0) {
            // Another item of this type goes on with the same message.
            (**place).src = null();
            cx.detach(msg);
        } else {
            let child: *mut Node = cx.alloc(table.size as usize).cast();
            if child.is_null() {
                return Some(Slow::Bad);
            }
            clear_node(child, table.words);
            // One that starts later is read from another buffer. An empty one at
            // the very end would have no padding.
            (*child).src = if cx.in_buffer(body) {
                body
            } else {
                // `detach` relies on this: below a message with bytes of its
                // own, each open one has them too.
                cx.detach(msg);
                null()
            };
            (*child).src_len = len as u32;
            place.write(child);
            mark(node, 0);
        }
        (*msg).state |= ITEM;
        push(cx, msg, t, *place, table, body.addr().wrapping_add(len));
        (**place).state = 0;
        Some(Slow::Moved(body))
    }
}
