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
use std::marker::PhantomData;

use super::arena::EMPTY_BYTES;
#[cfg(test)]
use super::arena::MIN_BYTE_RUN;
use super::cursor::Input;
use super::{
    Arena, AssociatedMiniTable, FieldKind, FieldType, MessagePtr, MiniField, MiniTablePtr, MsgData,
    RawMap, UpbGetArena, UpbGetMessagePtr, UpbGetMessagePtrMut,
};

mod maps;
mod packed;
mod required;
pub(super) mod strings;
mod verified;

use packed::{append_fixed, append_packed_varints, reserve_packed};
use required::check_initialized;
use strings::{PendingRuns, decode_repeated_strings, finish_bytes};

#[inline]
fn consume_same_tag(number: u32, buf: &[u8], pos: &mut usize) -> bool {
    let tag = (number << 3) | WIRE_LEN;
    if tag < 128 {
        if buf.get(*pos) != Some(&(tag as u8)) {
            return false;
        }
        *pos += 1;
    } else {
        let mut next = *pos;
        if !matches!(decode_tag(buf, &mut next), Ok((n, WIRE_LEN)) if number == n) {
            return false;
        }
        *pos = next;
    }
    true
}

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

pub(super) fn materialize_frame(
    data: *mut MsgData,
    frame: &super::canonical::Frame,
    arena: &Arena,
) -> Result<(), ParseError> {
    match frame {
        super::canonical::Frame::Shared { buf, .. } => {
            materialize(data, buf, Some(buf), super::encode::ROOT_BUDGET, arena)
        }
        other => {
            let mut context = DecodeContext::new(arena, false);
            build_verified(data, other.bytes(), &mut context)
        }
    }
}

/// Build the slots of a verified message. `bytes` is a part of `frame`, if
/// there is one. Its larger children stay deferred in that frame, which was
/// verified for `budget` levels below this message.
pub(super) fn materialize(
    data: *mut MsgData,
    bytes: &[u8],
    frame: Option<&std::sync::Arc<[u8]>>,
    budget: u32,
    arena: &Arena,
) -> Result<(), ParseError> {
    let mut context = DecodeContext::new(arena, false);
    context.frame = frame;
    context.budget = budget;
    // Slots and nodes usually need about four times the wire size.
    // Reserve them together instead of growing through small chunks.
    if bytes.len() > super::layout::EAGER_CHILD {
        arena.expect(bytes.len().saturating_mul(4));
    }
    build_verified(data, bytes, &mut context)
}

/// Build one field from its own records in a verified frame.
pub(super) fn materialize_field(
    table: MiniTablePtr,
    index: usize,
    bytes: &[u8],
    frame: Option<&std::sync::Arc<[u8]>>,
    budget: u32,
    arena: &Arena,
) -> Option<FieldKind> {
    let mut context = DecodeContext::new(arena, false);
    context.frame = frame;
    context.budget = budget;
    arena.expect(bytes.len().saturating_mul(4));
    // Only this slot is written. Children and collections own everything
    // they refer to, so nothing depends on this temporary parent.
    let mut parent = MsgData {
        slots: vec![FieldKind::Empty; index + 1].into(),
        strs: Default::default(),
        unknown: Default::default(),
        mt: table,
    };
    build_verified(&raw mut parent, bytes, &mut context).ok()?;
    parent.slots.get(index).copied()
}

