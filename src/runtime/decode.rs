#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::error::ParseError;
use crate::internal::{Private, SealedInternal};
use crate::message::{ClearAndParse, MergeFrom, Serialize};
use crate::proxied::{AsView, View};
use crate::wire::{
    UnknownField, WIRE_EGROUP, WIRE_I32, WIRE_I64, WIRE_LEN, WIRE_SGROUP, WIRE_VARINT,
    capture_unknown_with_depth, decode_tag, decode_varint, decode_zigzag32, decode_zigzag64,
    read_fixed32, read_fixed64, read_len_bytes, skip_field_with_number_and_depth,
};
use std::collections::HashSet;
use std::marker::PhantomData;

use super::arena::EMPTY_BYTES;
#[cfg(test)]
use super::arena::MIN_BYTE_RUN;
use super::{
    Arena, AssociatedMiniTable, FieldKind, FieldType, MessagePtr, MiniField, MiniTablePtr, MsgData,
    RawMap, UpbGetArena, UpbGetMessagePtr, UpbGetMessagePtrMut,
};

mod packed;
mod required;
mod strings;

use packed::{append_fixed, append_packed_varints, reserve_packed};
use required::{check_initialized, check_map_child};
use strings::{PendingRuns, decode_repeated_strings, finish_bytes};

fn descend(depth: u32) -> Result<u32, ParseError> {
    if depth >= crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    Ok(depth + 1)
}

#[inline(always)]
fn field_wire_type(ty: FieldType) -> u32 {
    match ty {
        FieldType::Double | FieldType::Fixed64 | FieldType::SFixed64 => WIRE_I64,
        FieldType::Float | FieldType::Fixed32 | FieldType::SFixed32 => WIRE_I32,
        FieldType::String | FieldType::Bytes | FieldType::Message => WIRE_LEN,
        FieldType::Group => WIRE_SGROUP,
        _ => WIRE_VARINT,
    }
}

fn parse_into(
    data: *mut MsgData,
    buf: &[u8],
    arena: &Arena,
    enforce_required: bool,
    depth: u32,
) -> Result<(), ParseError> {
    if buf.is_empty() && depth == 0 {
        // SAFETY: the caller owns the retained message and its linked tables.
        return if enforce_required {
            check_initialized(unsafe { &*data }, depth)
        } else {
            Ok(())
        };
    }
    let mut context = DecodeContext {
        enforce_required,
        arena,
        maps: Vec::new(),
        missing_map_required: false,
    };
    let result = decode_into(data, buf, &mut context, depth);
    // Normalize partial successful entries even when a later wire field fails.
    // A subsequent merge must see the same logical map as this parse produced.
    if !context.maps.is_empty() {
        context.finish_maps();
    }
    result?;
    if context.missing_map_required {
        return Err(ParseError::new("required"));
    }
    if enforce_required {
        // SAFETY: the caller owns this arena-backed tree for the entire parse;
        // decoding has finished before the immutable validation walk starts.
        check_initialized(unsafe { &*data }, depth)?;
    }
    Ok(())
}

struct DecodeContext<'a> {
    enforce_required: bool,
    arena: &'a Arena,
    maps: Vec<RawMap>,
    missing_map_required: bool,
}

