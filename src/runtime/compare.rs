//! Compare fields without imposing an order on map storage or writing a wire buffer.

use super::byte_run::ArrayItems;
use super::{FieldKind, MsgData, RawArrayInner, RawMapInner, UpbGetMessagePtr};
use crate::internal::{MatcherEq, Private, SealedInternal};
use std::collections::HashMap;
use std::ptr;

// Google's proto_eq matcher ignores unknown fields at every depth.
impl<T: UpbGetMessagePtr + SealedInternal + std::fmt::Debug> MatcherEq for T {
    fn matches(&self, other: &Self) -> bool {
        compare::<false, _>(self, other)
    }
}

pub(super) fn equal<T: UpbGetMessagePtr>(a: &T, b: &T) -> bool {
    compare::<true, _>(a, b)
}

fn compare<const CHECK_UNKNOWN: bool, T: UpbGetMessagePtr>(a: &T, b: &T) -> bool {
    if let (Some((left, x)), Some((right, y))) = (a.verified(Private), b.verified(Private)) {
        // Identical verified input under the same schema implies the same
        // fields, including the stored bits of floating point values. The
        // converse need not hold, e.g. for maps in different key orders.
        if left.0 == right.0 && x == y {
            return true;
        }
    }
    messages::<CHECK_UNKNOWN>(
        // SAFETY: both borrowed messages own live roots.
        unsafe { &*a.get_ptr(Private).raw },
        // SAFETY: as above.
        unsafe { &*b.get_ptr(Private).raw },
        crate::RECURSION_LIMIT,
    )
}

pub(super) fn messages<const CHECK_UNKNOWN: bool>(
    a: &MsgData,
    b: &MsgData,
    remaining: u32,
) -> bool {
    let Some(depth) = remaining.checked_sub(1) else {
        return false;
    };
    if let (Some(a), Some(b)) = (a.deferred(), b.deferred()) {
        if a.same_frame(b) {
            return true;
        }
    }
    let (a, b) = (a.resolved(), b.resolved());
    if CHECK_UNKNOWN && a.unknown != b.unknown {
        return false;
    }
    // A view of an absent submessage has no slots. A freshly allocated
    // message of the same type has a full table of absent fields.
    let field = |message: &MsgData, index: usize| {
        message
            .slots
            .get(index)
            .copied()
            .unwrap_or(FieldKind::Empty)
    };
    (0..a.slots.len().max(b.slots.len())).all(|i| {
        let (left, right) = (field(a, i), field(b, i));
        if matches!(left, FieldKind::ByteIndex { .. })
            || matches!(right, FieldKind::ByteIndex { .. })
        {
            return a
                .string_bytes(&left)
                .zip(b.string_bytes(&right))
                .is_some_and(|(x, y)| x == y);
        }
        values::<CHECK_UNKNOWN>(left, right, depth)
    })
}

fn values<const CHECK_UNKNOWN: bool>(a: FieldKind, b: FieldKind, depth: u32) -> bool {
    use FieldKind::*;
    match (a, b) {
        (Empty, Empty) => true,
        (Bool(a), Bool(b)) => a == b,
        // Signed fixed-width fields may have been written through a signed
        // setter or parsed as unsigned bits. Preserve NaN payloads and -0.
        (I32(_) | U32(_) | F32(_), I32(_) | U32(_) | F32(_)) => {
            super::encode::slot_u32(a) == super::encode::slot_u32(b)
        }
        (I64(_) | U64(_) | F64(_), I64(_) | U64(_) | F64(_)) => {
            super::encode::slot_u64(a) == super::encode::slot_u64(b)
        }
        // SAFETY: only live slots reached from the two borrowed generated
        // messages enter this module. Their arenas retain nested headers.
        (Bytes(_) | Inline(_), Bytes(_) | Inline(_)) => a.string_bytes() == b.string_bytes(),
        (Msg(a), Msg(b)) => unsafe { a.as_ref().zip(b.as_ref()) }
            .is_some_and(|(a, b)| messages::<CHECK_UNKNOWN>(a, b, depth)),
        (Map(a), Map(b)) => unsafe { a.as_ref().zip(b.as_ref()) }
            .is_some_and(|(a, b)| maps::<CHECK_UNKNOWN>(a, b, depth)),
        (Repeated(a), Repeated(b)) => unsafe { a.as_ref().zip(b.as_ref()) }
            .is_some_and(|(a, b)| arrays::<CHECK_UNKNOWN>(a, b, depth)),
        // Opening a mutable collection or clearing it does not set presence.
        (Map(m), Empty) | (Empty, Map(m)) => {
            unsafe { m.as_ref() }.is_none_or(|map| map.entries.read().is_empty())
        }
        (Repeated(r), Empty) | (Empty, Repeated(r)) => {
            unsafe { r.as_ref() }.is_none_or(|array| array.items.len() == 0)
        }
        _ => false,
    }
}

