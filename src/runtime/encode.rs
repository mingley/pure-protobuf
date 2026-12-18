#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::error::SerializeError;
use crate::internal::{Private, SealedInternal};
use crate::message::Serialize;
use crate::wire::{
    WIRE_EGROUP, WIRE_I32, WIRE_I64, WIRE_SGROUP, WIRE_VARINT, encode_len_field, encode_tag,
    encode_varint,
};

use super::{FieldKind, FieldType, MiniField, MiniTablePtr, MsgData, UpbGetMessagePtr};

fn delimited_len(number: u32, payload: u64) -> u64 {
    crate::wire::tag_len(number, crate::wire::WIRE_LEN) + crate::wire::varint_len(payload) + payload
}

// Booleans have a fixed width too: their canonical varints are 0 or 1.
#[derive(Clone, Copy)]
enum FixedPacking {
    Bool = 1,
    Bits32 = 4,
    Bits64 = 8,
}

fn fixed_packing(ty: FieldType) -> Option<FixedPacking> {
    match ty {
        FieldType::Float | FieldType::Fixed32 | FieldType::SFixed32 => Some(FixedPacking::Bits32),
        FieldType::Double | FieldType::Fixed64 | FieldType::SFixed64 => Some(FixedPacking::Bits64),
        FieldType::Bool => Some(FixedPacking::Bool),
        _ => None,
    }
}

// Keep the field type visible to the packed loop and avoid a call per scalar.
#[inline(always)]
fn packed_item_len(ty: FieldType, slot: FieldKind) -> u64 {
    use crate::wire::{encode_zigzag32, encode_zigzag64, varint_len};
    match ty {
        FieldType::Float | FieldType::Fixed32 | FieldType::SFixed32 => 4,
        FieldType::Double | FieldType::Fixed64 | FieldType::SFixed64 => 8,
        FieldType::SInt32 => varint_len(encode_zigzag32(slot_i32(slot))),
        FieldType::SInt64 => varint_len(encode_zigzag64(slot_i64(slot))),
        FieldType::Int32 | FieldType::Enum => varint_len(slot_i32(slot) as i64 as u64),
        FieldType::UInt32 => varint_len(u64::from(slot_u32(slot))),
        FieldType::Int64 => varint_len(slot_i64(slot) as u64),
        FieldType::UInt64 => varint_len(slot_u64(slot)),
        FieldType::Bool => 1,
        _ => 0,
    }
}

fn map_key_len(ty: FieldType, key: &[u8]) -> u64 {
    use crate::wire::{encode_zigzag32, encode_zigzag64, varint_len};
    let payload = match ty {
        FieldType::String | FieldType::Bytes => return delimited_len(1, key.len() as u64),
        FieldType::Fixed32 | FieldType::SFixed32 => 4,
        FieldType::Fixed64 | FieldType::SFixed64 => 8,
        FieldType::Bool => varint_len(u64::from(key.first().copied().unwrap_or(0))),
        FieldType::SInt32 => varint_len(encode_zigzag32(i32_from_key_bytes(key))),
        FieldType::SInt64 => varint_len(encode_zigzag64(i64_from_key_bytes(key))),
        FieldType::Int64 | FieldType::UInt64 => varint_len(u64_from_key_bytes(key)),
        FieldType::UInt32 => varint_len(u64::from(i32_from_key_bytes(key) as u32)),
        _ => varint_len(i32_from_key_bytes(key) as i64 as u64),
    };
    // Field 1's tag is one byte for every legal wire type.
    1 + payload
}

// upb starts at 100 and rejects a present submessage when decrement reaches
// zero. Map-entry framing and repeated containers do not consume a level.
const ROOT_BUDGET: u32 = crate::RECURSION_LIMIT - 1;
fn child_budget(remaining: u32) -> Result<u32, SerializeError> {
    remaining
        .checked_sub(1)
        .ok_or_else(|| SerializeError::new("maximum encoding depth exceeded"))
}

fn message_len(data: *const MsgData, remaining: u32) -> Result<u64, SerializeError> {
    // SAFETY: serialization's caller owns the live message and linked tables.
    let data = unsafe { &*data };
    let Some(table) = (unsafe { data.mt.0.as_ref() }) else {
        return Ok(0);
    };
    let mut length = data.unknown.encoded_len();
    for (field, slot) in table.fields.iter().zip(data.slots.iter()) {
        if !slot.is_present() {
            continue;
        }
        if let FieldKind::ByteIndex { owner, index } = *slot {
            let bytes = data
                .indexed(owner, index)
                .ok_or_else(|| SerializeError::new("missing byte payload"))?;
            length += delimited_len(field.number, bytes.len() as u64);
        } else {
            length += slot_len(field, *slot, remaining)?;
        }
    }
    Ok(length)
}

// Keep the variable-width loop out of fixed-size calculations.
#[inline(never)]
fn packed_varint_len(ty: FieldType, items: &[FieldKind]) -> u64 {
    if ty == FieldType::Int64 {
        // Decoded values already have the signed representation.
        return items
            .iter()
            .map(|&item| match item {
                FieldKind::I64(value) => crate::wire::varint_len(value as u64),
                _ => packed_item_len(FieldType::Int64, item),
            })
            .sum();
    }
    items.iter().map(|&item| packed_item_len(ty, item)).sum()
}