impl DecodeContext<'_> {
    // upb remembers a direct required-field failure after each value fragment,
    // even if a later fragment completes it or another entry replaces it.
    fn note_map_value(&mut self, table: MiniTablePtr, slots: &[FieldKind]) {
        if self.enforce_required && !self.missing_map_required {
            // SAFETY: the map value's linked table outlives the parse.
            if let Some(table) = unsafe { table.0.as_ref() } {
                self.missing_map_required = table.fields.iter().enumerate().any(|(i, field)| {
                    field.required && !slots.get(i).is_some_and(FieldKind::is_present)
                });
            }
        }
    }

    #[inline(never)]
    fn finish_maps(&mut self) {
        self.maps.sort_unstable();
        self.maps.dedup();
        for &map in &self.maps {
            // SAFETY: every recorded map belongs to the arena, which remains
            // live through this parse. No decoding or entry mutation overlaps.
            let mut entries = unsafe { (*map).entries.borrow_mut() };
            if entries.len() <= 8 {
                // Keep the last occurrence of each key in wire order. For
                // tiny maps at most 28 comparisons avoid two allocations.
                for i in (0..entries.len().saturating_sub(1)).rev() {
                    if entries[i + 1..].iter().any(|(key, _)| key == &entries[i].0) {
                        let (_, value) = entries.remove(i);
                        super::kernel_map_release_value(map, value);
                    }
                }
                continue;
            }
            // Borrow keys until the scan finishes, then compact in place. This
            // avoids key clones and per-entry linear searches. Default hashing
            // protects the expected linear pass from attacker-chosen keys.
            let mut seen = HashSet::with_capacity(entries.len());
            let mut keep = vec![false; entries.len()];
            for ((key, _), retain) in entries.iter().rev().zip(keep.iter_mut().rev()) {
                *retain = seen.insert(key.as_slice());
            }
            drop(seen);
            let mut keep = keep.into_iter();
            entries.retain(|(_, value)| {
                let retain = keep.next().unwrap_or(false);
                if !retain {
                    // Only the independent string-owner list is borrowed here;
                    // releasing a value does not borrow or mutate entries.
                    super::kernel_map_release_value(map, *value);
                }
                retain
            });
        }
    }
}

#[inline]
fn decode_into(
    data: *mut MsgData,
    buf: &[u8],
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    decode_frame(data, buf, &mut 0, None, context, depth)
}

fn decode_frame(
    data: *mut MsgData,
    buf: &[u8],
    pos: &mut usize,
    end_group: Option<u32>,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    // SAFETY: the decoder owns this arena-backed message and its linked table
    // throughout decoding. A null table still requires valid group framing.
    let table = unsafe { (*data).mt.0.as_ref() };
    if table.is_none() && end_group.is_none() {
        return Ok(());
    }
    if depth > crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    let mut dense_prefix = 0;
    let ptr = MessagePtr {
        raw: data,
        _phantom: PhantomData,
    };
    let mut pending = PendingRuns::default();
    let result = (|| {
        while *pos < buf.len() || end_group.is_some() {
            let (num, wire) = decode_tag(buf, pos)?;
            if wire == WIRE_EGROUP && end_group.is_some() {
                return if Some(num) == end_group {
                    Ok(())
                } else {
                    Err(ParseError::new("mismatched end-group"))
                };
            }
            if wire == WIRE_LEN && !pending.is_empty() && pending.resume(num, buf, pos)? {
                continue;
            }
            let Some(table) = table else {
                skip_field_with_number_and_depth(buf, pos, num, wire, depth)?;
                continue;
            };
            if let Some((idx, ty, implicit)) = table.scalar_slot(num, wire) {
                let value = decode_scalar(ty, buf, pos)?;
                ptr.set_scalar(idx, implicit, value);
                continue;
            }
            let resolved = table.field_for_decode(num, &mut dense_prefix);
            let Some((idx, f)) = resolved else {
                capture_unknown_into(data, Some(table), buf, pos, num, wire, depth)?;
                continue;
            };
            if !f.repeated
                && !f.is_map
                && matches!(wire, WIRE_VARINT | WIRE_I32 | WIRE_I64)
                && field_wire_type(f.ty) == wire
            {
                let value = if f.ty == FieldType::Enum && f.closed_enum.is_some() {
                    let Some(v) = decode_enum(f, buf, pos, ptr)? else {
                        continue;
                    };
                    v
                } else {
                    decode_scalar(f.ty, buf, pos)?
                };
                ptr.set_decoded_slot(idx, f, value);
            } else if wire == WIRE_LEN
                && !f.is_map
                && matches!(f.ty, FieldType::Bytes | FieldType::String)
            {
                let verify = table.verifies_utf8(f);
                if f.repeated {
                    decode_repeated_strings(
                        ptr,
                        (idx, f),
                        verify,
                        buf,
                        pos,
                        context.arena,
                        &mut pending,
                    )?;
                } else {
                    let payload = read_string_bytes(buf, pos, verify)?;
                    ptr.set_decoded_slot(idx, f, ptr.store_string(idx as u32, payload.into()));
                }
            } else {
                decode_field(data, idx, f, buf, pos, wire, context, depth)?;
            }
        }
        Ok(())
    })();
    // Commit valid prefixes, including from a partially successful merge.
    if let Some(table) = table.filter(|_| !pending.is_empty()) {
        finish_bytes(ptr, table, context.arena, pending, buf);
    }
    result
}