/// As below, for a message that is one list of few short values. It goes
/// straight into slots, without keeping the input.
#[inline]
fn short_list(table: MiniTablePtr, bytes: &[u8]) -> Option<Arena> {
    use super::byte_run::FEW;
    use super::mini_table::Kind;
    let &[tag @ 0..=127, ref first @ ..] = bytes else {
        return None;
    };
    // SAFETY: the linked table outlives its messages.
    let fields = unsafe { table.0.as_ref() }?;
    let slot = fields.check(u32::from(tag >> 3), u32::from(tag & 7))?;
    let text = matches!(slot.kind(), Kind::Text);
    if u32::from(tag & 7) != WIRE_LEN
        || !slot.repeats()
        || !(text || matches!(slot.kind(), Kind::Data))
        || fields.required_count()? != 0
    {
        return None;
    }
    let mut items = [FieldKind::Empty; FEW];
    let mut count = 0;
    let mut rest = first;
    loop {
        let (&size @ 0..=127, more) = rest.split_first()? else {
            return None;
        };
        let (value, more) = more.split_at_checked(usize::from(size))?;
        if text && !value.is_ascii() && simdutf8::basic::from_utf8(value).is_err() {
            return None;
        }
        *items.get_mut(count)? = FieldKind::short(value)?;
        count += 1;
        match more.split_first() {
            None => break,
            Some((&next, more)) if next == tag => rest = more,
            Some(_) => return None,
        }
    }
    let (arena, data) = Arena::with_message(table);
    let array = arena.place_slots(&items[..count]);
    MessagePtr::<()>::at(data).set_fresh(slot.index() as u32, FieldKind::Repeated(array));
    Some(arena)
}

/// Check and build a message in one pass. `None` means that the ordinary
/// reader has to look at it.
#[inline(never)]
pub(super) fn build_checked(table: MiniTablePtr, bytes: &[u8]) -> Option<Arena> {
    if bytes.len() > u32::MAX as usize {
        return None;
    }
    if let Some(arena) = short_list(table, bytes) {
        return Some(arena);
    }
    let (arena, data) = Arena::with_message(table);
    let frame: Option<std::sync::Arc<[u8]>> = (bytes.len() > 26).then(|| bytes.into());
    {
        let mut context = DecodeContext::new(&arena, false);
        context.frame = frame.as_ref();
        context.budget = super::encode::ROOT_BUDGET;
        if bytes.len() > super::layout::EAGER_CHILD {
            arena.expect(bytes.len().saturating_mul(4));
        }
        // SAFETY: the linked table outlives its messages, and nothing else
        // uses this one yet.
        unsafe {
            let fields = table.0.as_ref()?.fields.len();
            // Most fields will be set. A setter has no arena to grow in.
            if fields <= super::layout::DENSE_FIELDS {
                arena.reserve_slots(&mut (*data).slots, fields);
            }
        }
        let bytes = frame.as_deref().unwrap_or(bytes);
        verified::check(data, Input::from(bytes), &mut context)?;
    }
    Some(arena)
}

fn build_verified(
    data: *mut MsgData,
    bytes: &[u8],
    context: &mut DecodeContext<'_>,
) -> Result<(), ParseError> {
    // The fresh target cannot contain a map from a previous merge.
    // Verification already established unique, contiguous map entries.
    verified::build(data, Input::from(bytes), context)
        .ok_or_else(|| ParseError::new("unverified frame"))?;
    debug_assert!(context.maps.is_empty());
    Ok(())
}

pub(super) fn parse_into(
    data: *mut MsgData,
    buf: &[u8],
    arena: &Arena,
    enforce_required: bool,
    depth: u32,
) -> Result<(), ParseError> {
    MessagePtr::<()> {
        raw: data,
        _phantom: PhantomData,
    }
    .settle(arena);
    if buf.is_empty() && depth == 0 {
        // SAFETY: the caller owns the retained message and its linked tables.
        return if enforce_required {
            check_initialized(unsafe { &*data }, depth)
        } else {
            Ok(())
        };
    }
    let mut context = DecodeContext::new(arena, enforce_required);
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
    // A verified input that contains these bytes. Its children can stay
    // deferred with this many more levels below the outermost message.
    frame: Option<&'a std::sync::Arc<[u8]>>,
    budget: u32,
    // The same frame behind one pointer, once a repeated field needs it.
    shared: Option<super::byte_run::SharedFrame>,
    enforce_required: bool,
    arena: &'a Arena,
    maps: Vec<RawMap>,
    missing_map_required: bool,
}

