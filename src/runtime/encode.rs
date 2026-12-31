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

use super::layout::{Deferred, Edit};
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
pub(super) const ROOT_BUDGET: u32 = crate::RECURSION_LIMIT - 1;
fn child_budget(remaining: u32) -> Result<u32, SerializeError> {
    remaining
        .checked_sub(1)
        .ok_or_else(|| SerializeError::new("maximum encoding depth exceeded"))
}

pub(super) fn message_len(data: *const MsgData, remaining: u32) -> Result<u64, SerializeError> {
    // SAFETY: serialization's caller owns the live message and linked tables.
    let data = unsafe { &*data };
    if let Some(frame) = data.deferred().filter(|frame| frame.fits(remaining)) {
        let mut length = 0;
        frame.parts(
            &mut length,
            |length, bytes| *length += bytes.len() as u64,
            |length, field, edit| {
                *length += match edit {
                    Edit::Slot(value) => slot_len(field, *value, remaining)?,
                    Edit::Long(bytes) => delimited_len(field.number, bytes.len() as u64),
                };
                Ok(())
            },
        )?;
        return Ok(length);
    }
    let data = data.resolved();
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
    // SAFETY: serialization reads a message that nobody edits.
    let items = unsafe { array.items.shared() };
    if field.packed {
        let payload = match fixed_packing(field.ty) {
            Some(width) => width as u64 * items.len() as u64,
            None => packed_varint_len(field.ty, items),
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
    let entries = map.entries.read();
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

// A pending outer length occupies at least a tag and a byte. Count
// possible ancestors conservatively and cap any speculative reservation.
fn possible_parents(written: usize) -> usize {
    (written / 2).min(ROOT_BUDGET as usize)
}

fn encode_bytes(out: &mut Vec<u8>, number: u32, payload: &[u8]) {
    if payload.len() >= 8 && payload.len() > out.capacity() - out.len() {
        // When a large field fills its parent, leave space for the parent's
        // length to widen too. The estimate only affects capacity.
        let size = delimited_len(number, payload.len() as u64);
        let extra = possible_parents(out.len()) as u64 * (crate::wire::varint_len(size) - 1);
        out.reserve((size + extra) as usize);
    }
    write_bytes(out, number, payload);
}

// Emit a short tag and length together, including the zero placeholder
// for messages and map entries.
#[inline(always)]
fn write_header(out: &mut Vec<u8>, number: u32, len: usize) {
    if number < 16 && len < 128 {
        out.extend_from_slice(&[((number << 3) | crate::wire::WIRE_LEN) as u8, len as u8]);
    } else {
        crate::wire::encode_len_header(out, number, len as u64);
    }
}

#[inline(always)]
fn write_bytes(out: &mut Vec<u8>, number: u32, payload: &[u8]) {
    write_header(out, number, payload.len());
    crate::wire::WireOut::put_slice(out, payload);
}

/// Copy a span of a frame. Most are too short for a call to pay off.
#[inline(always)]
fn put_part(out: &mut Vec<u8>, bytes: &[u8]) {
    const BLOCK: usize = 16;
    let len = out.len();
    if bytes.len() > BLOCK || out.capacity() - len < BLOCK {
        return out.extend_from_slice(bytes);
    }
    let block = super::short::block(bytes).to_le_bytes();
    // SAFETY: the vector has room for a whole block after its contents, and
    // the first bytes of the block are the span.
    unsafe {
        out.as_mut_ptr().add(len).cast::<[u8; BLOCK]>().write(block);
        out.set_len(len + bytes.len());
    }
}

pub(super) fn encode_msg(
    data: *const MsgData,
    out: &mut Vec<u8>,
    remaining: u32,
) -> Result<(), SerializeError> {
    let mut encoder = Encoder::new(out);
    encoder.message(data, remaining)?;
    encoder.finish();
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
        // Match the packed codec's one emission per fixed-width payload.
        crate::copy_counts::note_emit($items.len() * $width);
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

/// Write a tag of up to two bytes and a value of up to eight at once.
#[inline(always)]
fn put_block(out: &mut Vec<u8>, number: u32, wire: u32, value: u64, width: usize) -> bool {
    const BLOCK: usize = size_of::<u128>();
    debug_assert!((1..=8).contains(&width));
    let len = out.len();
    if number >= 2048 || out.capacity() - len < BLOCK {
        return false;
    }
    let tag = number << 3 | wire;
    let (tag, header) = if tag < 128 {
        (tag, 1)
    } else {
        (tag & 127 | 128 | tag >> 7 << 8, 2)
    };
    let block = u128::from(tag) | u128::from(value) << (8 * header);
    crate::copy_counts::note_emit(header + width);
    // SAFETY: the spare capacity holds a whole block, of which the first
    // bytes become part of the vector.
    unsafe {
        let end = out.as_mut_ptr().add(len);
        end.cast::<[u8; BLOCK]>().write(block.to_le_bytes());
        out.set_len(len + header + width);
    }
    true
}

#[inline(never)]
fn encode_scalar_slot(f: &MiniField, slot: &FieldKind, out: &mut Vec<u8>) {
    let value = match f.ty {
        FieldType::SInt32 => crate::wire::encode_zigzag32(slot_i32(*slot)),
        FieldType::SInt64 => crate::wire::encode_zigzag64(slot_i64(*slot)),
        FieldType::Fixed32 | FieldType::SFixed32 | FieldType::Float => {
            let bits = u64::from(slot_u32(*slot));
            if !put_block(out, f.number, WIRE_I32, bits, 4) {
                put_slowly(out, f.number, WIRE_I32, bits);
            }
            return;
        }
        FieldType::Fixed64 | FieldType::SFixed64 | FieldType::Double => {
            let bits = slot_u64(*slot);
            if !put_block(out, f.number, WIRE_I64, bits, 8) {
                put_slowly(out, f.number, WIRE_I64, bits);
            }
            return;
        }
        FieldType::Int32 | FieldType::Enum => slot_i32(*slot) as i64 as u64,
        FieldType::UInt32 => u64::from(slot_u32(*slot)),
        FieldType::Int64 => slot_i64(*slot) as u64,
        FieldType::UInt64 => slot_u64(*slot),
        FieldType::Bool => u64::from(matches!(slot, FieldKind::Bool(true)) || slot_u32(*slot) != 0),
        _ => return,
    };
    if value < 1 << 56 {
        let width = crate::wire::varint_len(value) as usize;
        // All bytes but the last continue.
        let more = 0x0080_8080_8080_8080 & ((1 << (8 * (width - 1))) - 1);
        let groups = crate::wire::varint_groups(value) | more;
        if put_block(out, f.number, WIRE_VARINT, groups, width) {
            return;
        }
    }
    put_slowly(out, f.number, WIRE_VARINT, value);
}

// Out of line, so that the usual case needs no stack frame.
#[inline(never)]
fn put_slowly(out: &mut Vec<u8>, number: u32, wire: u32, value: u64) {
    match wire {
        WIRE_I32 => encode_i32_bits(out, number, value as u32),
        WIRE_I64 => encode_i64_bits(out, number, value),
        _ => {
            encode_tag(out, number, WIRE_VARINT);
            encode_varint(out, value);
        }
    }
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
    let mut encoder = Encoder::new(out);
    encoder
        .slot(f, &slot, ROOT_BUDGET)
        .expect("test slot fits the encoding depth");
    encoder.finish();
}

// The caller supplies the output. Only large children need deferred lengths.
struct Encoder<'a> {
    out: &'a mut Vec<u8>,
    extra: usize,
    pending: Vec<(usize, usize)>,
}

impl<'a> Encoder<'a> {
    fn new(out: &'a mut Vec<u8>) -> Self {
        Self {
            out,
            extra: 0,
            pending: Vec::new(),
        }
    }

    #[inline(always)]
    fn message(&mut self, data: *const MsgData, remaining: u32) -> Result<(), SerializeError> {
        // SAFETY: the caller keeps this message and its linked table alive.
        unsafe {
            let d = &*data;
            if let Some(frame) = d.deferred().filter(|frame| frame.fits(remaining)) {
                self.out.reserve(frame.len_hint());
                return self.frame(frame, remaining);
            }
            let d = d.resolved();
            if d.mt.0.is_null() {
                return Ok(());
            }
            let table = &*d.mt.0;
            if self.out.is_empty() {
                // A parsed message rarely grows by more than an eighth.
                let parsed = d.strs.frame_len();
                self.out.reserve(match parsed {
                    0 => initial_capacity(&d.slots),
                    _ => parsed + parsed / 8 + 32,
                });
            }
            for (field, slot) in table.fields.iter().zip(d.slots.iter()) {
                match slot {
                    FieldKind::Empty => {}
                    FieldKind::Inline(value) => {
                        encode_bytes(self.out, field.number, value.as_slice())
                    }
                    FieldKind::ByteIndex { owner, index } => {
                        let bytes = d
                            .indexed(*owner, *index)
                            .ok_or_else(|| SerializeError::new("missing byte payload"))?;
                        encode_bytes(self.out, field.number, bytes);
                    }
                    // Any other value is a scalar.
                    FieldKind::Bytes(_)
                    | FieldKind::Msg(_)
                    | FieldKind::Repeated(_)
                    | FieldKind::Map(_) => self.slot(field, slot, remaining)?,
                    scalar => encode_scalar_slot(field, scalar, self.out),
                }
            }
            d.unknown.encode(self.out);
        }
        Ok(())
    }

    /// The caller reserves room.
    #[inline(never)]
    fn frame(&mut self, frame: &Deferred, remaining: u32) -> Result<(), SerializeError> {
        frame.parts(
            self,
            |encoder, bytes| put_part(encoder.out, bytes),
            |encoder, field, edit| {
                match edit {
                    Edit::Slot(value) => encoder.slot(field, value, remaining)?,
                    Edit::Long(bytes) => encode_bytes(encoder.out, field.number, bytes),
                }
                Ok(())
            },
        )
    }

    fn slot(
        &mut self,
        f: &MiniField,
        slot: &FieldKind,
        remaining: u32,
    ) -> Result<(), SerializeError> {
        // Pass slots by reference. Copying one that was just written waits
        // for its tag and its value.
        match *slot {
            FieldKind::Empty => {}
            FieldKind::ByteIndex { .. } => return Err(SerializeError::new("missing byte array")),
            FieldKind::Inline(ref value) => encode_bytes(self.out, f.number, value.as_slice()),
            FieldKind::Bytes(p) if !p.is_null() => unsafe {
                encode_bytes(self.out, f.number, &*p);
            },
            FieldKind::Msg(p) if !p.is_null() => {
                let remaining = child_budget(remaining)?;
                if f.ty == FieldType::Group {
                    encode_tag(self.out, f.number, WIRE_SGROUP);
                    self.message(p, remaining)?;
                    encode_tag(self.out, f.number, WIRE_EGROUP);
                } else {
                    self.delimited(f.number, |encoder| encoder.message(p, remaining))?;
                }
            }
            FieldKind::Repeated(p) if !p.is_null() => unsafe {
                if let Some(run) = (*p).items.untouched() {
                    if let Some(wire) = run.canonical(f.number) {
                        // Count the entire copied span, including field headers.
                        crate::wire::WireOut::put_slice(self.out, wire);
                    } else {
                        encode_variable_run(self.out, f.number, run)?;
                    }
                } else if f.packed {
                    encode_packed(f, (*p).items.shared(), self.out);
                } else {
                    let element = MiniField {
                        repeated: false,
                        packed: false,
                        ..*f
                    };
                    for item in (*p).items.shared().iter() {
                        if let FieldKind::ByteIndex { owner, index } = *item {
                            let bytes = (*p).items.indexed(owner, index).ok_or_else(|| {
                                SerializeError::new("invalid repeated byte range")
                            })?;
                            encode_len_field(self.out, f.number, bytes);
                            continue;
                        }
                        if let FieldKind::Inline(bytes) = item {
                            encode_len_field(self.out, f.number, bytes.as_slice());
                            continue;
                        }
                        self.slot(&element, item, remaining)?;
                    }
                }
            },
            FieldKind::Map(p) if !p.is_null() => unsafe {
                let (key_ty, val_f) = map_fields(f);
                let entries = (*p).entries.read();
                // Allow for two tagged 64-bit varints and a short outer
                // header. Cap the hint just as for variable-length runs.
                self.out
                    .reserve(entries.len().saturating_mul(24).min(16 * 1024));
                for (k, v) in entries.iter() {
                    self.delimited(f.number, |encoder| {
                        encode_map_key(key_ty, k, encoder.out);
                        encoder.slot(&val_f, v, remaining)
                    })?;
                }
            },
            _ => encode_scalar_slot(f, slot, self.out),
        }
        Ok(())
    }

    // Most child messages and map entries fit in one byte of length.
    fn delimited(
        &mut self,
        number: u32,
        write: impl FnOnce(&mut Self) -> Result<(), SerializeError>,
    ) -> Result<(), SerializeError> {
        let before = self.extra;
        let index = self.pending.len();
        write_header(self.out, number, 0);
        let prefix = self.out.len() - 1;
        write(self)?;
        let len = self.out.len() - prefix - 1;
        if len < 128 {
            // A deferred child alone would already exceed this size.
            self.out[prefix] = len as u8;
        } else {
            self.widen(index, prefix, len + (self.extra - before));
        }
        Ok(())
    }

    // A deep chain can otherwise shift the same large leaf on every return.
    #[inline(never)]
    fn widen(&mut self, index: usize, prefix: usize, len: usize) {
        let extra = crate::wire::varint_len(len as u64) as usize - 1;
        let depth = possible_parents(prefix + 1);
        if len >= 16_384 && (depth > 1 || self.extra != 0) {
            self.extra += extra;
            // A parent precedes its children on the wire but closes later.
            // Inserting here moves only descendant entries. Each entry
            // can move at most once per enclosing length.
            if self.pending.is_empty() {
                self.pending.reserve(depth);
            }
            self.pending.insert(index, (prefix, len));
        } else {
            Self::expand(self.out, extra, &[(prefix, len)]);
        }
    }

    fn finish(self) {
        if self.extra != 0 {
            Self::expand(self.out, self.extra, &self.pending);
        }
    }

    #[inline(never)]
    fn expand(out: &mut Vec<u8>, mut extra: usize, pending: &[(usize, usize)]) {
        let mut end = out.len();
        if out.capacity() - end < extra {
            out.reserve_exact(extra.max(possible_parents(end)));
        }
        out.resize(end + extra, 0);
        for &(prefix, len) in pending.iter().rev() {
            // Shift each span by the space needed for all preceding lengths,
            // then fill this length directly before its payload.
            let payload = prefix + 1 + extra;
            crate::copy_counts::note_emit(end - prefix - 1);
            out.copy_within(prefix + 1..end, payload);
            extra -= crate::wire::varint_len(len as u64) as usize - 1;
            let mut header = &mut out[prefix + extra..payload];
            encode_varint(&mut header, len as u64);
            end = prefix;
        }
    }
}

#[inline(never)]
fn encode_variable_run(
    out: &mut Vec<u8>,
    number: u32,
    run: &super::ByteRun,
) -> Result<(), SerializeError> {
    // Share a small initial allocation across short lists and adjacent
    // fields. For longer lists, bound the sample and the whole estimate.
    let count = run.len();
    let mut additional = (count.min(8) * 32).saturating_sub(out.len());
    if count > 8 {
        let header = crate::wire::tag_len(number, crate::wire::WIRE_LEN) as usize + 1;
        let width = header + run.get(0).map_or(8, |value| value.len().clamp(8, 16));
        additional = additional.max(count.saturating_mul(width).min(16 * 1024));
    }
    out.reserve(additional);
    // Gathered records already have one validated range per payload.
    // Dispatch on the storage format once for the entire field.
    if let Some((wire, ranges)) = run.ranges() {
        for range in ranges {
            let value = wire
                .get(range.start as usize..range.end as usize)
                .ok_or_else(|| SerializeError::new("invalid byte index"))?;
            write_bytes(out, number, value);
        }
        return Ok(());
    }
    for i in 0..count {
        let value = run
            .get(i)
            .ok_or_else(|| SerializeError::new("invalid byte index"))?;
        write_bytes(out, number, value);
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

#[inline(never)]
fn serialize_message(raw: *const MsgData) -> Result<Vec<u8>, SerializeError> {
    // SAFETY: the caller borrows the message.
    if let Some(frame) = unsafe { &*raw }.deferred() {
        if frame.fits(ROOT_BUDGET) {
            let mut out = Vec::with_capacity(frame.len_hint());
            let mut encoder = Encoder::new(&mut out);
            encoder.frame(frame, ROOT_BUDGET)?;
            encoder.finish();
            return Ok(out);
        }
    }
    let mut out = Vec::new();
    encode_msg(raw, &mut out, ROOT_BUDGET)?;
    Ok(out)
}

impl<T> Serialize for T
where
    Self: SealedInternal + UpbGetMessagePtr,
{
    // Inline the copy of an untouched frame. A `Vec` returned through memory
    // is written in three parts that the caller then moves together.
    #[inline]
    fn serialize(&self) -> Result<Vec<u8>, SerializeError> {
        if let Some(wire) = self.canonical_wire(Private) {
            return Ok(wire.to_vec());
        }
        serialize_message(self.get_ptr(Private).raw)
    }
    fn encode(&self, out: &mut impl crate::wire::WireOut) -> Result<(), SerializeError> {
        if let Some(raw) = self.canonical_wire(Private) {
            out.put_slice(raw);
        } else {
            out.put_slice(&self.serialize()?);
        }
        Ok(())
    }

    fn __message_eq(&self, other: &Self) -> bool {
        super::compare::equal(self, other)
    }

    fn serialized_len(&self) -> usize {
        if let Some(wire) = self.canonical_wire(Private) {
            return wire.len();
        }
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
mod length_tests;
