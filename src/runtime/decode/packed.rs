//! Decode packed primitive values directly into the destination slots.
use super::{FieldKind, FieldType, ParseError, decode_varint, decode_zigzag32, decode_zigzag64};

// Match the geometric growth of individual pushes. Reserving exactly
// seven slots, for example, makes an eighth value in a later wire run
// grow the array to fourteen slots instead of eight.
pub(super) fn reserve_packed(items: &mut Vec<FieldKind>, additional: usize) {
    let total = items.len() + additional;
    if total > items.capacity() {
        items.reserve(total.next_power_of_two() - items.len());
    }
}

// A fixed-width payload gives the exact number of slots. Vec can
// grow once for the whole run, even after earlier occurrences of the field.
pub(super) fn append_fixed<const N: usize>(
    items: &mut Vec<FieldKind>,
    payload: &[u8],
    decode: impl Fn([u8; N]) -> FieldKind,
) -> Result<(), ParseError> {
    if let Ok(single) = payload.try_into() {
        items.push(decode(single));
        return Ok(());
    }
    let chunks = payload.chunks_exact(N);
    let truncated = !chunks.remainder().is_empty();
    reserve_packed(items, chunks.len());
    items.extend(chunks.map(|b| decode(b.try_into().expect("exact chunk"))));
    // Preserve all complete values in a partially successful merge.
    if truncated {
        return Err(ParseError::new(if N == 4 {
            "truncated fixed32"
        } else {
            "truncated fixed64"
        }));
    }
    Ok(())
}

// Dispatch once per packed field. Keep the specialized loops out of the
// shared decoder used for fixed-width and non-repeated fields.
#[inline(never)]
pub(super) fn append_packed_varints(
    ty: FieldType,
    items: &mut Vec<FieldKind>,
    payload: &[u8],
) -> Result<(), ParseError> {
    // Nine terminators prove at least nine values, enough to avoid
    // both the 4-to-8 and 8-to-16 growth steps. The first integer may
    // still be wide. Prove the rest before reserving for the full run.
    if payload.last_chunk::<9>().is_some_and(|end| end.is_ascii()) {
        let mut pos = 0;
        decode_varint(payload, &mut pos)?;
        if payload[pos..].is_ascii() {
            reserve_packed(items, 1 + payload.len() - pos);
        }
    }
    match ty {
        FieldType::Int32 => append_varints(items, payload, |value| FieldKind::I32(value as i32)),
        FieldType::Int64 => append_varints(items, payload, |value| FieldKind::I64(value as i64)),
        FieldType::UInt32 => append_varints(items, payload, |value| FieldKind::U32(value as u32)),
        FieldType::UInt64 => append_varints(items, payload, FieldKind::U64),
        FieldType::SInt32 => append_varints(items, payload, |value| {
            FieldKind::I32(decode_zigzag32(value))
        }),
        FieldType::SInt64 => append_varints(items, payload, |value| {
            FieldKind::I64(decode_zigzag64(value))
        }),
        FieldType::Bool => append_varints(items, payload, |value| FieldKind::Bool(value != 0)),
        _ => Err(ParseError::new("bad packed type")),
    }
}

#[inline]
fn append_varints(
    items: &mut Vec<FieldKind>,
    payload: &[u8],
    convert: impl Fn(u64) -> FieldKind,
) -> Result<(), ParseError> {
    let mut pos = 0;
    while pos < payload.len() {
        items.push(convert(decode_varint(payload, &mut pos)?));
    }
    Ok(())
}