// Only an absent field can be an extension. Pass None for an incompatible
// wire type on a declared field, even if its number was registered.
fn capture_unknown_into(
    data: *mut MsgData,
    extendee: Option<&super::MiniTable>,
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    wire: u32,
    depth: u32,
) -> Result<(), ParseError> {
    let field = match (wire, extendee) {
        #[cfg(feature = "rust-out-extensions")]
        (WIRE_LEN, Some(table)) => {
            let verify = super::extension::verifies_utf8(table, number);
            UnknownField::LengthDelimited {
                number,
                value: read_string_bytes(buf, pos, verify)?.to_vec(),
            }
        }
        _ => capture_unknown_with_depth(buf, pos, number, wire, depth)?,
    };
    // SAFETY: parsing has exclusive access to this live message. Store the
    // owned field only after its complete wire frame has been validated.
    unsafe { (*data).unknown.fields.push(field) };
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "private MiniTable field decoder carries its wire frame, arena and enclosing recursion depth"
)]
#[inline(never)]
fn decode_field(
    data: *mut MsgData,
    idx: usize,
    f: &MiniField,
    buf: &[u8],
    pos: &mut usize,
    wire: u32,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    let ptr = MessagePtr::<()> {
        raw: data,
        _phantom: PhantomData,
    };
    let expected_wire = field_wire_type(f.ty);
    let packable = expected_wire != WIRE_LEN && expected_wire != WIRE_SGROUP;
    // An incompatible known-field tag is unknown wire data. Preserve it before
    // creating a collection or changing a oneof's active case/presence.
    if wire != expected_wire && !(f.repeated && packable && wire == WIRE_LEN) {
        capture_unknown_into(data, None, buf, pos, f.number, wire, depth)?;
        return Ok(());
    }
    if f.is_map {
        if wire != WIRE_LEN {
            skip_field_with_number_and_depth(buf, pos, f.number, wire, depth)?;
            return Ok(());
        }
        let payload = read_len_bytes(buf, pos)?;
        let entry_depth = descend(depth)?;
        if let Some((k, v)) = decode_map_entry(f.sub, payload, context, entry_depth)? {
            let map = unsafe { ptr.get_or_create_mutable_map_at_index(idx as u32, context.arena) }
                .ok_or_else(|| ParseError::new("map alloc"))?;
            // Map entries replace earlier values for this key; message values
            // merge only inside one entry, never across separate entries. Batch
            // duplicate removal at the root keeps insertion constant time.
            unsafe { (*map).entries.borrow_mut().push((k, v)) };
            if context.maps.last().copied() != Some(map) {
                context.maps.push(map);
            }
        } else {
            // An unknown field (including an unrecognized closed enum) in a
            // map entry belongs to the parent unknown fields. It
            // must not overwrite a valid entry for the same key.
            ptr.data_mut()
                .unknown
                .fields
                .push(UnknownField::LengthDelimited {
                    number: f.number,
                    value: payload.to_vec(),
                });
        }
        return Ok(());
    }
    if f.repeated && !f.is_map {
        // The decoder already resolved the field's presence rules. Reuse
        // them when installing the first array, as for decoded scalars.
        let existing = unsafe { ptr.get_array_at_index(idx as u32) };
        let arr = existing.unwrap_or_else(|| {
            let arr = context.arena.alloc_array();
            ptr.set_decoded_slot(idx, f, FieldKind::Repeated(arr));
            arr
        });
        // Protobuf readers accept both forms regardless of the packed option.
        if packable && wire == WIRE_LEN {
            let payload = read_len_bytes(buf, pos)?;
            // The arena owns this array for the entire parse. Packed items
            // cannot recurse or access the array through another field.
            let mut items = unsafe { (*arr).items.borrow_mut() };
            match f.ty {
                FieldType::Fixed32 | FieldType::SFixed32 => {
                    return append_fixed(&mut items, payload, |b| {
                        FieldKind::U32(u32::from_le_bytes(b))
                    });
                }
                FieldType::Fixed64 | FieldType::SFixed64 => {
                    return append_fixed(&mut items, payload, |b| {
                        FieldKind::U64(u64::from_le_bytes(b))
                    });
                }
                FieldType::Float => {
                    return append_fixed(&mut items, payload, |b| {
                        FieldKind::F32(f32::from_le_bytes(b))
                    });
                }
                FieldType::Double => {
                    return append_fixed(&mut items, payload, |b| {
                        FieldKind::F64(f64::from_le_bytes(b))
                    });
                }
                FieldType::Bool if payload.len() > 1 && payload.is_ascii() => {
                    // Every byte terminates its own varint. Other valid bool
                    // encodings still go through the full varint reader below.
                    reserve_packed(&mut items, payload.len());
                    items.extend(payload.iter().map(|&v| FieldKind::Bool(v != 0)));
                    return Ok(());
                }
                FieldType::Enum => {
                    let mut p = 0;
                    while p < payload.len() {
                        if let Some(v) = decode_enum(f, payload, &mut p, ptr)? {
                            items.push(v);
                        }
                    }
                    return Ok(());
                }
                ty => return append_packed_varints(ty, &mut items, payload),
            }
        }
        let v = if f.ty == FieldType::Enum {
            if wire != WIRE_VARINT {
                skip_field_with_number_and_depth(buf, pos, f.number, wire, depth)?;
                return Ok(());
            }
            let Some(v) = decode_enum(f, buf, pos, ptr)? else {
                return Ok(());
            };
            v
        } else {
            decode_one(f, buf, pos, wire, context, depth, false)?
        };
        // SAFETY: the arena owns this array through the parse. Any
        // recursive work is complete before borrowing its slots.
        unsafe { (*arr).items.borrow_mut().push(v) };
        return Ok(());
    }
    if f.ty == FieldType::Message && !f.repeated {
        let payload = read_len_bytes(buf, pos)?;
        let child_depth = descend(depth)?;
        let child = match ptr.slot(idx as u32) {
            FieldKind::Msg(child) if !child.is_null() => child,
            _ => context.arena.alloc_msg(f.sub),
        };
        decode_into(child, payload, context, child_depth)?;
        ptr.set_decoded_slot(idx, f, FieldKind::Msg(child));
        return Ok(());
    }
    if f.ty == FieldType::Group && !f.repeated {
        let child_depth = descend(depth)?;
        let child = match ptr.slot(idx as u32) {
            FieldKind::Msg(child) if !child.is_null() => child,
            _ => context.arena.alloc_msg(f.sub),
        };
        decode_frame(child, buf, pos, Some(f.number), context, child_depth)?;
        ptr.set_decoded_slot(idx, f, FieldKind::Msg(child));
        return Ok(());
    }
    Err(ParseError::new("invalid field"))
}