// Keep the scalar path in the field loop. Collection sizing stays out of line.
#[inline(always)]
fn slot_len(field: &MiniField, slot: FieldKind, remaining: u32) -> Result<u64, SerializeError> {
    Ok(match slot {
        FieldKind::Empty => 0,
        FieldKind::ByteIndex { .. } => return Err(SerializeError::new("missing byte array")),
        FieldKind::Inline(value) => delimited_len(field.number, value.as_slice().len() as u64),
        FieldKind::Bytes(raw) if !raw.is_null() => {
            // SAFETY: byte slots belong to the live message's arena.
            delimited_len(field.number, unsafe { (*raw).len() } as u64)
        }
        FieldKind::Msg(raw) if !raw.is_null() => {
            let length = message_len(raw, child_budget(remaining)?)?;
            if field.ty == FieldType::Group {
                crate::wire::tag_len(field.number, WIRE_SGROUP)
                    + length
                    + crate::wire::tag_len(field.number, WIRE_EGROUP)
            } else {
                delimited_len(field.number, length)
            }
        }
        FieldKind::Repeated(raw) if !raw.is_null() => {
            // SAFETY: array slots belong to the live message's arena.
            let array = unsafe { &*raw };
            repeated_len(field, array, remaining)?
        }
        FieldKind::Map(raw) if !raw.is_null() => {
            // SAFETY: map slots belong to the live message's arena.
            let map = unsafe { &*raw };
            map_len(field, map, remaining)?
        }
        _ => {
            let payload = packed_item_len(field.ty, slot);
            if payload == 0 {
                return Ok(0);
            }
            // The low three bits of a tag do not affect its varint width.
            crate::wire::tag_len(field.number, WIRE_VARINT) + payload
        }
    })
}

fn repeated_len(
    field: &MiniField,
    array: &super::RawArrayInner,
    remaining: u32,
) -> Result<u64, SerializeError> {
    if let Some(run) = array.items.untouched() {
        if let Some(wire) = run.canonical(field.number) {
            return Ok(wire.len() as u64);
        }
        return (0..run.len())
            .map(|i| {
                let value = run
                    .get(i)
                    .ok_or_else(|| SerializeError::new("invalid byte index"))?;
                Ok(delimited_len(field.number, value.len() as u64))
            })
            .sum();
    }
    let items = array.items.borrow();
    if field.packed {
        let payload = match fixed_packing(field.ty) {
            Some(width) => width as u64 * items.len() as u64,
            None => packed_varint_len(field.ty, &items),
        };
        return Ok(if payload == 0 {
            0
        } else {
            delimited_len(field.number, payload)
        });
    }
    let element = MiniField {
        repeated: false,
        packed: false,
        ..*field
    };
    items
        .iter()
        .map(|item| match *item {
            FieldKind::ByteIndex { owner, index } => {
                let bytes = array
                    .items
                    .indexed(owner, index)
                    .ok_or_else(|| SerializeError::new("invalid repeated byte range"))?;
                Ok(delimited_len(field.number, bytes.len() as u64))
            }
            item => slot_len(&element, item, remaining),
        })
        .sum()
}

fn map_len(
    field: &MiniField,
    map: &super::RawMapInner,
    remaining: u32,
) -> Result<u64, SerializeError> {
    let (key_type, value) = map_fields(field);
    let entries = map.entries.borrow();
    let mut length = 0;
    for (key, item) in entries.iter() {
        let payload = map_key_len(key_type, key) + slot_len(&value, *item, remaining)?;
        length += delimited_len(field.number, payload);
    }
    Ok(length)
}

fn encode_map_key(ty: FieldType, k: &[u8], out: &mut Vec<u8>) {
    match ty {
        FieldType::String | FieldType::Bytes => encode_bytes(out, 1, k),
        FieldType::Bool => {
            encode_tag(out, 1, WIRE_VARINT);
            encode_varint(out, k.first().copied().unwrap_or(0) as u64);
        }
        FieldType::Fixed32 | FieldType::SFixed32 => {
            encode_tag(out, 1, WIRE_I32);
            let mut b = [0u8; 4];
            let n = k.len().min(4);
            b[..n].copy_from_slice(&k[..n]);
            out.extend_from_slice(&b);
        }
        FieldType::Fixed64 | FieldType::SFixed64 => {
            encode_tag(out, 1, WIRE_I64);
            let mut b = [0u8; 8];
            let n = k.len().min(8);
            b[..n].copy_from_slice(&k[..n]);
            out.extend_from_slice(&b);
        }
        FieldType::SInt32 => {
            encode_tag(out, 1, WIRE_VARINT);
            let v = i32_from_key_bytes(k);
            encode_varint(out, crate::wire::encode_zigzag32(v));
        }
        FieldType::SInt64 => {
            encode_tag(out, 1, WIRE_VARINT);
            let v = i64_from_key_bytes(k);
            encode_varint(out, crate::wire::encode_zigzag64(v));
        }
        FieldType::Int64 | FieldType::UInt64 => {
            encode_tag(out, 1, WIRE_VARINT);
            encode_varint(out, u64_from_key_bytes(k));
        }
        FieldType::UInt32 => {
            encode_tag(out, 1, WIRE_VARINT);
            encode_varint(out, u64::from(i32_from_key_bytes(k) as u32));
        }
        _ => {
            encode_tag(out, 1, WIRE_VARINT);
            encode_varint(out, i32_from_key_bytes(k) as i64 as u64);
        }
    }
}

