#![allow(
    clippy::unimplemented,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "null MiniTable/MessagePtr is a rust_out kernel invariant, not a user Result"
)]

use crate::error::ParseError;
use crate::internal::{Private, SealedInternal};
use crate::message::{Clear, ClearAndParse, MergeFrom, Serialize};
use crate::proxied::{AsView, View};
use crate::wire::{
    UnknownField, WIRE_EGROUP, WIRE_I32, WIRE_I64, WIRE_LEN, WIRE_SGROUP, WIRE_VARINT,
    capture_unknown_with_depth, decode_tag, decode_varint, decode_zigzag32, decode_zigzag64,
    read_fixed32, read_fixed64, read_len_bytes, skip_field_with_number_and_depth,
};
use std::collections::HashSet;
use std::marker::PhantomData;

use super::arena::{BYTE_SAMPLE, ByteRun, EMPTY_BYTES, MIN_BYTE_RUN};
use super::{
    Arena, AssociatedMiniTable, FieldKind, FieldType, MessagePtr, MiniField, MiniTablePtr, MsgData,
    RawMap, UpbGetArena, UpbGetMessagePtr, UpbGetMessagePtrMut,
};

fn descend(depth: u32) -> Result<u32, ParseError> {
    if depth >= crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    Ok(depth + 1)
}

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
    let mut context = DecodeContext {
        enforce_required,
        arena,
        maps: Vec::new(),
        missing_map_required: false,
    };
    let result = decode_into(data, buf, &mut context, depth);
    // Normalize partial successful entries even when a later wire field fails.
    // A subsequent merge must see the same logical map as this parse produced.
    context.finish_maps();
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
    fn note_map_value(&mut self, table: MiniTablePtr, presence: &[bool]) {
        if self.enforce_required && !self.missing_map_required {
            // SAFETY: the map value's linked table outlives the parse.
            if let Some(table) = unsafe { table.0.as_ref() } {
                self.missing_map_required =
                    table.fields.iter().enumerate().any(|(i, field)| {
                        field.required && !presence.get(i).copied().unwrap_or(false)
                    });
            }
        }
    }

    fn finish_maps(&mut self) {
        self.maps.sort_unstable();
        self.maps.dedup();
        for &map in &self.maps {
            // SAFETY: every recorded map belongs to the arena, which remains
            // live through this parse. No decoding or entry mutation overlaps.
            let mut entries = unsafe { (*map).entries.borrow_mut() };
            if entries.len() < 2 {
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

fn decode_into(
    data: *mut MsgData,
    buf: &[u8],
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    let mt = unsafe { (*data).mt };
    if mt.0.is_null() {
        return Ok(());
    }
    if depth > crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    let table = unsafe { &*mt.0 };
    let mut dense_prefix = 0;
    let mut pos = 0usize;
    while pos < buf.len() {
        let (num, wire) = decode_tag(buf, &mut pos)?;
        let Some((idx, f)) = table.field_for_decode(num, &mut dense_prefix) else {
            capture_unknown_into(data, buf, &mut pos, num, wire, depth)?;
            continue;
        };
        decode_field(data, idx, f, buf, &mut pos, wire, context, depth)?;
    }
    Ok(())
}

fn decode_group_into(
    data: *mut MsgData,
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    if depth > crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    // SAFETY: the caller owns this arena-backed child and its linked table
    // throughout decoding. A null table still requires valid group framing.
    let table = unsafe { (*data).mt.0.as_ref() };
    loop {
        let (num, wire) = decode_tag(buf, pos)?;
        if wire == WIRE_EGROUP {
            return if num == number {
                Ok(())
            } else {
                Err(ParseError::new("mismatched end-group"))
            };
        }
        if let Some((index, field)) = table.and_then(|table| table.field_by_number(num)) {
            decode_field(data, index, field, buf, pos, wire, context, depth)?;
        } else if table.is_some() {
            capture_unknown_into(data, buf, pos, num, wire, depth)?;
        } else {
            // A null MiniTable is an inert child, as for LEN messages. Discard
            // its payload while still validating the group's wire framing.
            skip_field_with_number_and_depth(buf, pos, num, wire, depth)?;
        }
    }
}

fn capture_unknown_into(
    data: *mut MsgData,
    buf: &[u8],
    pos: &mut usize,
    number: u32,
    wire: u32,
    depth: u32,
) -> Result<(), ParseError> {
    let field = capture_unknown_with_depth(buf, pos, number, wire, depth)?;
    // SAFETY: parsing has exclusive access to this live message. Store the
    // owned field only after its complete wire frame has been validated.
    unsafe { (*data).unknown.fields.push(field) };
    Ok(())
}

/// Validate the retained tree after merging singular fragments and replacing
/// oneof cases and map entries. Map-value frame checks also run while decoding.
/// The walk uses existing arena storage and allocates no temporary tree.
fn check_initialized(data: &MsgData, depth: u32) -> Result<(), ParseError> {
    // SAFETY: linked MiniTables outlive their arena messages and are immutable.
    let Some(table) = (unsafe { data.mt.0.as_ref() }) else {
        return Ok(());
    };
    if depth > crate::RECURSION_LIMIT {
        return Err(ParseError::new("recursion limit exceeded"));
    }
    for (index, field) in table.fields.iter().enumerate() {
        // Optional scalar fields cannot contain an uninitialized child.
        // Skip them before reading the message's presence bitmap.
        let nested = matches!(field.ty, FieldType::Message | FieldType::Group);
        if !nested && !field.required {
            continue;
        }
        if !data.has.get(index).copied().unwrap_or(false) {
            if field.required {
                return Err(ParseError::new("required"));
            }
            continue;
        }
        if !nested {
            continue;
        }
        match data.slots.get(index).copied().unwrap_or(FieldKind::Empty) {
            FieldKind::Msg(raw) => {
                // SAFETY: live child pointers are stable Boxes in the owning arena.
                if let Some(child) = unsafe { raw.as_ref() } {
                    check_initialized(child, descend(depth)?)?;
                }
            }
            FieldKind::Repeated(raw) => {
                // SAFETY: the live arena owns this array and every message item.
                if let Some(array) = unsafe { raw.as_ref() } {
                    for value in array.items.borrow().iter() {
                        if let FieldKind::Msg(raw) = *value {
                            if let Some(child) = unsafe { raw.as_ref() } {
                                check_initialized(child, descend(depth)?)?;
                            }
                        }
                    }
                }
            }
            FieldKind::Map(raw) => {
                // SAFETY: this field's linked entry table and raw map remain
                // live throughout the read-only validation walk.
                if let Some(map) = unsafe { raw.as_ref() } {
                    let value_field = unsafe { field.sub.0.as_ref() }
                        .and_then(|entry| entry.fields.iter().find(|field| field.number == 2));
                    let Some(value_field) = value_field
                        .filter(|f| matches!(f.ty, FieldType::Message | FieldType::Group))
                    else {
                        continue;
                    };
                    for (_, value) in map.entries.borrow().iter() {
                        check_map_child(*value, value_field, descend(depth)?)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// A map entry consumes a wire level. Its absent child has no wire payload:
/// checking that child's direct required fields must not consume another level.
fn check_map_child(
    value: FieldKind,
    field: &MiniField,
    entry_depth: u32,
) -> Result<(), ParseError> {
    match value {
        FieldKind::Msg(raw) => {
            // SAFETY: the owning arena keeps this parsed or default child alive.
            let Some(child) = (unsafe { raw.as_ref() }) else {
                return Ok(());
            };
            if entry_depth < crate::RECURSION_LIMIT
                || child.has.iter().any(|present| *present)
                || !child.unknown.fields.is_empty()
            {
                return check_initialized(child, descend(entry_depth)?);
            }
        }
        FieldKind::Empty => {}
        _ => return Ok(()),
    }
    // SAFETY: the linked child table outlives this parse.
    if unsafe { field.sub.0.as_ref() }.is_some_and(|table| table.fields.iter().any(|f| f.required))
    {
        return Err(ParseError::new("required"));
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "private MiniTable field decoder carries its wire frame, arena and enclosing recursion depth"
)]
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
    let verify_string = || {
        // SAFETY: the linked table outlives this arena message.
        f.ty == FieldType::String
            && unsafe { ptr.data().mt.0.as_ref() }.is_some_and(|t| t.verifies_utf8(f))
    };
    let expected_wire = field_wire_type(f.ty);
    let packable = expected_wire != WIRE_LEN && expected_wire != WIRE_SGROUP;
    // An incompatible known-field tag is unknown wire data. Preserve it before
    // creating a collection or changing a oneof's active case/presence.
    if wire != expected_wire && !(f.repeated && packable && wire == WIRE_LEN) {
        capture_unknown_into(data, buf, pos, f.number, wire, depth)?;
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
        if matches!(f.ty, FieldType::String | FieldType::Bytes) {
            // New slots stay private until their owner is installed, including
            // the successfully parsed prefix of a failed merge.
            let mut pending = Vec::new();
            // SAFETY: this nonrecursive decoder has exclusive access to a
            // live array for the duration of the call.
            let mut previous = existing.map(|arr| unsafe { (*arr).items.borrow_mut() });
            let mut storage = StringStorage {
                arena: context.arena,
                run: (existing.is_none() && buf.len() - *pos >= 2 * MIN_BYTE_RUN - 1)
                    .then(ByteRun::default),
            };
            let result = append_strings(
                previous.as_deref_mut().unwrap_or(&mut pending),
                &mut storage,
                f.number,
                buf,
                pos,
                verify_string(),
            );
            let arr = existing.unwrap_or_else(|| {
                context
                    .arena
                    .alloc_array_storage(pending, storage.run.and_then(ByteRun::into_owner))
            });
            ptr.set_decoded_slot(idx, f, FieldKind::Repeated(arr));
            return result;
        }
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
        ptr.set_decoded_slot(idx, f, FieldKind::Repeated(arr));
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
        decode_group_into(child, buf, pos, f.number, context, child_depth)?;
        ptr.set_decoded_slot(idx, f, FieldKind::Msg(child));
        return Ok(());
    }
    if matches!(f.ty, FieldType::String | FieldType::Bytes) {
        let payload = read_string_bytes(buf, pos, verify_string())?;
        let value = ptr.store_string(payload.to_vec());
        ptr.set_decoded_slot(idx, f, value);
        return Ok(());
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
    ptr.set_decoded_slot(idx, f, v);
    Ok(())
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
    let value_field = table.and_then(|t| t.fields.iter().find(|f| f.number == 2));
    let mut val = FieldKind::Empty;
    let mut entry_unknown = false;
    let mut pos = 0usize;
    while pos < buf.len() {
        let (num, wire) = decode_tag(buf, &mut pos)?;
        let field = table.and_then(|t| t.fields.iter().find(|f| f.number == num));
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
                        context.note_map_value(f.sub, unsafe { &(*child).has });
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
            FieldType::String | FieldType::Bytes => {
                FieldKind::Bytes(context.arena.alloc_bytes(Vec::new()))
            }
            FieldType::Message | FieldType::Group => {
                FieldKind::Msg(context.arena.alloc_msg(field.sub))
            }
        };
    }
    if key.is_empty() {
        let key_type = table.and_then(|t| t.fields.iter().find(|f| f.number == 1).map(|f| f.ty));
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

// Match the geometric growth of individual pushes. Reserving exactly
// seven slots, for example, makes an eighth value in a later wire run
// grow the array to fourteen slots instead of eight.
fn reserve_packed(items: &mut Vec<FieldKind>, additional: usize) {
    let total = items.len() + additional;
    if total > items.capacity() {
        items.reserve(total.next_power_of_two() - items.len());
    }
}

// A fixed-width payload gives the exact number of slots. Vec can
// grow once for the whole run, even after earlier occurrences of the field.
fn append_fixed<const N: usize>(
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
fn append_packed_varints(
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

struct StringStorage<'a> {
    arena: &'a Arena,
    run: Option<ByteRun>,
}

// Commit only complete values. Stop before the next tag on malformed
// input so the normal path reports the error after retaining the prefix.
#[inline(never)]
fn append_nonempty<'a>(
    first: &'a [u8],
    tag: u8,
    buf: &'a [u8],
    pos: &mut usize,
    verify: bool,
    items: &mut Vec<FieldKind>,
    storage: &mut StringStorage<'_>,
) {
    const N: usize = super::arena::BYTE_BLOCK;
    let mut values = [first; N];
    let mut count = 1;
    // A short interruption need not break a block. Only nonempty
    // payloads need owned headers. Keep the lookahead bounded even
    // for a single nonempty value followed by a long run of empties.
    let mut gaps = [0; N];
    let mut empty = 0;
    let mut first_gap = *pos;
    while count < N {
        if buf.get(*pos) != Some(&tag) {
            break;
        }
        let mut cursor = *pos + 1;
        let Ok(payload) = read_string_bytes(buf, &mut cursor, verify) else {
            break;
        };
        if payload.is_empty() {
            // A new long run can include a gap in its first block. Avoid a
            // second allocation for short runs. Leave consecutive empty
            // values to the existing run reader.
            if (storage.run.is_none() && items.capacity() < N)
                || (empty > 0 && gaps[empty - 1] == count)
            {
                break;
            }
            if empty == 0 {
                first_gap = *pos;
            }
            gaps[empty] = count;
            empty += 1;
        } else {
            values[count] = payload;
            count += 1;
        }
        *pos = cursor;
    }
    let start = items.len();
    if count == N {
        if let Some(run) = &mut storage.run {
            run.push(values, items);
        } else {
            storage.arena.append_byte_block(values, items);
        }
    } else {
        if empty != 0 {
            *pos = first_gap;
            count = gaps[0];
            empty = 0;
        }
        for payload in values.into_iter().take(count) {
            items.push(FieldKind::Bytes(
                storage.arena.alloc_bytes(payload.to_vec()),
            ));
        }
    }
    // Positions count the preceding nonempty values. Restoring them
    // from right to left moves only the new block, never older fields.
    for &offset in gaps[..empty].iter().rev() {
        items.insert(start + offset, FieldKind::Bytes(&EMPTY_BYTES));
    }
}

// Only examine long runs. Each candidate must exactly match an encoded
// field from this run, including its tag, length and verified payload.
// A match copies an arena-owned slot. Overwrites replace individual slots
// and never change their parsed headers. No input references escape.
#[inline(never)]
fn reuse_byte_slots(
    items: &mut Vec<FieldKind>,
    tag: u8,
    buf: &[u8],
    start: usize,
    pos: &mut usize,
    verify: bool,
    arena: &Arena,
) {
    const N: usize = super::arena::BYTE_BLOCK;
    let (known, following) = buf[start..].split_at(*pos - start);
    let len = known[1];
    let width = usize::from(len) + 2;
    if !(1..128).contains(&len)
        || known.len() != usize::from(BYTE_SAMPLE) * width
        || following.len() < width * N
    {
        return;
    }

    // One candidate per bucket in the original sample. An empty bucket
    // tries slot zero. The byte comparison also checks the tag and length.
    let mut slots = [0u8; 256];
    for (index, field) in (0..BYTE_SAMPLE).zip(known.chunks_exact(width)) {
        if field[..2] != [tag, len] {
            return;
        }
        slots[byte_key(field)] = index;
    }

    // A later field may be absent from the sample, or two labels may
    // share a bucket. Keep a bounded list of additional exact matches.
    let base = items.len() - usize::from(BYTE_SAMPLE);
    let mut extra = [(&[][..], FieldKind::Empty); N];
    let mut used = 0;
    for group in following.chunks_exact(width * N) {
        let mut matches = [FieldKind::Empty; N];
        for (i, field) in group.chunks_exact(width).enumerate() {
            let index = usize::from(slots[byte_key(field)]);
            let offset = width * index;
            if same_wire(field, &known[offset..offset + width]) {
                matches[i] = items[base + index];
            } else if let Some((_, slot)) = extra[..used].iter().find(|(v, _)| same_wire(field, v))
            {
                matches[i] = *slot;
            } else {
                // Look ahead before committing any new labels. For mostly
                // distinct data let ordinary blocks own the entire group.
                let first = *pos == start + known.len();
                if used == 0
                    && ((first && i == 0)
                        || !dense_matches(&buf[*pos..], width, &slots, known, first))
                {
                    return;
                }
                // Commit only the valid prefix before an unsupported field.
                if used == extra.len()
                    || field[..2] != [tag, len]
                    || (verify && std::str::from_utf8(&field[2..]).is_err())
                {
                    items.extend_from_slice(&matches[..i]);
                    *pos += i * width;
                    return;
                }
                let slot = FieldKind::Bytes(arena.alloc_bytes(field[2..].to_vec()));
                extra[used] = (field, slot);
                used += 1;
                matches[i] = slot;
            }
        }
        items.extend_from_slice(&matches);
        *pos += group.len();
    }
}

// Avoid turning an isolated match into block copies of a long distinct
// suffix. Require two more samples with at most one block of new labels.
#[inline(never)]
fn dense_matches(rest: &[u8], width: usize, slots: &[u8; 256], known: &[u8], first: bool) -> bool {
    const N: usize = super::arena::BYTE_BLOCK;
    let Some(window) = rest.get(..2 * usize::from(BYTE_SAMPLE) * width) else {
        return false;
    };
    // Sharing slot 64 changes the clone strategy for the whole array.
    // Check the whole suffix if this would create its first alias.
    let window = if first { rest } else { window };
    let mut extra = [&[][..]; N];
    let mut used = 0;
    for field in window.chunks_exact(width) {
        let offset = width * usize::from(slots[byte_key(field)]);
        if same_wire(field, &known[offset..offset + width]) || extra[..used].contains(&field) {
            continue;
        }
        if used == N || field[..2] != known[..2] {
            return false;
        }
        extra[used] = field;
        used += 1;
    }
    true
}

// For short labels a pair of overlapping word comparisons covers
// the entire slice after checking that the widths match.
#[inline]
pub(super) fn same_wire(a: &[u8], b: &[u8]) -> bool {
    if (8..=16).contains(&a.len()) && b.len() == a.len() {
        a.first_chunk::<8>() == b.first_chunk::<8>() && a.last_chunk::<8>() == b.last_chunk::<8>()
    } else {
        a == b
    }
}

fn byte_key(field: &[u8]) -> usize {
    let width = field.len();
    usize::from(field[2] ^ field[width - 2].rotate_left(3) ^ field[width - 1].rotate_left(5))
}

// Match several complete empty values at a time. A partial block may
// still contain a valid prefix before an unrelated or malformed field.
fn empty_run(buf: &[u8], tag: u8) -> usize {
    const N: usize = super::arena::BYTE_BLOCK;
    let pair = [tag, 0];
    let block = [pair; N];
    let full = buf
        .chunks_exact(N * 2)
        .take_while(|group| *group == block.as_flattened())
        .count()
        * N;
    full + buf[full * 2..]
        .chunks_exact(2)
        .take_while(|next| *next == pair)
        .count()
}

// Keep the string run out of the shared scalar and packed decoder.
#[inline(never)]
fn append_strings(
    items: &mut Vec<FieldKind>,
    storage: &mut StringStorage<'_>,
    number: u32,
    buf: &[u8],
    pos: &mut usize,
    verify_utf8: bool,
) -> Result<(), ParseError> {
    let tag = (number << 3) | WIRE_LEN;
    // The outer decoder has already consumed the first tag.
    let start = *pos - 1;
    let sample_end = items.len() + usize::from(BYTE_SAMPLE);
    loop {
        let payload = read_string_bytes(buf, pos, verify_utf8)?;
        // A repeated empty value needs a nonnull header for the getter,
        // but no owned buffer. Mutations replace the slot, never the header.
        if payload.is_empty() {
            // Count only complete canonical tag/zero-length pairs. The
            // normal decoder still handles alternate encodings and tails.
            let more = if tag < 128 {
                empty_run(&buf[*pos..], tag as u8)
            } else {
                0
            };
            *pos += 2 * more;
            items.resize(items.len() + 1 + more, FieldKind::Bytes(&EMPTY_BYTES));
        } else if tag < 128
            && (buf.len() - *pos) / (super::arena::BYTE_BLOCK - 1) >= payload.len() + 2
        {
            // Use the first length plus a tag and length byte as an estimate.
            // The block reader still checks every tag, length and payload.
            append_nonempty(payload, tag as u8, buf, pos, verify_utf8, items, storage);
            if items.len() == sample_end {
                reuse_byte_slots(
                    items,
                    tag as u8,
                    buf,
                    start,
                    pos,
                    verify_utf8,
                    storage.arena,
                );
            }
        } else {
            items.push(FieldKind::Bytes(
                storage.arena.alloc_bytes(payload.to_vec()),
            ));
        }
        // Only consume an exact one-byte tag. Longer encodings and other
        // fields go through the ordinary tag decoder.
        if tag >= 128 || buf.get(*pos) != Some(&(tag as u8)) {
            return Ok(());
        }
        *pos += 1;
    }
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
        FieldType::Int32 | FieldType::Enum => {
            if wire != WIRE_VARINT {
                skip_field_with_number_and_depth(buf, pos, f.number, wire, depth)?;
                return Ok(FieldKind::Empty);
            }
            Ok(FieldKind::I32(decode_varint(buf, pos)? as i32))
        }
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
            decode_group_into(child, buf, pos, f.number, context, child_depth)?;
            Ok(FieldKind::Msg(child))
        }
    }
}

impl<T> ClearAndParse for T
where
    Self: SealedInternal + UpbGetMessagePtrMut + UpbGetArena,
{
    fn clear_and_parse(&mut self, data: &[u8]) -> Result<(), ParseError> {
        Clear::clear(self);
        parse_into(
            self.get_ptr_mut(Private).raw,
            data,
            self.get_arena(Private),
            true,
            0,
        )
    }
    fn clear_and_parse_dont_enforce_required(&mut self, data: &[u8]) -> Result<(), ParseError> {
        Clear::clear(self);
        parse_into(
            self.get_ptr_mut(Private).raw,
            data,
            self.get_arena(Private),
            false,
            0,
        )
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
mod tests {
    use super::*;
    use crate::runtime::encode::encode_slot;
    use crate::runtime::{Arena, FieldType, MiniField, MiniTablePtr};
    use crate::wire::WIRE_LEN;

    fn string_field(repeated: bool) -> MiniField {
        MiniField {
            number: 1,
            ty: FieldType::String,
            repeated,
            packed: false,
            proto3_singular: false,
            required: false,
            is_map: false,
            sub: MiniTablePtr::dangling(),
            closed_enum: None,
            oneof_group: 0,
        }
    }

    #[test]
    fn recursion_descent_checks_the_limit_before_incrementing() {
        assert_eq!(descend(crate::RECURSION_LIMIT - 1).unwrap(), 100);
        assert!(descend(crate::RECURSION_LIMIT).is_err());
        assert!(descend(crate::RECURSION_LIMIT + 1).is_err());
        assert!(descend(u32::MAX).is_err());
    }

    #[test]
    fn message_value_at_the_limit_is_rejected_before_null_table_access() {
        let arena = Arena::new();
        let mut context = DecodeContext {
            enforce_required: true,
            arena: &arena,
            maps: Vec::new(),
            missing_map_required: false,
        };
        let field = MiniField {
            ty: FieldType::Message,
            ..string_field(false)
        };
        assert!(field.sub.0.is_null());
        let mut pos = 0;
        // A present empty LEN message would otherwise allocate and enter the
        // null-MiniTable no-op parser. At entry depth 100, value depth 101 must
        // fail before either action, even though the payload is empty.
        assert!(
            decode_one(
                &field,
                &[0],
                &mut pos,
                WIRE_LEN,
                &mut context,
                crate::RECURSION_LIMIT,
                false,
            )
            .is_err()
        );
        assert_eq!(pos, 1);
    }

    #[test]
    fn generated_utf8_policies_validate_each_string_in_its_own_table() {
        use crate::runtime::{MiniTable, build_mini_table, link_mini_table};

        fn table(descriptor: &'static str) -> Box<MiniTable> {
            // SAFETY: valid upb 35.1 MiniDescriptors. This test owns
            // each fresh Box, keeping all linked tables live through parsing.
            unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) }
        }
        fn accepts(table: &MiniTable, wire: &[u8]) -> bool {
            let arena = Arena::new();
            let message = arena.alloc_msg(MiniTablePtr(table));
            parse_into(message, wire, &arena, true, 0).is_ok()
        }

        let pairs = table("%1T1T"); // map<string, string>, both VERIFY
        let blobs = table("%1T0"); // map<string, bytes>, key VERIFY
        let mut uniform = table("$1TETGG0"); // string, repeated string, maps, bytes
        unsafe {
            link_mini_table(
                MiniTablePtr(&raw mut *uniform),
                &[MiniTablePtr(&*pairs), MiniTablePtr(&*blobs)],
                &[],
            );
        }
        for wire in [
            &[0x0a, 1, 0xff][..],            // singular
            &[0x12, 1, b'x', 0x12, 1, 0xff], // second repeated element
            &[0x1a, 3, 0x0a, 1, 0xff],       // map key
            &[0x1a, 3, 0x12, 1, 0xff],       // map value
            &[0x22, 3, 0x0a, 1, 0xff],       // map<string, bytes> key
        ] {
            assert!(!accepts(&uniform, wire), "{wire:x?}");
        }
        assert!(accepts(&uniform, &[0x22, 3, 0x12, 1, 0xff])); // bytes value
        assert!(accepts(&uniform, &[0x2a, 1, 0xff])); // singular bytes
        assert!(accepts(&uniform, &[0x12, 2, 0xc2, 0xa3])); // valid UTF-8
        assert!(!accepts(&table("$M1E"), &[0x12, 1, 0xff])); // message-wide VERIFY
        assert!(accepts(&table("$1E"), &[0x12, 1, 0xff])); // NONE

        // Edition 2023, protoc 35.1. Swap VERIFY and NONE on a singular
        // string and a repeated sibling without changing either field type.
        for (descriptor, first_strict) in [("$1TE", true), ("$1ET", false)] {
            let mixed = table(descriptor);
            assert_eq!(accepts(&mixed, &[0x0a, 1, 0xff]), !first_strict);
            assert_eq!(
                accepts(&mixed, &[0x12, 1, b'x', 0x12, 1, 0xff]),
                first_strict
            );
            assert!(accepts(&mixed, &[0x0a, 0, 0x12, 2, 0xc2, 0xa3]));
        }

        // Retain the linked entry's per-field policy for both key and value.
        for (descriptor, key_strict) in [("%1T1", true), ("%11T", false)] {
            let entry = table(descriptor);
            let mut parent = table("$G");
            parent.fields[0].sub = MiniTablePtr(&*entry);
            parent.fields[0].is_map = true;
            assert_eq!(accepts(&parent, &[0x0a, 3, 0x0a, 1, 0xff]), !key_strict);
            assert_eq!(accepts(&parent, &[0x0a, 3, 0x12, 1, 0xff]), key_strict);
        }
    }

    #[test]
    fn byte_runs_share_only_immutable_headers_across_edits_and_fusion() {
        use crate::runtime::{MiniTable, kernel_clone_msg, kernel_repeated_set};
        use crate::string::ProtoBytes;

        let mut field = string_field(true);
        field.ty = FieldType::Bytes;
        let table = MiniTable {
            fields: vec![field],
            is_map: false,
            enforce_utf8: true,
        };
        let original = Arena::new();
        let raw = original.alloc_msg(MiniTablePtr(&table));
        let mut wire = Vec::new();
        for i in 0..MIN_BYTE_RUN {
            let len = i % 17 + 1;
            wire.extend([10, len as u8]);
            wire.extend(std::iter::repeat_n(0xff - i as u8, len));
            if i % 7 == 6 {
                wire.extend([10, 0]);
            }
        }
        parse_into(raw, &wire, &original, true, 0).unwrap();
        let first = Arena::new();
        let second = Arena::new();
        let a = kernel_clone_msg(raw, &first);
        let b = kernel_clone_msg(a, &second);
        // SAFETY: each pointer comes from a live arena containing a repeated
        // bytes field. No views span replacement or dropping that arena.
        let array = |message: *mut MsgData| {
            let FieldKind::Repeated(array) = (unsafe { &*message }).slots[0] else {
                panic!("expected a repeated field")
            };
            array
        };
        let encode = |message| {
            let mut out = Vec::new();
            encode_slot(&field, FieldKind::Repeated(array(message)), &mut out);
            out
        };
        let parent = Arena::new();
        // SAFETY: parent owns the transferred pointers for all subsequent uses.
        unsafe { parent.fuse(&first) };
        drop(first);
        let edited = Arena::new();
        let mut expected = wire.clone();
        expected[2] = 42;
        // SAFETY: each live array has its own slots and edit storage.
        unsafe {
            let bytes = (*array(raw)).parsed_bytes.as_ref().unwrap();
            assert_eq!(std::sync::Arc::strong_count(bytes), 3);
            let mut original = crate::RepeatedMut::<ProtoBytes>::from_raw_inner(array(raw));
            original.set(0, ProtoBytes::from(b"x"));
            original.clear();
            original.push(ProtoBytes::from(b"y"));
            kernel_repeated_set(array(a), 0, ProtoBytes::from(&[42]), None);
        }
        assert_eq!(encode(raw), [10, 1, b'y']);
        drop(original);
        let c = kernel_clone_msg(a, &edited);
        drop(parent);
        assert_eq!(encode(c), expected);
        assert_eq!(encode(b), wire);
        parse_into(b, &[10, 1, 7], &second, true, 0).unwrap();
        wire.extend([10, 1, 7]);
        let last = Arena::new();
        let d = kernel_clone_msg(b, &last);
        drop(second);
        assert_eq!(encode(d), wire);
    }

    #[test]
    fn byte_runs_preserve_valid_prefixes_and_verify_string_tails() {
        use crate::runtime::MiniTable;
        let field = string_field(true);
        let table = MiniTable {
            fields: vec![field],
            is_map: false,
            enforce_utf8: true,
        };
        let mut valid = Vec::new();
        for i in 0..MIN_BYTE_RUN {
            valid.extend([10, 2, (i / 128) as u8, (i % 128) as u8]);
        }
        for tail in [&[10, 1, 255][..], &[10, 2, 3], &[10], &[10, 128]] {
            let arena = Arena::new();
            let raw = arena.alloc_msg(MiniTablePtr(&table));
            let input = [valid.as_slice(), tail].concat();
            assert!(parse_into(raw, &input, &arena, true, 0).is_err());
            let mut out = Vec::new();
            // SAFETY: the arena owns this message and every retained slot.
            encode_slot(&field, (unsafe { &*raw }).slots[0], &mut out);
            assert_eq!(out, valid);
        }
    }

    #[test]
    fn parsed_string_storage_is_owned_by_the_arena() {
        let arena = Arena::new();
        let mut context = DecodeContext {
            enforce_required: true,
            arena: &arena,
            maps: Vec::new(),
            missing_map_required: false,
        };
        let mut pos = 0;
        let field = string_field(false);
        let kind = decode_one(
            &field,
            &[1, b'a'],
            &mut pos,
            WIRE_LEN,
            &mut context,
            0,
            false,
        )
        .expect("decode");
        let mut encoded = Vec::new();
        encode_slot(&field, kind, &mut encoded);
        assert_eq!(encoded, [0x0a, 1, b'a']);
    }

    #[test]
    fn omitted_map_messages_get_independent_arena_children_at_the_wire_depth_limit() {
        use crate::runtime::{MiniTable, build_mini_table, link_mini_table};

        fn table(descriptor: &'static str) -> Box<MiniTable> {
            // SAFETY: these are generated descriptors. Each fresh Box remains
            // exclusively owned by the test and outlives its linked messages.
            unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) }
        }
        let child = table("$(");
        let mut entry = table("%(3");
        let mut parent = table("$G");
        unsafe {
            link_mini_table(MiniTablePtr(&raw mut *entry), &[MiniTablePtr(&*child)], &[]);
            link_mini_table(
                MiniTablePtr(&raw mut *parent),
                &[MiniTablePtr(&*entry)],
                &[],
            );
        }
        let arena = Arena::new();
        let data = arena.alloc_msg(MiniTablePtr(&*parent));
        let depth = crate::RECURSION_LIMIT - 1;
        parse_into(data, &[10, 2, 8, 1, 10, 2, 8, 2], &arena, true, depth).unwrap();
        // SAFETY: parsing produced both entries in this live arena.
        let FieldKind::Map(raw) = (unsafe { &*data }).slots[0] else {
            panic!("missing map")
        };
        let stored = unsafe { &*raw }.entries.borrow();
        let [(_, FieldKind::Msg(a)), (_, FieldKind::Msg(b))] = stored.as_slice() else {
            panic!("each omitted value must have a typed message");
        };
        assert!(!a.is_null() && !b.is_null());
        assert_ne!(a, b);
        assert!((unsafe { &**a }).has.iter().all(|present| !present));
        drop(stored);
        // Encoding a child on the wire introduces another recursion level.
        let other = arena.alloc_msg(MiniTablePtr(&*parent));
        assert!(parse_into(other, &[10, 2, 18, 0], &arena, true, depth).is_err());
    }

    #[test]
    fn omitted_scalar_map_values_encode_the_explicit_zero_for_their_wire_type() {
        use crate::runtime::build_mini_table;

        // protoc 35.1 proto3 map<int32, T> mini descriptors. Compare both
        // paths including their wire representation; an Empty slot emits
        // nothing, whereas a typed zero must re-encode field 2.
        for (descriptor, explicit) in [
            ("%(P P", &[17, 0, 0, 0, 0, 0, 0, 0, 0][..]), // double
            ("%(P!P", &[21, 0, 0, 0, 0]),                 // float
            ("%(P#P", &[21, 0, 0, 0, 0]),                 // fixed32
            ("%(P$P", &[17, 0, 0, 0, 0, 0, 0, 0, 0]),     // fixed64
            ("%(P%P", &[21, 0, 0, 0, 0]),                 // sfixed32
            ("%(P&P", &[17, 0, 0, 0, 0, 0, 0, 0, 0]),     // sfixed64
            ("%(P(P", &[16, 0]),
            ("%(P)P", &[16, 0]), // int32, uint32
            ("%(P*P", &[16, 0]),
            ("%(P+P", &[16, 0]), // sint32, int64
            ("%(P,P", &[16, 0]),
            ("%(P-P", &[16, 0]), // uint64, sint64
            ("%(P/P", &[16, 0]), // bool
            ("%(P0P", &[18, 0]),
            ("%(P1X", &[18, 0]), // bytes, string
        ] {
            // SAFETY: the generated entry table is exclusively owned by this
            // test, stays live through encoding, and has no linked children.
            let table = unsafe { Box::from_raw(build_mini_table(descriptor).0.cast_mut()) };
            let arena = Arena::new();
            let mut context = DecodeContext {
                enforce_required: true,
                arena: &arena,
                maps: Vec::new(),
                missing_map_required: false,
            };
            for payload in [&[][..], explicit] {
                let (_, value) = decode_map_entry(MiniTablePtr(&*table), payload, &mut context, 1)
                    .unwrap()
                    .unwrap();
                let mut bytes = Vec::new();
                encode_slot(&table.fields[1], value, &mut bytes);
                assert_eq!(bytes, explicit, "{descriptor}");
            }
        }
    }

    #[test]
    fn closed_enum_map_unknown_entries_do_not_replace_valid_keys() {
        use crate::runtime::{build_enum_mini_table, build_mini_table, link_mini_table};
        // Real linked mini descriptors: enum {0,1}, map<int32,closed enum>,
        // and a message containing that map at field 1. No generated output
        // is patched to provide metadata that the actual generator omits.
        let enumeration = unsafe { build_enum_mini_table("!$") };
        let entry = unsafe { build_mini_table("%(4") };
        let parent = unsafe { build_mini_table("$G") };
        unsafe {
            link_mini_table(entry, &[], &[enumeration]);
            link_mini_table(parent, &[entry], &[]);
        }
        {
            let arena = Arena::new();
            let data = arena.alloc_msg(parent);
            let known = [0x0a, 4, 8, 5, 16, 1];
            let rejected_same_key = [0x0a, 4, 8, 5, 16, 42];
            let rejected_then_valid = [0x0a, 6, 8, 7, 16, 42, 16, 1];
            let rejected_wrong_wire = [0x0a, 4, 8, 9, 18, 0];
            let missing_value = [0x0a, 2, 8, 8];
            let input = [
                known.as_slice(),
                &rejected_same_key,
                &rejected_then_valid,
                &rejected_wrong_wire,
                &missing_value,
            ]
            .concat();
            parse_into(data, &input, &arena, true, 0).unwrap();
            let FieldKind::Map(raw) = (unsafe { (&(*data).slots)[0] }) else {
                panic!("missing map");
            };
            {
                // SAFETY: this live arena contains validated I32 wire values;
                // primitive views let this test inspect the stored numbers.
                let view = unsafe { crate::MapView::<i32, i32>::from_raw_ptr(raw) };
                assert_eq!(view.len(), 2);
                assert_eq!(view.get(5), Some(1));
                assert_eq!(view.get(7), None);
                assert_eq!(view.get(8), Some(0));
                assert_eq!(view.iter().collect::<Vec<_>>(), [(5, 1), (8, 0)]);
            }
            let mut unknown = Vec::new();
            unsafe { (*data).unknown.encode(&mut unknown) };
            assert_eq!(
                unknown,
                [
                    &rejected_same_key[..],
                    &rejected_then_valid[..],
                    &rejected_wrong_wire[..]
                ]
                .concat()
            );
            let mut encoded = Vec::new();
            // Serialize this single-field message exactly as encode_msg does.
            unsafe { encode_slot(&(&(*parent.0).fields)[0], (&(*data).slots)[0], &mut encoded) };
            encoded.extend_from_slice(&unknown);
            let decoded = arena.alloc_msg(parent);
            parse_into(decoded, &encoded, &arena, true, 0).unwrap();
            let mut roundtrip_unknown = Vec::new();
            unsafe { (*decoded).unknown.encode(&mut roundtrip_unknown) };
            assert_eq!(roundtrip_unknown, unknown);
            let FieldKind::Map(roundtrip) = (unsafe { (&(*decoded).slots)[0] }) else {
                panic!("missing roundtrip map");
            };
            let view = unsafe { crate::MapView::<i32, i32>::from_raw_ptr(roundtrip) };
            assert_eq!(view.iter().collect::<Vec<_>>(), [(5, 1), (8, 0)]);
        }
        // SAFETY: arenas and all views have dropped. Each builder allocated a
        // fresh Box; none was installed in a global/generated OnceLock.
        unsafe {
            drop(Box::from_raw(parent.0.cast_mut()));
            drop(Box::from_raw(entry.0.cast_mut()));
            drop(Box::from_raw(enumeration.cast_mut()));
        }
    }
}