fn decode_enum(
    field: &MiniField,
    buf: &[u8],
    pos: &mut usize,
    message: MessagePtr<()>,
) -> Result<Option<FieldKind>, ParseError> {
    let number = decode_varint(buf, pos)?;
    if field.accepts_enum(number as i32) {
        Ok(Some(FieldKind::I32(number as i32)))
    } else {
        // Preserve the original varint, not a truncated/reinterpreted enum.
        message
            .data_mut()
            .unknown
            .fields
            .push(UnknownField::Varint {
                number: field.number,
                value: number,
            });
        Ok(None)
    }
}

fn decode_map_entry(
    sub: MiniTablePtr,
    buf: &[u8],
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<Option<(Vec<u8>, FieldKind)>, ParseError> {
    if depth > crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    let table = unsafe { sub.0.as_ref() };
    let mut key = Vec::new();
    let key_field = table.and_then(|t| t.fields.iter().find(|f| f.number == 1));
    let value_field = table.and_then(|t| t.fields.iter().find(|f| f.number == 2));
    let mut val = FieldKind::Empty;
    let mut entry_unknown = false;
    let mut pos = 0usize;
    while pos < buf.len() {
        let (num, wire) = decode_tag(buf, &mut pos)?;
        let field = match num {
            1 => key_field,
            2 => value_field,
            _ => None,
        };
        if let Some(field) = field {
            if wire != field_wire_type(field.ty) {
                entry_unknown |= value_field.is_some();
                skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                continue;
            }
        }
        match num {
            1 => match field.map(|f| f.ty) {
                Some(FieldType::String) | Some(FieldType::Bytes) | None => {
                    if wire == WIRE_LEN {
                        let verify =
                            field.is_some_and(|f| table.is_some_and(|t| t.verifies_utf8(f)));
                        key = read_string_bytes(buf, &mut pos, verify)?.to_vec();
                    } else {
                        skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                    }
                }
                Some(FieldType::Bool) => {
                    if wire == WIRE_VARINT {
                        key = vec![if decode_varint(buf, &mut pos)? != 0 {
                            1
                        } else {
                            0
                        }];
                    } else {
                        skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                    }
                }
                Some(FieldType::Fixed32 | FieldType::SFixed32) => {
                    key = read_fixed32(buf, &mut pos)?.to_le_bytes().to_vec();
                }
                Some(FieldType::Fixed64 | FieldType::SFixed64) => {
                    key = read_fixed64(buf, &mut pos)?.to_le_bytes().to_vec();
                }
                Some(FieldType::SInt32) => {
                    let v = decode_zigzag32(decode_varint(buf, &mut pos)?);
                    key = v.to_le_bytes().to_vec();
                }
                Some(FieldType::SInt64) => {
                    let v = decode_zigzag64(decode_varint(buf, &mut pos)?);
                    key = v.to_le_bytes().to_vec();
                }
                Some(FieldType::Int64 | FieldType::UInt64) => {
                    key = decode_varint(buf, &mut pos)?.to_le_bytes().to_vec();
                }
                Some(_) => {
                    if wire == WIRE_VARINT {
                        key = (decode_varint(buf, &mut pos)? as i32)
                            .to_le_bytes()
                            .to_vec();
                    } else {
                        skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                    }
                }
            },
            2 => {
                if let Some(f) = field {
                    if f.ty == FieldType::Message {
                        let payload = read_len_bytes(buf, &mut pos)?;
                        let child_depth = descend(depth)?;
                        let child = match val {
                            FieldKind::Msg(child) if !child.is_null() => child,
                            _ => context.arena.alloc_msg(f.sub),
                        };
                        decode_into(child, payload, context, child_depth)?;
                        // SAFETY: child is live in this parse's arena.
                        context.note_map_value(f.sub, unsafe { &(*child).slots });
                        val = FieldKind::Msg(child);
                        continue;
                    }
                    val = decode_one(
                        f,
                        buf,
                        &mut pos,
                        wire,
                        context,
                        depth,
                        table.is_some_and(|t| t.verifies_utf8(f)),
                    )?;
                    if let FieldKind::I32(number) = val {
                        entry_unknown |= !f.accepts_enum(number);
                    }
                } else if wire == WIRE_VARINT {
                    val = FieldKind::I32(decode_varint(buf, &mut pos)? as i32);
                } else {
                    skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
                }
            }
            _ => {
                entry_unknown |= value_field.is_some();
                skip_field_with_number_and_depth(buf, &mut pos, num, wire, depth)?;
            }
        }
    }
    if let Some(field) =
        value_field.filter(|f| matches!(f.ty, FieldType::Message | FieldType::Group))
    {
        if matches!(val, FieldKind::Empty) {
            // An omitted value has no presence bits and consumes no wire level.
            context.note_map_value(field.sub, &[]);
        }
        if entry_unknown && context.enforce_required && !context.missing_map_required {
            // The retained-tree walk cannot see nested children of a discarded entry.
            context.missing_map_required = check_map_child(val, field, depth).is_err();
        }
    }
    if entry_unknown {
        return Ok(None);
    }
    // Materialize absent values only for retained entries; supplied strings
    // and explicit submessages already own their arena storage.
    if let (FieldKind::Empty, Some(field)) = (val, value_field) {
        val = match field.ty {
            FieldType::Int32 | FieldType::SInt32 | FieldType::Enum => FieldKind::I32(0),
            FieldType::Int64 | FieldType::SInt64 => FieldKind::I64(0),
            FieldType::UInt32 | FieldType::Fixed32 | FieldType::SFixed32 => FieldKind::U32(0),
            FieldType::UInt64 | FieldType::Fixed64 | FieldType::SFixed64 => FieldKind::U64(0),
            FieldType::Float => FieldKind::F32(0.0),
            FieldType::Double => FieldKind::F64(0.0),
            FieldType::Bool => FieldKind::Bool(false),
            FieldType::String | FieldType::Bytes => FieldKind::Bytes(&EMPTY_BYTES),
            FieldType::Message | FieldType::Group => {
                FieldKind::Msg(context.arena.alloc_msg(field.sub))
            }
        };
    }
    if key.is_empty() {
        let key_type = key_field.map(|f| f.ty);
        // An omitted key equals an explicitly encoded default key. Use the same
        // canonical bytes as the map accessors and the key decoder below.
        key = match key_type {
            Some(FieldType::Bool) => vec![0],
            Some(
                FieldType::Int64
                | FieldType::UInt64
                | FieldType::SInt64
                | FieldType::Fixed64
                | FieldType::SFixed64,
            ) => 0u64.to_le_bytes().to_vec(),
            Some(
                FieldType::Int32
                | FieldType::UInt32
                | FieldType::SInt32
                | FieldType::Fixed32
                | FieldType::SFixed32,
            ) => 0u32.to_le_bytes().to_vec(),
            _ => Vec::new(),
        };
    }
    Ok(Some((key, val)))
}

#[inline(never)]
fn read_long_string<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8], ParseError> {
    if let [lo @ 128..=255, hi @ 0..=127, ref rest @ ..] = buf[*pos..] {
        let n = usize::from(lo & 127) | (usize::from(hi) << 7);
        if let Some(bytes) = rest.get(..n) {
            *pos += 2 + n;
            return Ok(bytes);
        }
    }
    read_len_bytes(buf, pos)
}