fn arrays<const CHECK_UNKNOWN: bool>(a: &RawArrayInner, b: &RawArrayInner, depth: u32) -> bool {
    let len = a.items.len();
    len == b.items.len()
        && (0..len).all(|index| {
            // Copy the slots before descending. Never relock a shared array or
            // hold either guard across a nested comparison.
            match (item(&a.items, index), item(&b.items, index)) {
                (Some(Item::Bytes(a)), Some(Item::Bytes(b))) => a == b,
                (Some(Item::Slot(a)), Some(Item::Slot(b))) => values::<CHECK_UNKNOWN>(a, b, depth),
                _ => false,
            }
        })
}

enum Item<'a> {
    Bytes(&'a [u8]),
    Slot(FieldKind),
}

// An untouched byte run must stay compact. Edits can mix indexed values and
// ordinary byte slots in the same array.
fn item(items: &ArrayItems, index: usize) -> Option<Item<'_>> {
    if let Some(run) = items.untouched() {
        return run.get(index).map(Item::Bytes);
    }
    let slot = *items.borrow().get(index)?;
    Some(match slot {
        FieldKind::ByteIndex { owner, index } => Item::Bytes(items.indexed(owner, index)?),
        // SAFETY: the array's arena retains this byte header.
        FieldKind::Bytes(p) => Item::Bytes(unsafe { p.as_ref()? }),
        other => Item::Slot(other),
    })
}

fn maps<const CHECK_UNKNOWN: bool>(a: &RawMapInner, b: &RawMapInner, depth: u32) -> bool {
    let mut children = Vec::new();
    {
        let left = a.entries.read();
        let other = (!ptr::eq(a, b)).then(|| b.entries.read());
        let right = other.as_deref().unwrap_or(&left);
        if left.len() != right.len() {
            return false;
        }
        // A copy or wire round trip usually keeps the same iteration order.
        // Only build a borrowed-key index when that fast path misses.
        let ordered = left.iter().zip(right).all(|((k, _), (l, _))| k == l);
        let by_key = (!ordered).then(|| {
            right
                .iter()
                .map(|(k, v)| (k, *v))
                .collect::<HashMap<_, _>>()
        });
        for ((key, a), (_, b)) in left.iter().zip(right) {
            let b = match &by_key {
                Some(index) => {
                    let Some(&v) = index.get(key) else {
                        return false;
                    };
                    v
                }
                None => *b,
            };
            // Map entries are scalar or message values. Compare scalars
            // here, then release both maps before visiting child messages.
            match (*a, b) {
                (FieldKind::Msg(a), FieldKind::Msg(b)) => children.push((a, b)),
                _ if !values::<CHECK_UNKNOWN>(*a, b, depth) => return false,
                _ => {}
            }
        }
    }
    children
        .into_iter()
        .all(|(a, b)| values::<CHECK_UNKNOWN>(FieldKind::Msg(a), FieldKind::Msg(b), depth))
}