fn i32_from_key_bytes(k: &[u8]) -> i32 {
    let mut b = [0u8; 4];
    let n = k.len().min(4);
    b[..n].copy_from_slice(&k[..n]);
    i32::from_le_bytes(b)
}

fn i64_from_key_bytes(k: &[u8]) -> i64 {
    let mut b = [0u8; 8];
    let n = k.len().min(8);
    b[..n].copy_from_slice(&k[..n]);
    i64::from_le_bytes(b)
}

fn u64_from_key_bytes(k: &[u8]) -> u64 {
    i64_from_key_bytes(k) as u64
}

fn encode_bytes(out: &mut Vec<u8>, number: u32, payload: &[u8]) {
    if payload.len() >= 8 && payload.len() > out.capacity() - out.len() {
        // When a large field fills its parent, leave space for the parent's
        // length to widen too. The estimate only affects capacity.
        let size = delimited_len(number, payload.len() as u64);
        let extra = if out.is_empty() {
            0
        } else {
            crate::wire::varint_len(size) - 1
        };
        out.reserve((size + extra) as usize);
    }
    write_bytes(out, number, payload);
}

// Common short tags and lengths fit in a single two-byte append.
#[inline(always)]
fn write_bytes(out: &mut Vec<u8>, number: u32, payload: &[u8]) {
    if number < 16 && payload.len() < 128 {
        out.extend_from_slice(&[
            ((number << 3) | crate::wire::WIRE_LEN) as u8,
            payload.len() as u8,
        ]);
        crate::wire::WireOut::put_slice(out, payload);
    } else {
        encode_len_field(out, number, payload);
    }
}

fn encode_msg(
    data: *const MsgData,
    out: &mut Vec<u8>,
    remaining: u32,
) -> Result<(), SerializeError> {
    unsafe {
        let d = &*data;
        if d.mt.0.is_null() {
            return Ok(());
        }
        let table = &*d.mt.0;
        if out.is_empty() {
            out.reserve(initial_capacity(&d.slots));
        }
        for (field, slot) in table.fields.iter().zip(d.slots.iter()) {
            match slot {
                FieldKind::Empty => {}
                FieldKind::Inline(value) => encode_bytes(out, field.number, value.as_slice()),
                FieldKind::ByteIndex { owner, index } => {
                    let bytes = d
                        .indexed(*owner, *index)
                        .ok_or_else(|| SerializeError::new("missing byte payload"))?;
                    encode_bytes(out, field.number, bytes);
                }
                other => encode_slot_at_depth(field, *other, out, remaining)?,
            }
        }
        d.unknown.encode(out);
    }
    Ok(())
}

pub(super) fn slot_u32(slot: FieldKind) -> u32 {
    match slot {
        FieldKind::U32(v) => v,
        FieldKind::I32(v) => v as u32,
        FieldKind::F32(v) => v.to_bits(),
        _ => 0,
    }
}

pub(super) fn slot_u64(slot: FieldKind) -> u64 {
    match slot {
        FieldKind::U64(v) => v,
        FieldKind::I64(v) => v as u64,
        FieldKind::F64(v) => v.to_bits(),
        FieldKind::U32(v) => v as u64,
        FieldKind::I32(v) => v as u64,
        _ => 0,
    }
}

fn slot_i32(slot: FieldKind) -> i32 {
    match slot {
        FieldKind::I32(v) => v,
        FieldKind::U32(v) => v as i32,
        FieldKind::F32(v) => v.to_bits() as i32,
        _ => 0,
    }
}

fn slot_i64(slot: FieldKind) -> i64 {
    match slot {
        FieldKind::I64(v) => v,
        FieldKind::U64(v) => v as i64,
        FieldKind::I32(v) => v as i64,
        FieldKind::U32(v) => v as i64,
        FieldKind::F64(v) => v.to_bits() as i64,
        _ => 0,
    }
}

fn encode_i32_bits(out: &mut Vec<u8>, number: u32, bits: u32) {
    encode_tag(out, number, WIRE_I32);
    out.extend_from_slice(&bits.to_le_bytes());
}

fn encode_i64_bits(out: &mut Vec<u8>, number: u32, bits: u64) {
    encode_tag(out, number, WIRE_I64);
    out.extend_from_slice(&bits.to_le_bytes());
}

// Extend once with an iterator over fixed-size byte arrays. The first slot
// selects the common conversion, but it cannot dictate the others. A signed
// fixed field may contain unsigned slots from parsing and signed slots from edits.
macro_rules! fixed_words {
    ($items:expr, $out:expr, $bits:ident, $width:literal, $($kind:ident),+) => {{
        #[cold]
        fn convert(item: FieldKind) -> [u8; $width] {
            $bits(item).to_le_bytes()
        }
        match $items {
            [only] => $out.extend_from_slice(&$bits(*only).to_le_bytes()),
            $(
                [FieldKind::$kind(_), ..] => $out.extend($items.iter().flat_map(|&item| {
                    match item {
                        FieldKind::$kind(value) => value.to_le_bytes(),
                        other => convert(other),
                    }
                })),
            )+
            _ => $out.extend($items.iter().copied().flat_map(convert)),
        }
    }};
}