#[inline]
fn read_string_bytes<'a>(
    buf: &'a [u8],
    pos: &mut usize,
    verify: bool,
) -> Result<&'a [u8], ParseError> {
    // Advance only after checking the entire field. On any miss, the
    // general reader starts at the original position and handles errors.
    let payload = match buf[*pos..] {
        [len @ 0..=127, ref rest @ ..] if usize::from(len) <= rest.len() => {
            let n = usize::from(len);
            *pos += n + 1;
            &rest[..n]
        }
        _ => read_long_string(buf, pos)?,
    };
    if verify && std::str::from_utf8(payload).is_err() {
        return Err(ParseError::new("utf8"));
    }
    Ok(payload)
}

#[inline(always)]
fn decode_scalar(ty: FieldType, buf: &[u8], pos: &mut usize) -> Result<FieldKind, ParseError> {
    match ty {
        FieldType::Int32 | FieldType::Enum => Ok(FieldKind::I32(decode_varint(buf, pos)? as i32)),
        FieldType::Int64 => Ok(FieldKind::I64(decode_varint(buf, pos)? as i64)),
        FieldType::UInt32 => Ok(FieldKind::U32(decode_varint(buf, pos)? as u32)),
        FieldType::UInt64 => Ok(FieldKind::U64(decode_varint(buf, pos)?)),
        FieldType::SInt32 => Ok(FieldKind::I32(decode_zigzag32(decode_varint(buf, pos)?))),
        FieldType::SInt64 => Ok(FieldKind::I64(decode_zigzag64(decode_varint(buf, pos)?))),
        FieldType::Bool => Ok(FieldKind::Bool(decode_varint(buf, pos)? != 0)),
        FieldType::Fixed32 | FieldType::SFixed32 => Ok(FieldKind::U32(read_fixed32(buf, pos)?)),
        FieldType::Fixed64 | FieldType::SFixed64 => Ok(FieldKind::U64(read_fixed64(buf, pos)?)),
        FieldType::Float => Ok(FieldKind::F32(f32::from_bits(read_fixed32(buf, pos)?))),
        FieldType::Double => Ok(FieldKind::F64(f64::from_bits(read_fixed64(buf, pos)?))),
        _ => Err(ParseError::new("invalid scalar type")),
    }
}

