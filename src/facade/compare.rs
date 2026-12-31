//! Equality of two messages, without writing them.
//!
//! Maps are equal in any order. Numbers are compared as bits, so a NaN equals
//! itself and the two zeroes differ. A field without presence that holds a zero
//! equals one that is not set, and so does an empty list.

use super::map::Entries;
use super::message::input;
use super::{UpbGetMessagePtr, table};
use crate::internal::{MatcherEq, Private, SealedInternal};
use crate::kernel::DEPTH;
use crate::kernel::encode::is_zero;
use crate::kernel::node::{List, Node, Str, at, has, unknown_runs};
use crate::kernel::table::{Field, Kind, Table};
use std::ptr;

/// Google's `proto_eq` matcher ignores unknown fields at every depth.
impl<T: UpbGetMessagePtr + SealedInternal + std::fmt::Debug> MatcherEq for T {
    fn matches(&self, other: &Self) -> bool {
        compare::<false, _>(self, other)
    }
}

pub(super) fn equal<T: UpbGetMessagePtr>(a: &T, b: &T) -> bool {
    compare::<true, _>(a, b)
}

fn compare<const UNKNOWN: bool, T: UpbGetMessagePtr>(a: &T, b: &T) -> bool {
    let (a, b) = (a.get_ptr(Private).node, b.get_ptr(Private).node);
    // SAFETY: both arguments borrow live messages of this type.
    unsafe { messages::<UNKNOWN>(a, b, table::<<T as UpbGetMessagePtr>::Msg>(), DEPTH) }
}

/// # Safety
/// Both are live messages of type `t`.
unsafe fn messages<const UNKNOWN: bool>(
    a: *const Node,
    b: *const Node,
    t: &'static Table,
    depth: usize,
) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    // SAFETY: by the contract. Values are only read when they are present.
    unsafe {
        if ptr::eq(a, b) {
            return true;
        }
        if let (Some(a), Some(b)) = (input(a), input(b)) {
            // Different input can still mean the same, as with maps.
            if a == b {
                return true;
            }
        }
        if UNKNOWN && !unknown_runs(a).flatten().eq(unknown_runs(b).flatten()) {
            return false;
        }
        t.fields
            .iter()
            .enumerate()
            .all(|(i, f)| match (value(a, i, f), value(b, i, f)) {
                (None, None) => true,
                (Some(a), Some(b)) => values::<UNKNOWN>(a, b, f, depth),
                _ => false,
            })
    }
}

/// The place of field `i`, unless it is as if it were not set.
unsafe fn value(m: *const Node, i: usize, f: &Field) -> Option<*const u8> {
    // SAFETY: `m` has this field.
    unsafe {
        if !has(m, i) {
            return None;
        }
        let value = at::<u8>(m, f.offset);
        let empty = if f.is(Field::REPEATED) {
            (*value.cast::<List>()).len == 0
        } else {
            f.is(Field::IMPLICIT) && is_zero(f.kind, value)
        };
        (!empty).then_some(value.cast_const())
    }
}

unsafe fn values<const UNKNOWN: bool>(
    a: *const u8,
    b: *const u8,
    f: &'static Field,
    depth: usize,
) -> bool {
    // SAFETY: both hold a value of the field.
    unsafe {
        let ((a, m), (b, n)) = if f.is(Field::REPEATED) {
            let (a, b) = (*a.cast::<List>(), *b.cast::<List>());
            if f.is(Field::MAP) {
                let t = f.table();
                return maps::<UNKNOWN>(Entries::new(a, t), Entries::new(b, t), t, depth);
            }
            ((a.ptr.cast_const(), a.len), (b.ptr.cast_const(), b.len))
        } else {
            ((a, 1), (b, 1))
        };
        let len = m as usize;
        if m != n {
            return false;
        }
        match f.kind {
            Kind::Str | Kind::Bytes => {
                let (a, b) = (slice::<Str>(a, len), slice::<Str>(b, len));
                a.iter().zip(b).all(|(a, b)| a.as_slice() == b.as_slice())
            }
            Kind::Msg | Kind::Group => {
                let (a, b) = (slice::<*const Node>(a, len), slice(b, len));
                let mut pairs = a.iter().zip(b);
                pairs.all(|(&a, &b)| messages::<UNKNOWN>(a, b, f.table(), depth))
            }
            // Their bytes have no padding.
            kind => slice::<u8>(a, len * kind.width()) == slice::<u8>(b, len * kind.width()),
        }
    }
}
unsafe fn slice<'a, T>(ptr: *const u8, len: usize) -> &'a [T] {
    // SAFETY: the caller has this many values there.
    unsafe { std::slice::from_raw_parts(ptr.cast(), len) }
}

unsafe fn maps<const UNKNOWN: bool>(
    a: Entries<'_>,
    b: Entries<'_>,
    entry: &'static Table,
    depth: usize,
) -> bool {
    let (left, right) = (a.valid(), b.valid());
    if left.len() != right.len() {
        return false;
    }
    let f = &entry.fields[1];
    // Maps from one source mostly have one order.
    let same_order = left.iter().zip(&right).all(|(&m, &n)| a.key(m) == b.key(n));
    let index: std::collections::HashMap<_, _> = if same_order {
        Default::default()
    } else {
        right.iter().map(|&n| (b.key(n), n)).collect()
    };
    left.iter().enumerate().all(|(i, &m)| {
        let n = if same_order {
            right[i]
        } else if let Some(&n) = index.get(&a.key(m)) {
            n
        } else {
            return false;
        };
        let (x, y) = (a.value(m), b.value(n));
        // SAFETY: both are entries of this type.
        unsafe {
            if !x.is_null() && !y.is_null() {
                return values::<UNKNOWN>(x, y, f, depth);
            }
            // A value that is not set equals an empty one.
            let set = if x.is_null() { y } else { x };
            set.is_null()
                || match f.kind {
                    Kind::Msg | Kind::Group => {
                        let unset = crate::kernel::node::unset();
                        messages::<UNKNOWN>(*set.cast(), unset, f.table(), depth)
                    }
                    kind => is_zero(kind, set),
                }
        }
    })
}