fn reserve_packed(out: &mut Vec<u8>, number: u32, len: u64) {
    // An eight-byte payload plus its header outgrows the initial Vec.
    // Reserve once, retaining the usual room for a following field.
    if out.capacity() == 0 && len >= 8 {
        out.reserve(delimited_len(number, len).max(16) as usize);
    }
}

// Keep the specialized loops out of the scalar and varint encoding paths.
#[inline(never)]
fn encode_fixed_packed(width: FixedPacking, number: u32, items: &[FieldKind], out: &mut Vec<u8>) {
    let len = width as u64 * items.len() as u64;
    reserve_packed(out, number, len);
    crate::wire::encode_len_header(out, number, len);
    match width {
        FixedPacking::Bits32 => fixed_words!(items, out, slot_u32, 4, U32, I32, F32),
        FixedPacking::Bits64 => fixed_words!(items, out, slot_u64, 8, U64, I64, F64),
        FixedPacking::Bool => {
            out.extend(
                items
                    .iter()
                    .map(|item| u8::from(matches!(item, FieldKind::Bool(true)))),
            );
        }
    }
}

fn encode_packed(f: &MiniField, items: &[FieldKind], out: &mut Vec<u8>) {
    if items.is_empty() {
        return;
    }
    if let Some(width) = fixed_packing(f.ty) {
        encode_fixed_packed(width, f.number, items, out);
    } else {
        encode_packed_varints(f, items, out);
    }
}

// Select the conversion once per field. Sizing and writing use the same
// conversion so the payload can go directly into the destination.
#[inline(never)]
fn encode_packed_varints(f: &MiniField, items: &[FieldKind], out: &mut Vec<u8>) {
    fn write(
        number: u32,
        items: &[FieldKind],
        out: &mut Vec<u8>,
        value: impl Fn(FieldKind) -> u64,
    ) {
        let len = items
            .iter()
            .map(|&item| crate::wire::varint_len(value(item)))
            .sum();
        reserve_packed(out, number, len);
        crate::wire::encode_len_header(out, number, len);
        // Match the growth of extend_from_slice after the header, even
        // when the destination already holds other fields.
        out.reserve(len as usize);
        for &item in items {
            encode_varint(out, value(item));
        }
    }

    match f.ty {
        FieldType::SInt32 => write(f.number, items, out, |item| {
            crate::wire::encode_zigzag32(slot_i32(item))
        }),
        FieldType::SInt64 => write(f.number, items, out, |item| {
            crate::wire::encode_zigzag64(slot_i64(item))
        }),
        FieldType::Int32 | FieldType::Enum => {
            write(f.number, items, out, |item| slot_i32(item) as i64 as u64)
        }
        FieldType::UInt32 => write(f.number, items, out, |item| u64::from(slot_u32(item))),
        FieldType::Int64 => write(f.number, items, out, |item| slot_i64(item) as u64),
        FieldType::UInt64 => write(f.number, items, out, slot_u64),
        _ => {}
    }
}

fn encode_scalar_slot(f: &MiniField, slot: FieldKind, out: &mut Vec<u8>) {
    let value = match f.ty {
        FieldType::SInt32 => crate::wire::encode_zigzag32(slot_i32(slot)),
        FieldType::SInt64 => crate::wire::encode_zigzag64(slot_i64(slot)),
        FieldType::Fixed32 | FieldType::SFixed32 | FieldType::Float => {
            return encode_i32_bits(out, f.number, slot_u32(slot));
        }
        FieldType::Fixed64 | FieldType::SFixed64 | FieldType::Double => {
            return encode_i64_bits(out, f.number, slot_u64(slot));
        }
        FieldType::Int32 | FieldType::Enum => slot_i32(slot) as i64 as u64,
        FieldType::UInt32 => u64::from(slot_u32(slot)),
        FieldType::Int64 => slot_i64(slot) as u64,
        FieldType::UInt64 => slot_u64(slot),
        FieldType::Bool => u64::from(matches!(slot, FieldKind::Bool(true)) || slot_u32(slot) != 0),
        _ => return,
    };
    encode_tag(out, f.number, WIRE_VARINT);
    encode_varint(out, value);
}

fn map_fields(f: &MiniField) -> (FieldType, MiniField) {
    // SAFETY: linked MiniTables outlive their arena messages.
    let fields = unsafe { f.sub.0.as_ref() }
        .map(|table| table.fields.as_slice())
        .unwrap_or_default();
    let key = fields
        .iter()
        .find(|field| field.number == 1)
        .map_or(FieldType::String, |field| field.ty);
    let mut value = fields
        .iter()
        .find(|field| field.number == 2)
        .copied()
        .unwrap_or(MiniField {
            number: 2,
            ty: FieldType::Int32,
            repeated: false,
            packed: false,
            proto3_singular: false,
            required: false,
            is_map: false,
            sub: MiniTablePtr::dangling(),
            closed_enum: None,
            oneof_group: 0,
        });
    value.repeated = false;
    value.packed = false;
    value.is_map = false;
    (key, value)
}

#[cfg(test)]
pub(crate) fn encode_slot(f: &MiniField, slot: FieldKind, out: &mut Vec<u8>) {
    encode_slot_at_depth(f, slot, out, ROOT_BUDGET).expect("test slot fits the encoding depth");
}

