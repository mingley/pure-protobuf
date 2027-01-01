//! UTF-8 checks of string extensions.
//!
//! The engine keeps an extension as an unknown field and does not look at its
//! bytes. A program that asks for the checks, with the `rust-out-extensions`
//! feature, pays for one walk over each message after it was parsed.

use super::extension::verifies_utf8;
use super::{AssociatedMiniTable, MiniTablePtr, table};
use crate::kernel::map;
use crate::kernel::node::{List, Node, Present, at, unknown_runs};
use crate::kernel::table::{Field, Kind};
use crate::wire;

/// # Safety
/// `m` is a live message of type `T`.
pub(super) unsafe fn valid<T: AssociatedMiniTable>(m: *const Node) -> bool {
    let mut todo = vec![(m, table::<T>(), T::mini_table())];
    while let Some((m, t, mini)) = todo.pop() {
        // SAFETY: the tree is live. The children of `mini` are in the order of
        // the message fields, and tables are never freed.
        unsafe {
            let Some(mini) = mini.0.as_ref() else {
                continue;
            };
            // A field of the message with a wrong wire type is no extension.
            let check = |number| t.find(number).is_none() && verifies_utf8(mini, number);
            if !unknown_runs(m).all(|run| valid_run(run, check)) {
                return false;
            }
            for f in Present::new(m, t) {
                if !matches!(f.kind, Kind::Msg | Kind::Group) {
                    continue;
                }
                let is_message = |f: &&Field| matches!(f.kind, Kind::Msg | Kind::Group);
                let before = t.fields.iter().take_while(|&x| !std::ptr::eq(x, f));
                let child = mini.children().get(before.filter(is_message).count());
                let child = child.copied().unwrap_or(MiniTablePtr::dangling());
                if f.is(Field::REPEATED) {
                    let list = *at::<List>(m, f.offset);
                    if f.is(Field::MAP) {
                        // Extensions can only be in values.
                        let value = &f.table().fields[1];
                        if matches!(value.kind, Kind::Msg | Kind::Group) {
                            let entries = map::entries(list, f);
                            let at = entries.value();
                            let nodes = entries.map(|e| *e.add(at).cast::<*const Node>());
                            let child = child.0.as_ref().map_or(&[][..], |c| c.children());
                            let child = child.first().copied().unwrap_or(MiniTablePtr::dangling());
                            todo.extend(nodes.map(|m| (m, value.table(), child)));
                        }
                        continue;
                    }
                    let list = list.as_slice::<*const Node>();
                    todo.extend(list.iter().map(|&m| (m, f.table(), child)));
                } else {
                    todo.push((*at(m, f.offset), f.table(), child));
                }
            }
        }
    }
    true
}

/// Whether the text among these fields is UTF-8. The parser has checked that
/// the fields are complete.
fn valid_run(run: &[u8], is_text: impl Fn(u32) -> bool) -> bool {
    let mut at = 0;
    while at < run.len() {
        let Ok((number, wire_type)) = wire::decode_tag(run, &mut at) else {
            return true;
        };
        if wire_type == 2 {
            let Ok(value) = wire::read_len_bytes(run, &mut at) else {
                return true;
            };
            if is_text(number) && std::str::from_utf8(value).is_err() {
                return false;
            }
        } else if wire::skip_field_with_number_and_depth(run, &mut at, number, wire_type, 0)
            .is_err()
        {
            return true;
        }
    }
    true
}