impl<'a> DecodeContext<'a> {
    fn new(arena: &'a Arena, enforce_required: bool) -> Self {
        Self {
            frame: None,
            budget: 0,
            shared: None,
            arena,
            enforce_required,
            maps: Vec::new(),
            missing_map_required: false,
        }
    }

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
            let entries = unsafe { &(*map).entries };
            entries.finish(|value| super::kernel_map_release_value(map, value));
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
    if context.frame.is_some() {
        decode_fields::<true>(data, buf, pos, end_group, context, depth)
    } else {
        decode_fields::<false>(data, buf, pos, end_group, context, depth)
    }
}

// Canonical fields are ordered and contiguous throughout a verified
// frame. Their arrays can be installed immediately. Keep the pending-run
// storage and merge bookkeeping out of that decoder's stack frame.
fn decode_fields<const VERIFIED: bool>(
    data: *mut MsgData,
    buf: &[u8],
    pos: &mut usize,
    end_group: Option<u32>,
    context: &mut DecodeContext<'_>,
    depth: u32,
) -> Result<(), ParseError> {
    // SAFETY: the decoder owns this message. An adopted child can still have
    // its fields in a frame or in a tree of its own.
    let data = unsafe { super::layout::resolve(data) };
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
            if !VERIFIED
                && wire == WIRE_LEN
                && !pending.is_empty()
                && pending.resume(num, buf, pos)?
            {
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
                // Text in a verified frame already passed UTF-8 validation.
                let verify = !VERIFIED && table.verifies_utf8(f);
                if f.repeated {
                    decode_repeated_strings(
                        ptr,
                        (idx, f),
                        verify,
                        buf,
                        pos,
                        context.arena,
                        (!VERIFIED).then_some(&mut pending),
                    )?;
                } else {
                    let start = *pos;
                    let payload = read_string_bytes(buf, pos, verify)?;
                    let value = context
                        .frame
                        .and_then(|bytes| {
                            ptr.data_mut()
                                .strs
                                .window(bytes, &buf[start..*pos], payload.len())
                        })
                        .unwrap_or_else(|| ptr.store_string(idx as u32, payload.into()));
                    ptr.set_decoded_slot(idx, f, value);
                }
            } else {
                decode_field(data, idx, f, buf, pos, wire, context, depth)?;
            }
        }
        Ok(())
    })();
    // Commit valid prefixes, including from a partially successful merge.
    if let Some(table) = table.filter(|_| !VERIFIED && !pending.is_empty()) {
        finish_bytes(ptr, table, context.arena, &mut pending, buf);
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
        return maps::decode_run(ptr, idx, f, buf, pos, context, depth);
    }
    if f.repeated {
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

/// Whether this is text of up to 16 bytes that is all ASCII, or ASCII after
/// some characters of two bytes. Other text has to be checked in full.
#[inline(always)]
fn is_short_text(bytes: &[u8]) -> bool {
    let mut rest = bytes;
    while let [0xc2..=0xdf, 0x80..=0xbf, more @ ..] = rest {
        rest = more;
    }
    rest.len() <= 16 && super::short::block(rest) & (u128::MAX / 255 * 128) == 0
}

#[inline(always)]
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
    if verify && !is_short_text(payload) && !is_text(payload) {
        return Err(ParseError::new("utf8"));
    }
    Ok(payload)
}

#[inline(never)]
fn is_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

#[inline(always)]
pub(super) fn decode_scalar(
    ty: FieldType,
    buf: &[u8],
    pos: &mut usize,
) -> Result<FieldKind, ParseError> {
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
    #[inline(always)]
    fn __parse_fresh(data: &[u8]) -> Result<Self, ParseError>
    where
        Self: Default,
    {
        let mut result = Self::default();
        if !result.try_load_fresh(Private, data) {
            result.merge_from_bytes(data)?;
        }
        Ok(result)
    }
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