// Write a child or map entry directly into the parent. A one-byte length
// leaves short payloads in place. Grow the prefix only for longer payloads.
fn encode_delimited(
    out: &mut Vec<u8>,
    number: u32,
    write: impl FnOnce(&mut Vec<u8>) -> Result<(), SerializeError>,
) -> Result<(), SerializeError> {
    encode_tag(out, number, crate::wire::WIRE_LEN);
    let prefix = out.len();
    out.push(0);
    write(out)?;
    let len = out.len() - prefix - 1;
    if len < 128 {
        out[prefix] = len as u8;
    } else {
        widen_length(out, prefix, len);
    }
    Ok(())
}

#[inline(never)]
fn widen_length(out: &mut Vec<u8>, prefix: usize, len: usize) {
    let end = out.len();
    let extra = crate::wire::varint_len(len as u64) as usize - 1;
    // A few extra prefix bytes should not double a large buffer.
    out.reserve_exact(extra);
    out.resize(end + extra, 0);
    crate::copy_counts::note_emit(len);
    out.copy_within(prefix + 1..end, prefix + 1 + extra);
    let mut header = &mut out[prefix..prefix + 1 + extra];
    encode_varint(&mut header, len as u64);
}

#[inline(never)]
fn encode_variable_run(
    out: &mut Vec<u8>,
    number: u32,
    run: &super::ByteRun,
) -> Result<(), SerializeError> {
    // Estimate once per run. Bound both the contribution of an unusual first
    // value and the total speculative reservation.
    let width = 2 + run.get(0).map_or(0, |value| value.len().min(16));
    out.reserve(run.len().saturating_mul(width).min(16 * 1024));
    for i in 0..run.len() {
        let value = run
            .get(i)
            .ok_or_else(|| SerializeError::new("invalid byte index"))?;
        write_bytes(out, number, value);
    }
    Ok(())
}

fn encode_slot_at_depth(
    f: &MiniField,
    slot: FieldKind,
    out: &mut Vec<u8>,
    remaining: u32,
) -> Result<(), SerializeError> {
    match slot {
        FieldKind::Empty => {}
        FieldKind::ByteIndex { .. } => return Err(SerializeError::new("missing byte array")),
        FieldKind::Inline(value) => encode_bytes(out, f.number, value.as_slice()),
        FieldKind::Bytes(p) if !p.is_null() => unsafe {
            encode_bytes(out, f.number, &*p);
        },
        FieldKind::Msg(p) if !p.is_null() => {
            let remaining = child_budget(remaining)?;
            if f.ty == FieldType::Group {
                encode_tag(out, f.number, WIRE_SGROUP);
                encode_msg(p, out, remaining)?;
                encode_tag(out, f.number, WIRE_EGROUP);
            } else {
                encode_delimited(out, f.number, |out| encode_msg(p, out, remaining))?;
            }
        }
        FieldKind::Repeated(p) if !p.is_null() => unsafe {
            if let Some(run) = (*p).items.untouched() {
                if let Some(wire) = run.canonical(f.number) {
                    out.extend_from_slice(wire);
                } else {
                    encode_variable_run(out, f.number, run)?;
                }
            } else if f.packed {
                encode_packed(f, &(*p).items.borrow(), out);
            } else {
                let element = MiniField {
                    repeated: false,
                    packed: false,
                    ..*f
                };
                for item in (*p).items.borrow().iter() {
                    if let FieldKind::ByteIndex { owner, index } = *item {
                        let bytes = (*p)
                            .items
                            .indexed(owner, index)
                            .ok_or_else(|| SerializeError::new("invalid repeated byte range"))?;
                        encode_len_field(out, f.number, bytes);
                        continue;
                    }
                    encode_slot_at_depth(&element, *item, out, remaining)?;
                }
            }
        },
        FieldKind::Map(p) if !p.is_null() => unsafe {
            let (key_ty, val_f) = map_fields(f);
            for (k, v) in (*p).entries.borrow().iter() {
                encode_delimited(out, f.number, |out| {
                    encode_map_key(key_ty, k, out);
                    encode_slot_at_depth(&val_f, *v, out, remaining)
                })?;
            }
        },
        _ => encode_scalar_slot(f, slot, out),
    }
    Ok(())
}

// Sample at most eight root fields instead of traversing the whole tree.
// Three fields can overflow Vec's initial eight bytes. For denser roots,
// budget a scalar and tag per field, capped at 512 bytes on wide schemas.
fn initial_capacity(slots: &[FieldKind]) -> usize {
    if slots.len() < 4 {
        return 0;
    }
    let present = slots
        .iter()
        .take(8)
        .filter(|slot| slot.is_present())
        .count();
    match present {
        0..=2 => 0,
        3 => 16,
        _ => 16 * slots.len().clamp(8, 32),
    }
}

impl<T> Serialize for T
where
    Self: SealedInternal + UpbGetMessagePtr,
{
    fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
        let mut out = Vec::new();
        encode_msg(self.get_ptr(Private).raw, &mut out, ROOT_BUDGET)?;
        Ok(out)
    }
    fn __message_eq(&self, other: &Self) -> bool {
        super::compare::equal(self, other)
    }

    fn serialized_len(&self) -> usize {
        // An unencodable tree has no representable payload length. Preserve
        // the existing sentinel for callers checking a frame or size limit.
        message_len(self.get_ptr(Private).raw, ROOT_BUDGET)
            .ok()
            .and_then(|length| usize::try_from(length).ok())
            .unwrap_or(usize::MAX)
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "fixtures own exact slot and presence layouts"
)]
mod length_tests {
    use super::*;
    use crate::runtime::{Arena, MiniTable};