fn decode_one(
    f: &MiniField,
    buf: &[u8],
    pos: &mut usize,
    wire: u32,
    context: &mut DecodeContext<'_>,
    depth: u32,
    verify_utf8: bool,
) -> Result<FieldKind, ParseError> {
    match f.ty {
        FieldType::Int32 | FieldType::Enum if wire != WIRE_VARINT => {
            skip_field_with_number_and_depth(buf, pos, f.number, wire, depth)?;
            Ok(FieldKind::Empty)
        }
        FieldType::String | FieldType::Bytes => {
            let p = read_string_bytes(buf, pos, verify_utf8)?;
            Ok(FieldKind::Bytes(context.arena.alloc_bytes(p.to_vec())))
        }
        FieldType::Message => {
            if wire != WIRE_LEN {
                skip_field_with_number_and_depth(buf, pos, f.number, wire, depth)?;
                return Ok(FieldKind::Empty);
            }
            let payload = read_len_bytes(buf, pos)?;
            let child_depth = descend(depth)?;
            let child = context.arena.alloc_msg(f.sub);
            decode_into(child, payload, context, child_depth)?;
            Ok(FieldKind::Msg(child))
        }
        FieldType::Group => {
            if wire != WIRE_SGROUP {
                skip_field_with_number_and_depth(buf, pos, f.number, wire, depth)?;
                return Ok(FieldKind::Empty);
            }
            let child_depth = descend(depth)?;
            let child = context.arena.alloc_msg(f.sub);
            decode_frame(child, buf, pos, Some(f.number), context, child_depth)?;
            Ok(FieldKind::Msg(child))
        }
        ty => decode_scalar(ty, buf, pos),
    }
}

