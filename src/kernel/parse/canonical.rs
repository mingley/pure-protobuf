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
use super::super::encode::number;
use super::super::output::{put_varint, varint_len};
use super::super::table::{Field, Kind};

/// Whether `len` bytes at `q` are what the encoder writes for the number at `v`,
/// which was read from them. A field without presence needs one more test.
///
/// # Safety
/// `v` holds a value of this kind, which is a scalar.
#[inline(always)]
pub(super) unsafe fn is_number(
    kind: Kind,
    signed: bool,
    q: *const u8,
    len: usize,
    v: *const u8,
) -> bool {
    // SAFETY: by the contract.
    unsafe {
        match kind {
            Kind::F32 | Kind::F64 => true,
            Kind::Bool => *q < 2,
            _ => len == 1 || is_varint(q, len, number(kind, signed, v)),
        }
    }
}
/// Whether the varint of `len` bytes at `q` is the shortest one for `v`. That is
/// what was stored, so bits that were dropped make a difference.
#[inline(always)]
unsafe fn is_varint(q: *const u8, len: usize, v: u64) -> bool {
    // SAFETY: a varint has at most ten bytes, and `put_varint` touches ten.
    unsafe {
        // Shorter ones have no bits to drop.
        if len < 5 {
            return varint_len(v) == len;
        }
        let mut shortest = [0u8; 10];
        let end = put_varint(shortest.as_mut_ptr(), v);
        let n = end.offset_from(shortest.as_ptr()) as usize;
        n == len && shortest[..n] == *std::slice::from_raw_parts(q, n)
    }
}

/// Whether the encoder writes the `count` values at `v` as `payload`.
///
/// # Safety
/// The values are those of the payload, and `f` is their field.
#[inline(always)]
pub(super) unsafe fn is_packed(f: &Field, payload: &[u8], v: *const u8, count: usize) -> bool {
    // SAFETY: by the contract.
    unsafe {
        match f.kind {
            Kind::F32 | Kind::F64 => true,
            // One OR over the bytes also finds each that is part of a longer one.
            Kind::Bool => payload.iter().fold(0, |all, b| all | b) < 2,
            _ if count == payload.len() => true,
            _ => is_packed_long(f, payload, v, count),
        }
    }
}
#[inline(never)]
unsafe fn is_packed_long(f: &Field, payload: &[u8], v: *const u8, count: usize) -> bool {
    let width = f.kind.width();
    // Values of four bytes lose bits from five bytes on, others from ten on. The
    // second test sees more than those, which only costs time.
    let look = if width == 4 { look::<1> } else { look::<2> };
    let mut at = 0;
    while at + WINDOW <= payload.len() {
        match look(&payload[at..at + WINDOW]) {
            Look::Good => at += BLOCK,
            Look::Bad => return false,
            // SAFETY: by the contract.
            Look::Long => return unsafe { compare(f, payload, v, count) },
        }
    }
    // The last byte ends a value, so the zeroes behind it are not part of one.
    let mut tail = [0; WINDOW + BLOCK];
    tail[..payload.len() - at].copy_from_slice(&payload[at..]);
    match (look(&tail[..WINDOW]), look(&tail[BLOCK..])) {
        (Look::Bad, _) | (_, Look::Bad) => false,
        (Look::Good, Look::Good) => true,
        // SAFETY: by the contract.
        _ => unsafe { compare(f, payload, v, count) },
    }
}
/// The same, one value at a time.
unsafe fn compare(f: &Field, payload: &[u8], v: *const u8, count: usize) -> bool {
    let (width, signed) = (f.kind.width(), f.is(Field::SIGNED));
    let mut rest = payload;
    for i in 0..count {
        // SAFETY: by the contract of `is_packed`.
        unsafe {
            let v = number(f.kind, signed, v.add(i * width));
            let len = varint_len(v);
            if len > rest.len() || !is_varint(rest.as_ptr(), len, v) || rest[len - 1] > 127 {
                return false;
            }
            rest = &rest[len..];
        }
    }
    rest.is_empty()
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