    fn field(ty: FieldType) -> MiniField {
        MiniField {
            number: 16384,
            ty,
            repeated: false,
            packed: false,
            proto3_singular: false,
            required: false,
            is_map: false,
            sub: MiniTablePtr::dangling(),
            closed_enum: None,
            oneof_group: 0,
        }
    }

    fn check(field: MiniField, slot: FieldKind) {
        let mut encoded = Vec::new();
        encode_slot(&field, slot, &mut encoded);
        assert_eq!(
            slot_len(&field, slot, ROOT_BUDGET).unwrap(),
            encoded.len() as u64,
            "{field:?} {slot:?}"
        );
    }

    #[test]
    fn gathered_bytes_keep_canonical_tags_and_lengths() {
        let values = [0, 1, 127, 128, 16_383, 16_384].map(|n| vec![42; n]);
        let run = crate::runtime::ByteRun::gathered(values.iter().map(Vec::as_slice));
        for number in [1, 15, 16, 2048] {
            let mut expected = vec![8, 1];
            for value in &values {
                encode_len_field(&mut expected, number, value);
            }
            let mut actual = vec![8, 1];
            encode_variable_run(&mut actual, number, &run).unwrap();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn child_prefixes_widen_without_disturbing_adjacent_fields() {
        for len in [0, 1, 122, 123, 127, 128, 16_377, 16_378, 16_383, 16_384] {
            let payload: Vec<_> = (0..len).map(|n| n as u8).collect();
            let mut expected = vec![8, 42];
            let mut entry = vec![10, 1, b'k'];
            encode_len_field(&mut entry, 2, &payload);
            encode_len_field(&mut expected, 16_384, &entry);
            encode_len_field(&mut expected, 16_384, &[]);

            let mut actual = vec![8, 42];
            encode_delimited(&mut actual, 16_384, |out| {
                encode_map_key(FieldType::String, b"k", out);
                encode_delimited(out, 2, |out| {
                    out.extend_from_slice(&payload);
                    Ok(())
                })
            })
            .unwrap();
            encode_delimited(&mut actual, 16_384, |_| Ok(())).unwrap();
            assert_eq!(actual, expected, "payload length {len}");
        }
    }

    #[test]
    fn sizing_and_writing_bound_a_live_chain_even_when_the_leaf_is_empty() {
        let table = MiniTable {
            fields: vec![field(FieldType::Message)],
            is_map: false,
            enforce_utf8: false,
        };
        let arena = Arena::new();
        let mut root = arena.alloc_msg(MiniTablePtr(&table));
        for edges in 0..=crate::RECURSION_LIMIT {
            let mut encoded = Vec::new();
            let written = encode_msg(root, &mut encoded, ROOT_BUDGET);
            let length = message_len(root, ROOT_BUDGET);
            if edges < crate::RECURSION_LIMIT {
                written.unwrap();
                assert_eq!(length.unwrap(), encoded.len() as u64);
            } else {
                assert_eq!(written.unwrap_err(), length.unwrap_err());
            }
            let parent = arena.alloc_msg(MiniTablePtr(&table));
            // SAFETY: a fresh arena node is exclusively borrowed for linking;
            // all previously allocated descendants remain stable in the arena.
            let node = unsafe { &mut *parent };
            node.slots[0] = FieldKind::Msg(root);
            root = parent;
        }
    }

    #[test]
    fn sparse_slots_preserve_repeated_unknown_and_explicit_default_values() {
        let words = MiniField {
            number: 1,
            repeated: true,
            packed: true,
            ..field(FieldType::Fixed32)
        };
        let table = MiniTable {
            fields: vec![
                words,
                MiniField {
                    number: 2,
                    ..field(FieldType::Int32)
                },
                MiniField { number: 3, ..words },
                MiniField { number: 4, ..words },
            ],
            is_map: false,
            enforce_utf8: false,
        };
        let arena = Arena::new();
        let raw = arena.alloc_array();
        crate::runtime::kernel_array_push(raw, 0x0403_0201u32, Some(&arena), None);
        let mut message = MsgData {
            mt: MiniTablePtr(&table),
            slots: vec![FieldKind::Repeated(raw), FieldKind::Empty, FieldKind::Empty].into(),
            strs: Default::default(),
            unknown: Default::default(),
        };
        message
            .unknown
            .fields
            .push(crate::wire::UnknownField::Varint {
                number: 5,
                value: 7,
            });
        let mut encoded = Vec::new();
        encode_msg(&message, &mut encoded, ROOT_BUDGET).unwrap();
        assert_eq!(encoded, [10, 4, 1, 2, 3, 4, 40, 7]);
        assert_eq!(
            message_len(&message, ROOT_BUDGET).unwrap(),
            encoded.len() as u64
        );

        // An explicitly present scalar still contributes its default value.
        message.slots[1] = FieldKind::I32(0);
        encoded.clear();
        encode_msg(&message, &mut encoded, ROOT_BUDGET).unwrap();
        assert_eq!(encoded, [10, 4, 1, 2, 3, 4, 16, 0, 40, 7]);
        assert_eq!(
            message_len(&message, ROOT_BUDGET).unwrap(),
            encoded.len() as u64
        );
    }

    #[test]
    fn uint32_map_keys_use_unsigned_varints() {
        let mut encoded = Vec::new();
        encode_map_key(FieldType::UInt32, &u32::MAX.to_le_bytes(), &mut encoded);
        assert_eq!(encoded, [8, 255, 255, 255, 255, 15]);
        assert_eq!(map_key_len(FieldType::UInt32, &u32::MAX.to_le_bytes()), 6);
    }

    #[test]
    fn packed_int64_size_matches_writing_decoded_and_edited_slots() {
        use FieldKind::{I32, I64, U32, U64};
        let f = MiniField {
            number: 16,
            repeated: true,
            packed: true,
            ..field(FieldType::Int64)
        };
        let arena = Arena::new();
        let raw = arena.alloc_array();
        // SAFETY: the arena retains this array until the end of the test.
        let items = unsafe { &(*raw).items };
        for n in [0, 1, 127, 128, 16_383, 16_384] {
            *items.borrow_mut() = vec![I64(1); n];
            for extra in [
                None,
                Some(I64(i64::MIN)),
                Some(I64(128)),
                Some(U64(u64::MAX)),
                Some(I32(-1)),
                Some(U32(u32::MAX)),
            ] {
                items.borrow_mut().extend(extra);
                let mut encoded = Vec::new();
                encode_packed(&f, &items.borrow(), &mut encoded);
                assert_eq!(
                    slot_len(&f, FieldKind::Repeated(raw), ROOT_BUDGET).unwrap(),
                    encoded.len() as u64
                );
            }
        }
    }

    #[test]
    fn packed_signed_fixed_fields_mix_decoded_and_edited_slots() {
        let cases: &[(FieldType, &[FieldKind], &[u8])] = &[
            (
                FieldType::SFixed32,
                &[
                    FieldKind::U32(0x1234_5678),
                    FieldKind::I32(-1),
                    FieldKind::U32(0),
                ],
                &[0x78, 0x56, 0x34, 0x12, 255, 255, 255, 255, 0, 0, 0, 0],
            ),
            (
                FieldType::SFixed64,
                &[
                    FieldKind::I64(i64::MIN),
                    FieldKind::U64(0x0102_0304_0506_0708),
                ],
                &[0, 0, 0, 0, 0, 0, 0, 0x80, 8, 7, 6, 5, 4, 3, 2, 1],
            ),
        ];
        for &(ty, items, payload) in cases {
            let f = MiniField {
                repeated: true,
                packed: true,
                ..field(ty)
            };
            let mut expected = Vec::new();
            encode_len_field(&mut expected, f.number, payload);
            let mut encoded = Vec::new();
            encode_packed(&f, items, &mut encoded);
            assert_eq!(encoded, expected, "{ty:?}");
        }
    }

    #[test]
    fn packed_varints_keep_the_growth_of_a_single_payload_append() {
        use FieldKind::{I32, I64, U32, U64};
        let cases = [
            (FieldType::Int32, U32(u32::MAX), u64::MAX),
            (FieldType::Enum, I32(-1), u64::MAX),
            (FieldType::Int64, I64(i64::MIN), 1 << 63),
            (FieldType::UInt32, I32(-1), u64::from(u32::MAX)),
            (FieldType::UInt64, U64(u64::MAX), u64::MAX),
            (FieldType::SInt32, I32(i32::MIN), u64::from(u32::MAX)),
            (FieldType::SInt64, I64(i64::MIN), u64::MAX),
        ];
        for (ty, wide, value) in cases {
            let f = MiniField {
                number: 7,
                repeated: true,
                packed: true,
                ..field(ty)
            };
            let mut payload = vec![0];
            encode_varint(&mut payload, value);
            payload.push(0);
            for (capacity, used) in [(0, 0), (8, 6), (8, 7), (8, 8), (16, 8), (64, 15)] {
                let prefix = || {
                    let mut bytes = Vec::with_capacity(capacity);
                    bytes.resize(used, 42);
                    bytes
                };
                let mut expected = prefix();
                reserve_packed(&mut expected, f.number, payload.len() as u64);
                encode_len_field(&mut expected, f.number, &payload);
                let mut actual = prefix();
                encode_packed(&f, &[I32(0), wide, I32(0)], &mut actual);
                assert_eq!(actual, expected, "{ty:?}");
                assert_eq!(
                    actual.capacity(),
                    expected.capacity(),
                    "{ty:?} {used}/{capacity}"
                );
            }
        }
    }

    #[test]
    fn packed_fields_preserve_wire_bits_at_length_boundaries() {
        let cases: &[(FieldType, FieldKind, &[u8])] = &[
            (
                FieldType::Fixed32,
                FieldKind::U32(0x1234_5678),
                &[0x78, 0x56, 0x34, 0x12],
            ),
            (
                FieldType::SFixed32,
                FieldKind::I32(i32::MIN),
                &[0, 0, 0, 0x80],
            ),
            (
                FieldType::Float,
                FieldKind::F32(f32::from_bits(0x7fa1_2345)),
                &[0x45, 0x23, 0xa1, 0x7f],
            ),
            (
                FieldType::Fixed64,
                FieldKind::U64(0x0102_0304_0506_0708),
                &[8, 7, 6, 5, 4, 3, 2, 1],
            ),
            (FieldType::SFixed64, FieldKind::I64(-1), &[0xff; 8]),
            (
                FieldType::Double,
                FieldKind::F64(-0.0),
                &[0, 0, 0, 0, 0, 0, 0, 0x80],
            ),
            (FieldType::Bool, FieldKind::Bool(false), &[0]),
            (FieldType::Bool, FieldKind::Bool(true), &[1]),
            (FieldType::SInt32, FieldKind::I32(-1), &[1]),
            (FieldType::SInt64, FieldKind::I64(-65), &[129, 1]),
            (FieldType::Int32, FieldKind::I32(128), &[128, 1]),
            (FieldType::Int64, FieldKind::I64(129), &[129, 1]),
            (FieldType::UInt32, FieldKind::U32(1), &[1]),
            (FieldType::UInt64, FieldKind::U64(255), &[255, 1]),
            (FieldType::Enum, FieldKind::I32(0), &[0]),
        ];
        for &(ty, value, bytes) in cases {
            let f = MiniField {
                repeated: true,
                packed: true,
                ..field(ty)
            };
            for n in [0, 1, 127 / bytes.len(), 128 / bytes.len()] {
                let array = crate::runtime::RawArrayInner {
                    items: vec![value; n].into(),
                    strs: Default::default(),
                    owner: Default::default(),
                };
                let slot = FieldKind::Repeated(&array);
                let mut expected = vec![8, 1];
                if n != 0 {
                    encode_len_field(&mut expected, f.number, &bytes.repeat(n));
                }
                let mut actual = vec![8, 1];
                encode_slot(&f, slot, &mut actual);
                assert_eq!(actual, expected, "{ty:?} {n}");
                assert_eq!(
                    slot_len(&f, slot, ROOT_BUDGET).unwrap(),
                    (expected.len() - 2) as u64
                );
            }
        }
    }

    #[test]
    fn scalar_and_packed_lengths_cover_varint_boundaries_and_bit_patterns() {
        let arena = Arena::new();
        let types = [
            FieldType::Double,
            FieldType::Float,
            FieldType::Int32,
            FieldType::Int64,
            FieldType::UInt32,
            FieldType::UInt64,
            FieldType::SInt32,
            FieldType::SInt64,
            FieldType::Fixed32,
            FieldType::Fixed64,
            FieldType::SFixed32,
            FieldType::SFixed64,
            FieldType::Bool,
            FieldType::Enum,
        ];
        let values = [
            FieldKind::I32(-1),
            FieldKind::I32(i32::MIN),
            FieldKind::I64(i64::MIN),
            FieldKind::U64(u64::MAX),
            FieldKind::U32(127),
            FieldKind::U32(128),
            FieldKind::F32(f32::NAN),
            FieldKind::F64(f64::NEG_INFINITY),
            FieldKind::Bool(true),
        ];
        let array = arena.alloc_array();
        // SAFETY: the arena owns this live array and no other borrow exists.
        unsafe { (*array).items.borrow_mut().extend(values) };
        for ty in types {
            for value in values {
                check(field(ty), value);
            }
            for packed in [false, true] {
                check(
                    MiniField {
                        repeated: true,
                        packed,
                        ..field(ty)
                    },
                    FieldKind::Repeated(array),
                );
            }
        }
    }

    #[test]
    fn nested_group_map_bytes_and_unknown_lengths_match_wire_output() {
        let arena = Arena::new();
        let table = MiniTable {
            fields: vec![field(FieldType::Int32)],
            is_map: false,
            enforce_utf8: true,
        };
        let child = arena.alloc_msg(MiniTablePtr(&table));
        // SAFETY: the child and its table live for this entire test.
        unsafe {
            let data = &mut *child;
            data.slots[0] = FieldKind::I32(-1);
            data.unknown
                .fields
                .push(crate::wire::UnknownField::LengthDelimited {
                    number: 20,
                    value: vec![1; 128],
                });
        }
        for ty in [FieldType::Group, FieldType::Message] {
            check(field(ty), FieldKind::Msg(child));
        }
        let bytes = arena.alloc_bytes(vec![1; 128]);
        check(field(FieldType::Bytes), FieldKind::Bytes(bytes));
        let map = arena.alloc_map();
        // SAFETY: both map values refer to live arena-owned storage.
        unsafe {
            (*map).entries.borrow_mut().extend([
                (vec![0xff; 8], FieldKind::Msg(child)),
                (vec![], FieldKind::Msg(child)),
            ])
        };
        for ty in [
            FieldType::String,
            FieldType::Bool,
            FieldType::SInt32,
            FieldType::SInt64,
            FieldType::Int32,
            FieldType::UInt32,
            FieldType::Int64,
            FieldType::UInt64,
            FieldType::Fixed32,
            FieldType::Fixed64,
        ] {
            let entry = MiniTable {
                fields: vec![
                    MiniField {
                        number: 1,
                        ..field(ty)
                    },
                    MiniField {
                        number: 2,
                        ..field(FieldType::Message)
                    },
                ],
                is_map: true,
                enforce_utf8: true,
            };
            check(
                MiniField {
                    is_map: true,
                    sub: MiniTablePtr(&entry),
                    ..field(FieldType::Message)
                },
                FieldKind::Map(map),
            );
        }
        let mut encoded = Vec::new();
        encode_msg(child, &mut encoded, ROOT_BUDGET).unwrap();
        assert_eq!(
            message_len(child, ROOT_BUDGET).unwrap(),
            encoded.len() as u64
        );
    }
}
