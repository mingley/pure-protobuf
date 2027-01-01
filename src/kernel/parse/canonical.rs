//! Whether input has the form that the encoder writes.
//!
//! Encoding copies a message that did not change since it was parsed. That is
//! right only if the input says the same in the same form, so a message with
//! one of these loses its `src`, and with it all messages around it:
//!
//! - a singular field that comes twice, or a second member of a oneof
//! - a zero or an empty string in a field without presence
//! - a tag, a length or a number with more bytes than it needs, or one whose
//!   upper bits are dropped, such as a `bool` of 2
//! - a packed list in several parts, an empty one, or a list in its other form
//! - a map entry without its key or its value, with one of them twice, in
//!   another order, or with other fields
//! - a key that comes twice in a map of at most eight entries
//! - an item of a MessageSet in another form than the encoder's
//!
//! # What may still differ
//!
//! These cost time to notice, and are copied as they are:
//!
//! - **Order.** Fields may be in any order, with the elements of a list or a
//!   map between others, and unknown fields and extensions between known ones.
//! - **Keys of larger maps.** All entries with one key are copied, as the input
//!   had them. The last one counts for every reader.
//!
//! Bytes of unknown fields are never changed, copied or not.
use super::super::table::{Field, Kind};
use super::field::each_varint;
use super::scan::{Base, varint};

/// Whether the encoder writes the varint `v` as the bytes from `q` to `end`,
/// which it was read from. A field without presence needs one more test.
#[inline(always)]
pub(super) unsafe fn is_shortest(
    kind: Kind,
    signed: bool,
    v: u64,
    q: *const u8,
    end: *const u8,
) -> bool {
    // SAFETY: the varint ends before `end`.
    unsafe {
        let (len, last) = (end.offset_from(q), *end.sub(1));
        // A last byte of zero adds nothing. Of the tenth byte one bit counts.
        if len != 1 && (last == 0 || len == 10 && last != 1) {
            return false;
        }
    }
    // Whether the value lost no bits when it was stored.
    match kind {
        Kind::Bool => v < 2,
        Kind::V32 if !signed => v == v as u32 as u64,
        Kind::V32 | Kind::Enum => v == v as i32 as u64,
        Kind::Z32 => v == v as u32 as u64,
        _ => true,
    }
}
/// The same for any scalar, without its value.
///
/// # Safety
/// A scalar of this kind was read there.
#[inline(always)]
pub(super) unsafe fn is_number(kind: Kind, signed: bool, q: *const u8, end: *const u8) -> bool {
    // SAFETY: by the contract.
    unsafe {
        let len = end.offset_from(q);
        match kind {
            Kind::F32 | Kind::F64 => true,
            Kind::Bool => *q < 2,
            // Up to four bytes no bits are dropped.
            _ if len < 5 => len == 1 || *end.sub(1) != 0,
            _ => is_shortest(kind, signed, varint::<Base>(q).0, q, end),
        }
    }
}

/// Whether the encoder writes the `count` varints of `payload` like this.
#[inline(always)]
pub(super) fn is_packed(f: &Field, payload: &[u8], count: usize) -> bool {
    match f.kind {
        // One OR over the bytes also finds each that is part of a longer one.
        Kind::Bool => payload.iter().fold(0, |all, b| all | b) < 2,
        _ if count == payload.len() => true,
        _ => is_packed_long(f, payload),
    }
}
#[inline(never)]
fn is_packed_long(f: &Field, payload: &[u8]) -> bool {
    // Values of four bytes lose bits from five bytes on, others from ten on. The
    // second test sees more than those, which only costs time.
    let look = if f.kind.width() == 4 {
        look::<1>
    } else {
        look::<2>
    };
    let mut at = 0;
    while at + WINDOW <= payload.len() {
        match look(&payload[at..at + WINDOW]) {
            Look::Good => at += BLOCK,
            Look::Bad => return false,
            Look::Long => return compare(f, payload),
        }
    }
    // The last byte ends a value, so the zeroes behind it are not part of one.
    let mut tail = [0; WINDOW + BLOCK];
    tail[..payload.len() - at].copy_from_slice(&payload[at..]);
    match (look(&tail[..WINDOW]), look(&tail[BLOCK..])) {
        (Look::Bad, _) | (_, Look::Bad) => false,
        (Look::Good, Look::Good) => true,
        _ => compare(f, payload),
    }
}
/// The same, one value at a time.
fn compare(f: &Field, payload: &[u8]) -> bool {
    let signed = f.is(Field::SIGNED);
    let mut good = true;
    // SAFETY: the last byte ends a value, and the closure gets each of them.
    unsafe {
        each_varint(payload.as_ptr(), payload.len(), |_, v, q, end| {
            good &= is_shortest(f.kind, signed, v, q, end);
        });
    }
    good
}

/// Bytes that are looked at together.
const BLOCK: usize = 16;
/// They and those after them that belong to the same values.
const WINDOW: usize = BLOCK + 8;
enum Look {
    Good,
    /// A value ends with a byte that adds nothing.
    Bad,
    /// A value may be so long that it lost its upper bits.
    Long,
}
/// Looks at bytes instead of values, so that there is no branch for each value.
#[inline(always)]
fn look<const STEP: usize>(window: &[u8]) -> Look {
    let (mut zero, mut run) = (0, 0);
    for i in 0..BLOCK {
        zero |= window[i] & if window[i + 1] == 0 { 128 } else { 0 };
        run |= window[i] & window[i + STEP] & window[i + 2 * STEP] & window[i + 3 * STEP];
    }
    match (zero, run) {
        (0, 0..128) => Look::Good,
        (0, _) => Look::Long,
        _ => Look::Bad,
    }
}