impl<T> ClearAndParse for T
where
    Self: SealedInternal + UpbGetMessagePtrMut + UpbGetArena,
{
    fn clear_and_parse(&mut self, data: &[u8]) -> Result<(), ParseError> {
        UpbGetMessagePtrMut::reset_for_parse(self, Private);
        self.merge_from_bytes(data)
    }
    fn clear_and_parse_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        UpbGetMessagePtrMut::reset_for_parse(self, Private);
        self.merge_from_bytes_dont_enforce_required(data)
    }
    fn merge_from_bytes(&mut self, data: &[u8]) -> Result<(), ParseError> {
        parse_into(
            self.get_ptr_mut(Private).raw,
            data,
            self.get_arena(Private),
            true,
            0,
        )
    }
    fn merge_from_bytes_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        parse_into(
            self.get_ptr_mut(Private).raw,
            data,
            self.get_arena(Private),
            false,
            0,
        )
    }
}

impl<T> MergeFrom for T
where
    Self: SealedInternal + AsView + UpbGetArena + UpbGetMessagePtr,
    Self::Proxied: AssociatedMiniTable,
    for<'a> View<'a, Self::Proxied>: UpbGetMessagePtr,
{
    fn merge_from(&mut self, src: impl AsView<Proxied = Self::Proxied>) {
        let bytes =
            Serialize::serialize(&src.as_view()).expect("MergeFrom source could not be encoded");
        parse_into(
            self.get_ptr(Private).raw,
            &bytes,
            self.get_arena(Private),
            false,
            0,
        )
        .expect("MergeFrom source could not be decoded");
    }
}

#[cfg(test)]
mod tests;
